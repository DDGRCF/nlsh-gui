//! Detect explicit warning diagnostics on the PTY reader, independent of scrollback.
use alacritty_terminal::vte::{Parser, Perform};

#[derive(Default)]
struct Line {
    text: String,
    warned: bool,
}
impl Line {
    fn finish(&mut self) {
        let s = self.text.trim_start();
        self.warned |= [
            "warning:",
            "warning[",
            "[warn]",
            "[warning]",
            "warn:",
            "警告:",
            "警告：",
        ]
        .iter()
        .any(|marker| s.starts_with(marker))
            || s.contains(": warning:")
            || s.contains(": warning ")
            || s.contains(": 警告：")
            || s.starts_with("warn ")
            || s.starts_with("npm warn ");
        self.text.clear();
    }
}
impl Perform for Line {
    fn print(&mut self, ch: char) {
        if !self.warned && self.text.len() < 2048 {
            self.text.push(ch.to_ascii_lowercase());
        }
    }
    fn execute(&mut self, byte: u8) {
        if matches!(byte, b'\n' | b'\r') {
            self.finish()
        }
    }
}

#[derive(Default)]
pub(super) struct Warnings {
    parser: Parser,
    line: Line,
}
impl Warnings {
    pub(super) fn feed(&mut self, bytes: &[u8]) -> bool {
        if !self.line.warned {
            self.parser.advance(&mut self.line, bytes);
            if bytes.is_empty() {
                self.line.finish();
            }
        }
        self.line.warned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn warnings_preserve_partial_lines_and_ignore_ansi() {
        let mut w = Warnings::default();
        assert!(!w.feed(b"0 warnings\r\nno warnings: fine\n\x1b[33mWar"));
        assert!(!w.feed(b"ning\x1b[0m: skipped"));
        assert!(w.feed(b""));
        assert!(Warnings::default().feed(b"main.c:21:5: warning: unused\n"));
        assert!(Warnings::default().feed("警告：目录为空\n".as_bytes()));
    }
}
