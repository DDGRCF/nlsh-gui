use cosmic_text::{Attrs, Buffer, CacheKey, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent};
use std::collections::HashMap;
use std::path::PathBuf;

pub const ATLAS_SIZE: u32 = 2048;

#[derive(Debug, Clone, Copy)]
pub struct AtlasGlyph {
    pub uv: [f32; 4], // u0, v0, u1, v1
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub is_color: bool,
}

#[derive(Debug, Clone)]
pub struct PositionedGlyph {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub entry: AtlasGlyph,
}

// 仅缓存短 UI 标签，避免长期保留大段终端文本。缩放或重建图集时清空。
type LineKey = (String, u32, bool, bool, bool, Option<u32>);
type ShapedLine = (Vec<PositionedGlyph>, f32);

pub struct GlyphAtlas {
    generation: u64,
    lines: HashMap<LineKey, ShapedLine>,
    widths: HashMap<(String, u32, bool, bool), f32>,
    pub font_system: FontSystem,
    pub swash_cache: SwashCache,
    pub pixels: Vec<u8>, // Only the populated rows of the RGBA8 texture
    pub dirty: bool,
    cursor_x: u32,
    cursor_y: u32,
    shelf_h: u32,
    sprites: HashMap<usize,[f32;4]>,
    cache: HashMap<CacheKey, Option<AtlasGlyph>>,
    mono_char_cache: HashMap<(char, bool, bool, u32, u32), Option<PositionedGlyph>>,
    defaults: (String,String),
    pub mono_family: String,
    pub sans_family: String,
    pub mono_cell_w: f32,
    pub mono_line_h: f32,
    pub mono_font_size: f32,
    pub scale_factor: f32,
}

fn agent_glyph(text:&str)->bool {
    text.len()==4 && matches!(text.chars().next(),Some('\u{f5000}'..='\u{f5008}'))
}

impl GlyphAtlas {
    pub fn new(font_size: f32) -> Self {
        let mut font_system = FontSystem::new();
        // cosmic-text 禁 fontconfig 时确保加载常见系统字体目录与用户字体目录
        if font_system.db().faces().count() == 0 {
            font_system.db_mut().load_fonts_dir("/usr/share/fonts");
            if let Some(home) = std::env::var_os("HOME") {
                let user_fonts = PathBuf::from(home).join(".local/share/fonts");
                if user_fonts.exists() {
                    font_system.db_mut().load_fonts_dir(user_fonts);
                }
            }
        }

        font_system.db_mut().load_font_data(include_bytes!("../../assets/agent-icons/SidekickIcons.ttf").to_vec());
        let preferred = std::env::var("NLSH_MONO_FONT").unwrap_or_default();
        let mono_family = pick_family(
            &font_system,
            &[&preferred, "Maple Mono NF", "JetBrains Mono", "Liberation Mono", "DejaVu Sans Mono"],
            "monospace",
        );
        let sans_family = pick_family(
            &font_system,
            &["Inter", "Noto Sans CJK SC", "Liberation Sans", "DejaVu Sans"],
            "sans-serif",
        );

        let mut atlas = Self {
            generation: 0,
            lines: HashMap::new(),
            widths: HashMap::new(),
            font_system,
            swash_cache: SwashCache::new(),
            pixels: Vec::new(),
            dirty: true,
            cursor_x: 1,
            cursor_y: 1,
            shelf_h: 0,
            sprites:HashMap::new(),
            cache: HashMap::new(),
            mono_char_cache: HashMap::new(),
            defaults: (mono_family.clone(),sans_family.clone()),
            mono_family,
            sans_family,
            mono_cell_w: (font_size * 0.6).ceil(),
            mono_line_h: (font_size * 1.4).ceil(),
            mono_font_size: font_size,
            scale_factor: 1.0,
        };
        atlas.recompute_mono_metrics(font_size);
        atlas
    }

    pub fn family_names(&self, mono: bool) -> Vec<String> {
        let mut names: Vec<_> = self.font_system.db().faces()
            .filter(|face| !mono || face.monospaced)
            .filter(|face| face.post_script_name!="SidekickIcons-Regular")
            .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
            .collect();
        names.sort();
        names.dedup();
        names.insert(0, String::new());
        names
    }

    pub fn set_families(&mut self, terminal: &str, interface: &str) {
        let mono = pick_family(&self.font_system, &[terminal], &self.defaults.0);
        let sans = pick_family(&self.font_system, &[interface], &self.defaults.1);
        if self.mono_family != mono || self.sans_family != sans {
            self.mono_family = mono;
            self.sans_family = sans;
            self.reset_atlas();
            self.recompute_mono_metrics(self.mono_font_size);
        }
    }

    pub fn set_scale_factor(&mut self, scale: f32) {
        let sf = scale.clamp(1.0, 4.0);
        if (self.scale_factor - sf).abs() > 0.01 {
            self.scale_factor = sf;
            self.reset_atlas();
            self.recompute_mono_metrics(self.mono_font_size);
        }
    }

    pub fn set_font_size(&mut self, font_size: f32) {
        let clamped = font_size.clamp(10.0, 24.0);
        if (self.mono_font_size - clamped).abs() > 0.05 {
            self.mono_char_cache.clear();
            self.recompute_mono_metrics(clamped);
        }
    }

    pub fn recompute_mono_metrics(&mut self, font_size: f32) {
        let sf = self.scale_factor.max(1.0);
        self.mono_font_size = font_size;
        self.mono_line_h = ((font_size * 1.38) * sf).ceil() / sf;
        let phys_font = font_size * sf;
        let phys_line = (phys_font * 1.38).ceil();
        let metrics = Metrics::new(phys_font, phys_line);
        let mut buf = Buffer::new(&mut self.font_system, metrics);
        let attrs = Attrs::new().family(Family::Name(&self.mono_family));
        buf.set_text(&mut self.font_system, "MMMMMMMM", &attrs, Shaping::Advanced);
        buf.shape_until_scroll(&mut self.font_system, false);
        if let Some(run) = buf.layout_runs().next() {
            if let Some(g) = run.glyphs.first() {
                if g.w > 2.0 {
                    self.mono_cell_w = (g.w.round() / sf).max(5.0);
                }
            }
        }
    }

    pub fn release_cache(&mut self) {
        self.reset_atlas();
        self.pixels = Vec::new();
        self.swash_cache = SwashCache::new();
        self.cache.shrink_to_fit();
        self.lines.shrink_to_fit();
        self.widths.shrink_to_fit();
        self.mono_char_cache.shrink_to_fit();
    }

    fn reset_atlas(&mut self) {
        self.pixels.clear();
        self.sprites.clear();
        self.cache.clear();
        self.generation += 1;
        self.lines.clear();
        self.widths.clear();
        self.mono_char_cache.clear();
        self.cursor_x = 1;
        self.cursor_y = 1;
        self.shelf_h = 0;
        self.dirty = true;
    }

    fn reserve_pixels(&mut self,w:u32,h:u32)->(u32,u32){
        let pad = 1u32;
        if self.cursor_x + w + pad >= ATLAS_SIZE {
            self.cursor_x = 1;
            self.cursor_y += self.shelf_h + pad;
            self.shelf_h = 0;
        }
        if self.cursor_y + h + pad >= ATLAS_SIZE {
            self.reset_atlas();
        }
        let ax = self.cursor_x;
        let ay = self.cursor_y;
        self.cursor_x += w + pad;
        self.shelf_h = self.shelf_h.max(h);

        // Keep the one-pixel transparent gutter for bilinear sampling.
        let size = ((ay + h + pad) * ATLAS_SIZE * 4) as usize;
        if self.pixels.len() < size {
            self.pixels.resize(size, 0);
        }
        (ax,ay)
    }

    pub(crate) fn sprite(&mut self,id:usize,decode:impl FnOnce()->Option<(u32,u32,Vec<u8>)>)->Option<[f32;4]>{
        if let Some(&uv)=self.sprites.get(&id){return Some(uv);}
        let (w,h,bytes)=decode()?;
        if w+2>=ATLAS_SIZE || h+2>=ATLAS_SIZE || bytes.len()!=(4*w*h) as usize {return None;}
        let (x,y)=self.reserve_pixels(w,h);
        for (i,row) in bytes.chunks_exact(w as usize*4).enumerate(){
            let offset=4*((y as usize+i)*ATLAS_SIZE as usize+x as usize);
            self.pixels[offset..offset+row.len()].copy_from_slice(row);
        }
        self.dirty=true;
        let uv=[x,y,x+w,y+h].map(|v|v as f32/ATLAS_SIZE as f32);
        self.sprites.insert(id,uv);
        Some(uv)
    }

    fn alloc_and_upload(&mut self, key: CacheKey) -> Option<AtlasGlyph> {
        if let Some(cached) = self.cache.get(&key) {
            return *cached;
        }
        let img = self
            .swash_cache
            .get_image_uncached(&mut self.font_system, key)?;
        let w = img.placement.width;
        let h = img.placement.height;
        if w == 0 || h == 0 {
            self.cache.insert(key, None);
            return None;
        }
        let (ax,ay)=self.reserve_pixels(w,h);
        let is_color = matches!(img.content, SwashContent::Color);
        match img.content {
            SwashContent::Mask => {
                for row in 0..h {
                    for col in 0..w {
                        let a = img.data[(row * w + col) as usize];
                        let dst = (((ay + row) * ATLAS_SIZE + (ax + col)) * 4) as usize;
                        self.pixels[dst] = 255;
                        self.pixels[dst + 1] = 255;
                        self.pixels[dst + 2] = 255;
                        self.pixels[dst + 3] = a;
                    }
                }
            }
            SwashContent::Color => {
                for row in 0..h {
                    for col in 0..w {
                        let src = ((row * w + col) * 4) as usize;
                        let dst = (((ay + row) * ATLAS_SIZE + (ax + col)) * 4) as usize;
                        self.pixels[dst..dst + 4].copy_from_slice(&img.data[src..src + 4]);
                    }
                }
            }
            SwashContent::SubpixelMask => {
                for row in 0..h {
                    for col in 0..w {
                        let src = ((row * w + col) * 3) as usize;
                        let a = ((img.data[src] as u16
                            + img.data[src + 1] as u16
                            + img.data[src + 2] as u16)
                            / 3) as u8;
                        let dst = (((ay + row) * ATLAS_SIZE + (ax + col)) * 4) as usize;
                        self.pixels[dst] = 255;
                        self.pixels[dst + 1] = 255;
                        self.pixels[dst + 2] = 255;
                        self.pixels[dst + 3] = a;
                    }
                }
            }
        }
        self.dirty = true;

        let inv = 1.0 / ATLAS_SIZE as f32;
        let entry = AtlasGlyph {
            uv: [
                ax as f32 * inv,
                ay as f32 * inv,
                (ax + w) as f32 * inv,
                (ay + h) as f32 * inv,
            ],
            left: img.placement.left,
            top: img.placement.top,
            width: w,
            height: h,
            is_color,
        };
        self.cache.insert(key, Some(entry));
        Some(entry)
    }

    /// 排版单行文本并返回逻辑坐标下可绘制字形矩形（按 scale_factor 物理像素高清晰光栅化）
    pub fn shape_line(
        &mut self,
        text: &str,
        font_size: f32,
        mono: bool,
        bold: bool,
        italic: bool,
        max_width: Option<f32>,
    ) -> (Vec<PositionedGlyph>, f32) {
        if text.is_empty() {
            return (Vec::new(), 0.0);
        }
        let key = (text.len() <= 192 && (text.chars().nth(1).is_some() || agent_glyph(text))).then(|| {
            (text.to_owned(), font_size.to_bits(), mono, bold, italic, max_width.map(f32::to_bits))
        });
        if let Some(line) = key.as_ref().and_then(|k| self.lines.get(k)) {
            return line.clone();
        }
        let sf = self.scale_factor.max(1.0);
        let phys_font = font_size * sf;
        let phys_line_h = (phys_font * 1.38).ceil();
        let metrics = Metrics::new(phys_font, phys_line_h);
        let mut buf = Buffer::new(&mut self.font_system, metrics);
        let fam_name = if mono {
            self.mono_family.clone()
        } else if agent_glyph(text) {
            "Sidekick Icons".into()
        } else {
            self.sans_family.clone()
        };
        let mut attrs = Attrs::new().family(Family::Name(&fam_name));
        if bold {
            attrs = attrs.weight(cosmic_text::Weight::BOLD);
        }
        if italic {
            attrs = attrs.style(cosmic_text::Style::Italic);
        }
        buf.set_size(&mut self.font_system, max_width.map(|w| w * sf), None);
        buf.set_text(&mut self.font_system, text, &attrs, Shaping::Advanced);
        buf.shape_until_scroll(&mut self.font_system, false);

        let mut keys = Vec::new();
        let mut total_w = 0.0f32;
        if let Some(run) = buf.layout_runs().next() {
            total_w = run.line_w / sf;
            for g in run.glyphs.iter() {
                let phys = g.physical((0.0, 0.0), 1.0);
                keys.push((phys.cache_key, phys.x as f32, run.line_y + phys.y as f32));
            }
        }
        let generation = self.generation;
        let mut out = Vec::with_capacity(keys.len());
        for (k, px, py) in keys {
            if let Some(entry) = self.alloc_and_upload(k) {
                out.push(PositionedGlyph {
                    x: (px + entry.left as f32) / sf,
                    y: (py - entry.top as f32) / sf,
                    w: entry.width as f32 / sf,
                    h: entry.height as f32 / sf,
                    entry,
                });
            }
        }
        if let Some(key) = key.filter(|_| generation == self.generation) {
            if self.lines.len() >= 1024 {
                self.lines.clear();
            }
            self.lines.insert(key, (out.clone(), total_w));
        }
        (out, total_w)
    }

    /// O(1) 缓存单字符等宽终端网格光栅化，防止 8 面板 60fps 重复 shaping
    pub fn mono_char_glyph(
        &mut self,
        ch: char,
        font_size: f32,
        bold: bool,
        italic: bool,
    ) -> Option<PositionedGlyph> {
        if ch == ' ' || ch == '\0' {
            return None;
        }
        let key = (ch, bold, italic, font_size.to_bits(), self.scale_factor.to_bits());
        if let Some(cached) = self.mono_char_cache.get(&key) {
            return cached.clone();
        }
        let mut s = [0u8; 4];
        let txt = ch.encode_utf8(&mut s);
        let (glyphs, _) = self.shape_line(txt, font_size, true, bold, italic, None);
        let first = glyphs.into_iter().next();
        if self.mono_char_cache.len() > 8192 {
            self.mono_char_cache.clear();
        }
        self.mono_char_cache.insert(key, first.clone());
        first
    }

    pub fn measure_text_width(&mut self, text: &str, font_size: f32, mono: bool) -> f32 {
        self.measure_text_width_bold(text, font_size, mono, false)
    }

    pub fn measure_text_width_bold(
        &mut self,
        text: &str,
        font_size: f32,
        mono: bool,
        bold: bool,
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let key = (text.len() <= 192).then(|| (text.to_owned(), font_size.to_bits(), mono, bold));
        if let Some(width) = key.as_ref().and_then(|k| self.widths.get(k)) {
            return *width;
        }
        let sf = self.scale_factor.max(1.0);
        let phys_font = font_size * sf;
        let phys_line_h = (phys_font * 1.38).ceil();
        let metrics = Metrics::new(phys_font, phys_line_h);
        let mut buf = Buffer::new(&mut self.font_system, metrics);
        let fam = if mono {
            self.mono_family.as_str()
        } else if agent_glyph(text) {
            "Sidekick Icons"
        } else {
            self.sans_family.as_str()
        };
        let mut attrs = Attrs::new().family(Family::Name(fam));
        if bold {
            attrs = attrs.weight(cosmic_text::Weight::BOLD);
        }
        buf.set_text(&mut self.font_system, text, &attrs, Shaping::Advanced);
        buf.shape_until_scroll(&mut self.font_system, false);
        let width = buf.layout_runs().next().map(|r| r.line_w / sf).unwrap_or(0.0);
        if let Some(key) = key {
            if self.widths.len() >= 1024 {
                self.widths.clear();
            }
            self.widths.insert(key, width);
        }
        width
    }
}

fn pick_family(fs: &FontSystem, preferred: &[&str], fallback: &str) -> String {
    for &p in preferred {
        if fs
            .db()
            .faces()
            .any(|f| f.families.iter().any(|(name, _)| name.eq_ignore_ascii_case(p)))
        {
            return p.to_string();
        }
    }
    fallback.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_agent_marks_are_distinct_and_hidden_from_settings() {
        let mut atlas=GlyphAtlas::new(13.5);
        let mut uv=std::collections::HashSet::new();
        for c in '\u{f5000}'..='\u{f5008}'{
            let (glyphs,_)=atlas.shape_line(&c.to_string(),16.,false,false,false,None);
            assert_eq!(glyphs.len(),1);
            assert!(uv.insert(glyphs[0].entry.uv.map(f32::to_bits)));
        }
        assert!(!atlas.family_names(false).iter().any(|f|f=="Sidekick Icons"));
    }

    #[test]
    fn glyph_atlas_loads_system_fonts_and_rasterizes_cjk() {
        let mut atlas = GlyphAtlas::new(13.5);
        assert!(atlas.font_system.db().faces().count() > 0);
        let (glyphs, w) = atlas.shape_line("Claude 排查报错 OK", 13.0, false, false, false, None);
        assert!(w > 10.0);
        assert!(!glyphs.is_empty());

        assert!(!atlas.lines.is_empty());
        atlas.measure_text_width("测试标题", 13.0, false);
        assert!(!atlas.widths.is_empty());
        atlas.set_scale_factor(2.0);
        assert!(atlas.lines.is_empty() && atlas.widths.is_empty());
        let (glyphs2, w2) = atlas.shape_line("Claude 排查报错 OK", 13.0, false, false, false, None);
        assert!(!glyphs2.is_empty());
        assert!((w2 - w).abs() < 4.0);
        assert!(atlas.pixels.len() < (ATLAS_SIZE * ATLAS_SIZE * 4) as usize);
        atlas.release_cache();
        assert_eq!(atlas.pixels.capacity(), 0);
        assert!(atlas.lines.is_empty() && atlas.cache.is_empty());
        let (restored, width) = atlas.shape_line("Claude 排查报错 OK", 13.0, false, false, false, None);
        assert_eq!(restored.len(), glyphs2.len());
        assert_eq!(width, w2);
        assert!(atlas.dirty && !atlas.pixels.is_empty());
    }
}
