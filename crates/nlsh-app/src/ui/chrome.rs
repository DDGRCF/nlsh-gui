//! Custom decorations share the existing toolbar, including on Wayland.
use super::cockpit::{point_in_rect, UiState};
use crate::render::{theme::*, DrawLayer, GlyphAtlas};
use winit::window::{CursorIcon, ResizeDirection as Edge};
const BUTTON: f32 = 32.;
const RIGHT: f32 = 5.;

fn rect(width: f32, i: usize) -> [f32; 4] {
    [
        width - RIGHT - BUTTON * (3 - i) as f32,
        4.,
        BUTTON,
        TOP_BAR_H - 8.,
    ]
}
pub fn button(ui: &UiState, pos: (f32, f32)) -> Option<usize> {
    (0..3).find(|&i| point_in_rect(Some(pos), rect(ui.width, i)))
}
pub fn draw(layer: &mut DrawLayer, atlas: &mut GlyphAtlas, ui: &UiState, w: f32) -> f32 {
    let left = rect(w, 0)[0];
    layer.push_rect(
        left - 4.,
        9.,
        1.,
        TOP_BAR_H - 18.,
        rgba_hex(BORDER_STRONG, 0.6),
    );
    for i in 0..3 {
        let r = rect(w, i);
        let hover = point_in_rect(ui.hover_pos, r);
        if hover {
            layer.push_rounded_rect(
                r[0] + 1.,
                r[1],
                r[2] - 2.,
                r[3],
                6.,
                rgba_hex(if i == 2 { 0xC54145 } else { BG_HOVER }, 1.),
                0.,
                [0.; 4],
            );
        }
        let color = if hover { 0xffffff } else { TEXT_SECONDARY };
        let ink = rgba_hex(color, 0.94);
        let cx = r[0] + BUTTON / 2.;
        let cy = TOP_BAR_H / 2.;
        match i {
            0 => layer.push_rect(cx - 5., cy + 2., 10., 1.2, ink),
            1 => {
                let d = if ui.window_maximized { 1.5 } else { 0. };
                if d > 0. {
                    layer.push_rounded_rect(cx - 3., cy - 6., 9., 9., 1.5, [0.; 4], 1., ink);
                }
                layer.push_rounded_rect(
                    cx - 5. - d,
                    cy - 5. + d,
                    10.,
                    10.,
                    1.5,
                    rgba_hex(if hover { BG_HOVER } else { BG_L0 }, 1.),
                    1.1,
                    ink,
                );
            }
            _ => {
                let tw = atlas.measure_text_width("×", 17., false);
                layer.push_text(
                    atlas,
                    "×",
                    cx - tw / 2.,
                    super::cockpit::text_y_centered(0., TOP_BAR_H, 17.),
                    17.,
                    color,
                    1.,
                    false,
                    false,
                    None,
                );
            }
        }
    }
    left - 10.
}

pub fn edge(ui: &UiState, (x, y): (f32, f32)) -> Option<(Edge, CursorIcon)> {
    if ui.window_maximized {
        return None;
    }
    let (dx, dy) = (x.min(ui.width - x), y.min(ui.height - y));
    if dx >= 4. && dy >= 4. {
        return None;
    }
    let e = if dx < 12. && dy < 12. {
        match (x < 12., y < 12.) {
            (true, true) => (Edge::NorthWest, CursorIcon::NwResize),
            (true, false) => (Edge::SouthWest, CursorIcon::SwResize),
            (false, true) => (Edge::NorthEast, CursorIcon::NeResize),
            _ => (Edge::SouthEast, CursorIcon::SeResize),
        }
    } else if dx < 4. {
        if x < 4. {
            (Edge::West, CursorIcon::WResize)
        } else {
            (Edge::East, CursorIcon::EResize)
        }
    } else if y < 4. {
        (Edge::North, CursorIcon::NResize)
    } else {
        (Edge::South, CursorIcon::SResize)
    };
    Some(e)
}

#[test]
fn window_buttons_do_not_conflict_with_resize() {
    let mut ui = UiState::default();
    for width in [360., 1280.] {
        ui.width = width;
        for i in 0..3 {
            let p = (rect(width, i)[0] + 16., 17.);
            assert_eq!(button(&ui, p), Some(i));
            assert!(edge(&ui, p).is_none());
        }
    }
    assert_eq!(edge(&ui, (1., 1.)).unwrap().0, Edge::NorthWest);
    ui.window_maximized = true;
    assert!(edge(&ui, (1., 1.)).is_none());
}
