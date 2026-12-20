//! Sidekick's Material theme. Resolve rules while scanning, rasterize only visible icons.
use super::*;
use crate::render::GlyphInstance;
use std::{
    collections::HashMap,
    io::{Cursor, Read},
    sync::OnceLock,
};

type Archive = zip::ZipArchive<Cursor<&'static [u8]>>;
struct Theme {
    archive: Archive,
    rules: HashMap<String, HashMap<String, usize>>,
    fallback: [usize; 3],
}

fn theme() -> &'static Theme {
    static THEME: OnceLock<Theme> = OnceLock::new();
    THEME.get_or_init(|| {
        let bytes: &'static [u8] = include_bytes!("../../../assets/file-icons/file-icons.zip");
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("embedded icon theme");
        let mut text = String::new();
        archive
            .by_name("rules")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        let mut rules = HashMap::<String, HashMap<String, usize>>::new();
        for line in text.lines() {
            let mut fields = line.split('\t');
            let (Some(group), Some(name), Some(icon)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            if group.starts_with("light.") {
                continue;
            }
            if let Some(index) = archive.index_for_name(&format!("{icon}.png")) {
                rules
                    .entry(group.into())
                    .or_default()
                    .insert(name.to_lowercase(), index);
            }
        }
        if let Some(audio) = archive.index_for_name("audio.png") {
            rules
                .entry("fileExtensions".into())
                .or_default()
                .insert("ogg".into(), audio);
        }
        let fallback = ["document.png", "folder-base.png", "folder-base-open.png"]
            .map(|file| archive.index_for_name(file).unwrap());
        Theme {
            archive,
            rules,
            fallback,
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::ui) struct Icon(usize, usize);

pub(in crate::ui) fn classify(name: &str, folder: bool) -> Icon {
    let t = theme();
    let lower = name.to_lowercase();
    let find = |kind: &str, key: &str| t.rules.get(kind)?.get(key).copied();
    if folder {
        return Icon(
            find("folderNames", &lower).unwrap_or(t.fallback[1]),
            find("folderNamesExpanded", &lower).unwrap_or(t.fallback[2]),
        );
    }
    let id = find("fileNames", &lower)
        .or_else(|| {
            lower
                .match_indices('.')
                .find_map(|(i, _)| find("fileExtensions", &lower[i + 1..]))
        })
        .or_else(|| {
            lower
                .starts_with(".env.")
                .then(|| find("fileExtensions", "env"))
                .flatten()
        })
        .unwrap_or(t.fallback[0]);
    Icon(id, id)
}

// Box filter with alpha weighting prevents dark fringes on translucent edges.
fn pixels(index: usize) -> Option<(u32, u32, Vec<u8>)> {
    let mut bytes = Vec::new();
    theme()
        .archive
        .clone()
        .by_index(index)
        .ok()?
        .read_to_end(&mut bytes)
        .ok()?;
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().ok()?;
    let mut raw = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut raw).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let w = info.width as usize;
    let h = info.height as usize;
    let mut out = Vec::with_capacity(w * h / 4);
    for y in (0..h - 1).step_by(2) {
        for x in (0..w - 1).step_by(2) {
            let i = y * w + x;
            let mut sums = [0u32; 4];
            for j in [i, i + 1, i + w, i + w + 1] {
                let a = raw[4 * j + 3] as u32;
                for k in 0..3 {
                    sums[k] += a * raw[4 * j + k] as u32;
                }
                sums[3] += a;
            }
            for k in 0..3 {
                out.push((sums[k] / sums[3].max(1)) as u8);
            }
            out.push(((sums[3] + 2) / 4) as u8);
        }
    }
    Some((info.width / 2, info.height / 2, out))
}

pub(super) fn draw(
    layer: &mut DrawLayer,
    atlas: &mut GlyphAtlas,
    icon: Icon,
    open: bool,
    x: f32,
    mid: f32,
    alpha: f32,
) {
    let id = if open { icon.1 } else { icon.0 };
    let Some(uv) = atlas.sprite(id, || pixels(id)) else {
        return;
    };
    let sf = atlas.scale_factor.max(1.);
    let snap = |v: f32| (v * sf).round() / sf;
    layer.glyphs.push(GlyphInstance {
        rect: [snap(x), snap(mid - 8.), snap(16.), snap(16.)],
        uv,
        color: [1., 1., 1., alpha],
    });
}

#[test]
fn material_icons_match_names_extensions_and_folders() {
    assert_ne!(
        classify("package.json", false),
        classify("test.json", false)
    );
    assert_eq!(classify("TEST.RS", false), classify("src.rs", false));
    assert_ne!(classify("src", true).0, classify("src", true).1);
    for (name, folder) in [
        ("src", true),
        ("main.rs", false),
        ("README.md", false),
        ("a.toml", false),
        ("lib.ts", false),
        ("file.xxyz", false),
    ] {
        let icon = classify(name, folder);
        let (w, h, rgba) = pixels(icon.0).unwrap();
        assert_eq!(rgba.len(), (w * h * 4) as usize);
        assert!(rgba.chunks_exact(4).any(|p| p[3] > 0));
    }
}
