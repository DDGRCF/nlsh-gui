use alacritty_terminal::event::{Event as AlacEvent, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, CursorStyle, NamedColor, Processor, Rgb};
use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, ModifiersState, NamedKey};

#[derive(Debug, Clone)]
pub struct RenderCell {
    pub ch: char,
    pub fg: [u8; 4],
    pub bg: [u8; 4],
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub wide_spacer: bool,
}

impl Default for RenderCell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: [0xE6, 0xED, 0xF3, 0xFF],
            bg: [0x12, 0x15, 0x1D, 0xFF],
            bold: false,
            italic: false,
            underline: false,
            wide_spacer: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RenderGrid {
    pub cols: u16,
    pub rows: u16,
    pub cells: Vec<RenderCell>,
    pub cursor_col: u16,
    pub cursor_row: u16,
    pub cursor_visible: bool,
    pub cursor_shape: CursorShape,
    #[allow(dead_code)]
    pub display_offset: usize,
    #[allow(dead_code)]
    pub is_alt_screen: bool,
}

impl RenderGrid {
    pub fn cursor_rect(&self, x: f32, y: f32, cw: f32, lh: f32) -> [f32; 4] {
        match self.cursor_shape {
            CursorShape::Beam => [x, y + 1., 2., lh - 2.],
            CursorShape::Underline => [x, y + lh - 2., cw, 2.],
            CursorShape::Hidden => [x, y, 0., 0.],
            CursorShape::Block | CursorShape::HollowBlock => [x, y + 1., cw, lh - 2.],
        }
    }
}

/// 终端状态机抽象接口（默认使用纯 Rust AlacrittyVtBackend，保留替换 libghostty-vt 边界）
pub trait VtBackend {
    fn feed(&mut self, bytes: &[u8]);
    fn resize(&mut self, cols: u16, rows: u16);
    fn scroll_lines(&mut self, delta: i32);
    fn scroll_to_bottom(&mut self);
    #[allow(dead_code)]
    fn display_offset(&self) -> usize;
    fn snapshot(&self) -> RenderGrid;
    fn tail_plain_text(&self, max_lines: usize) -> Vec<String>;
    fn is_alt_screen(&self) -> bool;
    #[allow(dead_code)]
    fn cols(&self) -> u16;
    #[allow(dead_code)]
    fn rows(&self) -> u16;
}

#[derive(Clone, Default)]
struct NoopProxy;

impl EventListener for NoopProxy {
    fn send_event(&self, _event: AlacEvent) {}
}

struct TermSize {
    cols: usize,
    rows: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct AlacrittyVtBackend {
    term: Term<NoopProxy>,
    history_limit:usize,
    processor: Processor,
    dirty: bool,
    cols: u16,
    rows: u16,
}

impl AlacrittyVtBackend {
    pub fn limit_history(&mut self,limit:usize){
        if limit==self.history_limit || self.display_offset()!=0 {return;}
        self.history_limit=limit;
        self.term.set_options(Self::options(limit));
    }
    fn options(scrolling_history:usize)->TermConfig{
        TermConfig{scrolling_history,default_cursor_style: CursorStyle {shape:CursorShape::Beam,..Default::default()},..Default::default()}
    }
    pub fn new(cols: u16, rows: u16) -> Self {
        let cols = cols.max(4);
        let rows = rows.max(2);
        let cfg=Self::options(4000);
        let size = TermSize {
            cols: cols as usize,
            rows: rows as usize,
        };
        let term = Term::new(cfg, &size, NoopProxy);
        Self {
            term,
            history_limit:4000,
            processor: Processor::new(),
            dirty: true,
            cols,
            rows,
        }
    }
}

impl VtBackend for AlacrittyVtBackend {
    fn feed(&mut self, bytes: &[u8]) {
        self.dirty |= !bytes.is_empty();
        self.processor.advance(&mut self.term, bytes);
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(4);
        let rows = rows.max(2);
        if self.cols == cols && self.rows == rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        let size = TermSize {
            cols: cols as usize,
            rows: rows as usize,
        };
        self.dirty = true;
        self.term.resize(size);
    }

    fn scroll_lines(&mut self, delta: i32) {
        use alacritty_terminal::grid::Scroll;
        if delta != 0 {
            self.term.scroll_display(Scroll::Delta(delta));
            self.dirty = true;
        }
    }

    fn scroll_to_bottom(&mut self) {
        use alacritty_terminal::grid::Scroll;
        self.dirty |= self.display_offset() != 0;
        self.term.scroll_display(Scroll::Bottom);
    }

    fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    fn is_alt_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    fn cols(&self) -> u16 {
        self.cols
    }

    fn rows(&self) -> u16 {
        self.rows
    }

    fn tail_plain_text(&self, max_lines: usize) -> Vec<String> {
        let grid = self.term.grid();
        let rows = self.rows as i32;
        let cols = self.cols as usize;
        let mut lines = Vec::new();
        for r in (0..rows).rev() {
            let line = Line(r);
            let mut s = String::new();
            for c in 0..cols {
                let cell = &grid[Point::new(line, Column(c))];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                s.push(cell.c);
            }
            let trimmed = s.trim_end().to_string();
            if !trimmed.is_empty() {
                lines.push(trimmed);
                if lines.len() >= max_lines {
                    break;
                }
            }
        }
        lines.reverse();
        lines.truncate(max_lines);
        lines
    }

    fn snapshot(&self) -> RenderGrid {
        self.build_grid(Vec::new())
    }
}

impl AlacrittyVtBackend {
    // One visible snapshot per pane. Layout-only frames reuse the resolved colors
    // and cell flags; output reuses the backing allocation.
    pub fn refresh_grid(&mut self, grid: &mut RenderGrid) {
        if !self.dirty && grid.cols == self.cols && grid.rows == self.rows {
            return;
        }
        *grid = self.build_grid(std::mem::take(&mut grid.cells));
        self.dirty = false;
    }

    fn build_grid(&self, mut cells: Vec<RenderCell>) -> RenderGrid {
        let content = self.term.renderable_content();
        let cols = self.cols as usize;
        let rows = self.rows as usize;
        let len = cols * rows;
        if cells.capacity() > len * 4 {
            cells = Vec::with_capacity(len);
        }
        cells.clear();
        cells.resize(len, RenderCell::default());

        for indexed in content.display_iter {
            let line_idx = indexed.point.line.0 + content.display_offset as i32;
            let col_idx = indexed.point.column.0;
            if line_idx < 0 || line_idx >= rows as i32 || col_idx >= cols {
                continue;
            }
            let cell = indexed.cell;
            let mut fg = resolve_color(cell.fg, content.colors, true);
            let mut bg = resolve_color(cell.bg, content.colors, false);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg[0] = (fg[0] as u16 * 3 / 4) as u8;
                fg[1] = (fg[1] as u16 * 3 / 4) as u8;
                fg[2] = (fg[2] as u16 * 3 / 4) as u8;
            }
            let idx = (line_idx as usize) * cols + col_idx;
            cells[idx] = RenderCell {
                ch: cell.c,
                fg,
                bg,
                bold: cell.flags.contains(Flags::BOLD),
                italic: cell.flags.contains(Flags::ITALIC),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                wide_spacer: cell.flags.contains(Flags::WIDE_CHAR_SPACER),
            };
        }

        let cur = content.cursor;
        let cur_line = cur.point.line.0 + content.display_offset as i32;
        let cursor_visible = content.mode.contains(TermMode::SHOW_CURSOR)
            && cur_line >= 0
            && cur_line < rows as i32
            && cur.point.column.0 < cols;

        RenderGrid {
            cols: self.cols,
            rows: self.rows,
            cells,
            cursor_col: cur.point.column.0.min(cols.saturating_sub(1)) as u16,
            cursor_row: cur_line.clamp(0, rows.saturating_sub(1) as i32) as u16,
            cursor_visible,
            cursor_shape: cur.shape,
            display_offset: content.display_offset,
            is_alt_screen: content.mode.contains(TermMode::ALT_SCREEN),
        }
    }
}

fn resolve_color(
    c: Color,
    colors: &alacritty_terminal::term::color::Colors,
    is_fg: bool,
) -> [u8; 4] {
    match c {
        Color::Spec(Rgb { r, g, b }) => [r, g, b, 0xFF],
        Color::Named(named) => {
            if let Some(rgb) = colors[named] {
                return [rgb.r, rgb.g, rgb.b, 0xFF];
            }
            default_named_rgb(named, is_fg)
        }
        Color::Indexed(idx) => {
            if let Some(rgb) = colors[idx as usize] {
                return [rgb.r, rgb.g, rgb.b, 0xFF];
            }
            indexed_256_rgb(idx)
        }
    }
}

fn default_named_rgb(named: NamedColor, is_fg: bool) -> [u8; 4] {
    match named {
        NamedColor::Foreground | NamedColor::BrightForeground => [0xE6, 0xED, 0xF3, 0xFF],
        NamedColor::Background => [0x12, 0x15, 0x1D, 0xFF],
        NamedColor::Black => [0x16, 0x1B, 0x22, 0xFF],
        NamedColor::Red => [0xF8, 0x51, 0x49, 0xFF],
        NamedColor::Green => [0x3F, 0xB9, 0x50, 0xFF],
        NamedColor::Yellow => [0xD2, 0x99, 0x22, 0xFF],
        NamedColor::Blue => [0x58, 0xA6, 0xFF, 0xFF],
        NamedColor::Magenta => [0xBC, 0x8C, 0xFF, 0xFF],
        NamedColor::Cyan => [0x39, 0xC5, 0xCF, 0xFF],
        NamedColor::White => [0xB1, 0xBA, 0xC4, 0xFF],
        NamedColor::BrightBlack => [0x6E, 0x76, 0x81, 0xFF],
        NamedColor::BrightRed => [0xFF, 0x7B, 0x72, 0xFF],
        NamedColor::BrightGreen => [0x56, 0xD3, 0x64, 0xFF],
        NamedColor::BrightYellow => [0xE3, 0xB3, 0x41, 0xFF],
        NamedColor::BrightBlue => [0x79, 0xC0, 0xFF, 0xFF],
        NamedColor::BrightMagenta => [0xD2, 0xA8, 0xFF, 0xFF],
        NamedColor::BrightCyan => [0x56, 0xD4, 0xDD, 0xFF],
        NamedColor::BrightWhite => [0xF0, 0xF6, 0xFC, 0xFF],
        _ => {
            if is_fg {
                [0xE6, 0xED, 0xF3, 0xFF]
            } else {
                [0x12, 0x15, 0x1D, 0xFF]
            }
        }
    }
}

fn indexed_256_rgb(idx: u8) -> [u8; 4] {
    if idx < 16 {
        let named = match idx {
            0 => NamedColor::Black,
            1 => NamedColor::Red,
            2 => NamedColor::Green,
            3 => NamedColor::Yellow,
            4 => NamedColor::Blue,
            5 => NamedColor::Magenta,
            6 => NamedColor::Cyan,
            7 => NamedColor::White,
            8 => NamedColor::BrightBlack,
            9 => NamedColor::BrightRed,
            10 => NamedColor::BrightGreen,
            11 => NamedColor::BrightYellow,
            12 => NamedColor::BrightBlue,
            13 => NamedColor::BrightMagenta,
            14 => NamedColor::BrightCyan,
            _ => NamedColor::BrightWhite,
        };
        return default_named_rgb(named, true);
    }
    if idx < 232 {
        let i = idx - 16;
        let r = i / 36;
        let g = (i % 36) / 6;
        let b = i % 6;
        let lvl = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
        return [lvl(r), lvl(g), lvl(b), 0xFF];
    }
    let gray = 8 + (idx - 232) * 10;
    [gray, gray, gray, 0xFF]
}

/// 将 winit 按键事件编码为标准 VT 字节流（用于聚焦 PaneTerminal 时的键盘透传）
pub fn encode_winit_key(ev: &KeyEvent, mods: ModifiersState) -> Option<Vec<u8>> {
    if ev.state != ElementState::Pressed {
        return None;
    }
    let ctrl = mods.control_key();
    let alt = mods.alt_key();
    let shift = mods.shift_key();
    let mut out = Vec::new();
    if alt {
        out.push(0x1b);
    }
    match &ev.logical_key {
        Key::Named(named) => match named {
            NamedKey::Enter => out.push(b'\r'),
            NamedKey::Backspace => out.push(0x7f),
            NamedKey::Tab => {
                if shift {
                    out.extend_from_slice(b"\x1b[Z");
                } else {
                    out.push(b'\t');
                }
            }
            NamedKey::Escape => out.push(0x1b),
            NamedKey::ArrowUp => out.extend_from_slice(b"\x1b[A"),
            NamedKey::ArrowDown => out.extend_from_slice(b"\x1b[B"),
            NamedKey::ArrowRight => out.extend_from_slice(b"\x1b[C"),
            NamedKey::ArrowLeft => out.extend_from_slice(b"\x1b[D"),
            NamedKey::Home => out.extend_from_slice(b"\x1b[H"),
            NamedKey::End => out.extend_from_slice(b"\x1b[F"),
            NamedKey::Delete => out.extend_from_slice(b"\x1b[3~"),
            NamedKey::PageUp => out.extend_from_slice(b"\x1b[5~"),
            NamedKey::PageDown => out.extend_from_slice(b"\x1b[6~"),
            NamedKey::Space => {
                if ctrl {
                    out.push(0);
                } else {
                    out.push(b' ');
                }
            }
            NamedKey::F1 => out.extend_from_slice(b"\x1bOP"),
            NamedKey::F2 => out.extend_from_slice(b"\x1bOQ"),
            NamedKey::F3 => out.extend_from_slice(b"\x1bOR"),
            NamedKey::F4 => out.extend_from_slice(b"\x1bOS"),
            NamedKey::F5 => out.extend_from_slice(b"\x1b[15~"),
            NamedKey::F6 => out.extend_from_slice(b"\x1b[17~"),
            NamedKey::F7 => out.extend_from_slice(b"\x1b[18~"),
            NamedKey::F8 => out.extend_from_slice(b"\x1b[19~"),
            NamedKey::F9 => out.extend_from_slice(b"\x1b[20~"),
            NamedKey::F10 => out.extend_from_slice(b"\x1b[21~"),
            NamedKey::F11 => out.extend_from_slice(b"\x1b[23~"),
            NamedKey::F12 => out.extend_from_slice(b"\x1b[24~"),
            _ => return None,
        },
        Key::Character(s) => {
            if ctrl {
                let ch = s.chars().next()?.to_ascii_lowercase();
                if ('a'..='z').contains(&ch) {
                    out.push((ch as u8) & 0x1f);
                } else if ch == ' ' {
                    out.push(0);
                } else {
                    out.extend_from_slice(s.as_bytes());
                }
            } else {
                out.extend_from_slice(s.as_bytes());
            }
        }
        _ => {
            if let Some(txt) = &ev.text {
                if !ctrl && !txt.is_empty() {
                    out.extend_from_slice(txt.as_bytes());
                } else {
                    return None;
                }
            } else {
                return None;
            }
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_history_preserves_reading_position_and_releases_old_rows() {
        let mut vt = AlacrittyVtBackend::new(40, 5);
        vt.feed(&b"entry\r\n".repeat(800));
        vt.scroll_lines(300);
        vt.limit_history(128);
        assert_eq!(vt.display_offset(), 300);
        vt.scroll_to_bottom();
        vt.limit_history(128);
        assert_eq!(vt.term.grid().history_size(), 128);
        vt.limit_history(4000);
        vt.feed(&b"new\r\n".repeat(16));
        assert_eq!(vt.term.grid().history_size(), 144);
    }

    #[test]
    fn beam_is_default_but_applications_can_change_and_reset_it() {
        let mut vt = AlacrittyVtBackend::new(80, 24);
        let rect = |vt: &AlacrittyVtBackend| vt.snapshot().cursor_rect(10., 20., 8., 18.);
        assert_eq!(rect(&vt), [10., 21., 2., 16.]);
        vt.feed(b"\x1b[2 q");
        assert_eq!(rect(&vt), [10., 21., 8., 16.]);
        vt.feed(b"\x1b[4 q");
        assert_eq!(rect(&vt), [10., 36., 8., 2.]);
        vt.feed(b"\x1b[0 q");
        assert_eq!(rect(&vt), [10., 21., 2., 16.]);
    }


    #[test]
    fn visible_grid_reuses_storage_and_refreshes_after_scroll_resize_and_reveal() {
        let mut vt = AlacrittyVtBackend::new(40, 4);
        let mut grid = RenderGrid::default();
        vt.feed(b"one");
        vt.refresh_grid(&mut grid);
        let ptr = grid.cells.as_ptr();
        vt.refresh_grid(&mut grid);
        assert_eq!(ptr, grid.cells.as_ptr());
        vt.feed(b"\r\ntwo\r\nthree\r\nfour\r\nfive");
        vt.refresh_grid(&mut grid);
        assert_eq!(ptr, grid.cells.as_ptr());
        assert_eq!(grid.cells[0].ch, 't');
        vt.scroll_lines(1);
        vt.refresh_grid(&mut grid);
        assert_eq!(grid.cells[0].ch, 'o');
        vt.scroll_to_bottom();
        vt.refresh_grid(&mut grid);
        assert_eq!(grid.display_offset, 0);
        vt.resize(20, 8);
        vt.refresh_grid(&mut grid);
        assert_eq!((grid.cols,grid.rows), (20,8));
        grid = RenderGrid::default();
        vt.refresh_grid(&mut grid);
        assert_eq!(grid.cells.len(),160);
    }

    #[test]
    fn alacritty_vt_renders_cjk_and_colors() {
        let mut vt = AlacrittyVtBackend::new(40, 10);
        vt.feed(b"\x1b[32mOK\x1b[0m \xe4\xb8\xad\xe6\x96\x87\r\nerr line");
        let grid = vt.snapshot();
        assert_eq!(grid.cells[0].ch, 'O');
        assert_eq!(grid.cells[0].fg, [0x3F, 0xB9, 0x50, 0xFF]);
        assert!(vt.tail_plain_text(0).is_empty());
        assert_eq!(vt.tail_plain_text(1), ["err line"]);
        let tail = vt.tail_plain_text(5);
        assert_eq!(tail.last().unwrap(), "err line");
        assert!(tail.iter().any(|l| l.contains("中文")));
        assert!(tail.iter().any(|l| l.contains("err line")));
    }
}
