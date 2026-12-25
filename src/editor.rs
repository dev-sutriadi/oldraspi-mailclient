//! A text area of several lines with soft wrapping, selection and undo. Also used, read only,
//! for the text of received messages.

use ruztpi_field::clipboard;
use ruztpi_ui::draw::{Canvas, Fonts, Rect, DARK, HILITE, LIGHT};

pub const ROW: i32 = 15;
const UNDO: usize = 40;

#[derive(Default)]
pub struct Editor {
    text: String,
    cursor: usize,
    anchor: usize,
    /// Start and end of every screen line, for the width in `wrapped`.
    rows: Vec<(usize, usize)>,
    wrapped: i32,
    pub top: usize,
    undo: Vec<(String, usize)>,
    pub read_only: bool,
}

/// Cuts `text` into screen lines no wider than `max`, at spaces where possible. Each line is
/// given by its byte range, without the line feed.
pub fn wrap(text: &str, max: i32, mut width: impl FnMut(char) -> i32) -> Vec<(usize, usize)> {
    let mut rows = Vec::new();
    let (mut start, mut used) = (0, 0);
    // Where the line could be broken, and the width up to there.
    let mut space: Option<(usize, i32)> = None;
    for (i, c) in text.char_indices() {
        if c == '\n' {
            rows.push((start, i));
            (start, used, space) = (i + 1, 0, None);
            continue;
        }
        let w = width(c);
        if used + w > max && i > start && c != ' ' {
            let (at, before) = space.take().unwrap_or((i, used));
            rows.push((start, at));
            start = at;
            used -= before;
        }
        used += w;
        if c == ' ' {
            space = Some((i + 1, used));
        }
    }
    rows.push((start, text.len()));
    rows
}

impl Editor {
    pub fn new(text: String, read_only: bool) -> Self {
        Editor { text, read_only, ..Default::default() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn selection(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }

    pub fn layout(&mut self, f: &mut Fonts, width: i32) {
        if width != self.wrapped || self.rows.is_empty() {
            let mut cache = std::collections::HashMap::new();
            self.rows = wrap(&self.text, width.max(20), |c| {
                *cache.entry(c).or_insert_with(|| f.width(c.encode_utf8(&mut [0; 4])))
            });
            self.wrapped = width;
        }
    }

    pub fn lines(&self) -> usize {
        self.rows.len()
    }

    fn row_of(&self, at: usize) -> usize {
        self.rows.iter().rposition(|r| r.0 <= at).unwrap_or(0)
    }

    /// Scrolls so that the cursor is among the `visible` lines.
    pub fn follow(&mut self, f: &mut Fonts, visible: usize) {
        self.layout(f, self.wrapped);
        let row = self.row_of(self.cursor);
        self.top = self.top.min(row).max((row + 1).saturating_sub(visible.max(1)));
    }

    fn remember(&mut self) {
        if self.undo.len() == UNDO {
            self.undo.remove(0);
        }
        self.undo.push((self.text.clone(), self.cursor));
    }

    fn replace(&mut self, from: usize, to: usize, with: &str) {
        self.text.replace_range(from..to, with);
        self.cursor = from + with.len();
        self.anchor = self.cursor;
        self.rows.clear();
    }

    pub fn insert(&mut self, with: &str) {
        if !self.read_only {
            self.remember();
            let (a, b) = self.selection();
            self.replace(a, b, with);
        }
    }

    fn before(&self, at: usize) -> usize {
        self.text[..at].chars().next_back().map_or(0, |c| at - c.len_utf8())
    }

    fn after(&self, at: usize) -> usize {
        self.text[at..].chars().next().map_or(at, |c| at + c.len_utf8())
    }

    fn go(&mut self, at: usize, shift: bool) {
        self.cursor = at;
        if !shift {
            self.anchor = at;
        }
    }

    /// The byte position nearest to `x` pixels in a screen line.
    fn column(&self, f: &mut Fonts, row: usize, x: i32) -> usize {
        let Some(&(a, b)) = self.rows.get(row) else { return self.text.len() };
        let mut used = 0;
        for (i, c) in self.text[a..b].char_indices() {
            let w = f.width(c.encode_utf8(&mut [0; 4]));
            if x < used + w / 2 {
                return a + i;
            }
            used += w;
        }
        b
    }

    fn vertical(&mut self, f: &mut Fonts, by: isize, shift: bool) {
        let row = self.row_of(self.cursor);
        let x = self.rows.get(row).map_or(0, |r| f.width(&self.text[r.0..self.cursor.min(r.1)]));
        let target = row.saturating_add_signed(by).min(self.rows.len().saturating_sub(1));
        let at = self.column(f, target, x);
        self.go(at, shift);
    }

    /// A key by X11 symbol. Answers whether it was used.
    pub fn key(&mut self, f: &mut Fonts, symbol: u32, ctrl: bool, shift: bool, visible: usize) -> bool {
        self.layout(f, self.wrapped);
        if ctrl {
            match symbol {
                0x61 | 0x41 => (self.anchor, self.cursor) = (0, self.text.len()),
                0x63 | 0x43 | 0xff63 => {
                    let (a, b) = self.selection();
                    if a < b {
                        clipboard::copy(&self.text[a..b]);
                    }
                    return true;
                }
                0x78 | 0x58 if !self.read_only => {
                    let (a, b) = self.selection();
                    if a < b {
                        clipboard::copy(&self.text[a..b]);
                        self.insert("");
                    }
                }
                0x76 | 0x56 => self.insert(&clipboard::paste().replace('\r', "").replace('\t', "    ")),
                0x7a | 0x5a => {
                    if let Some((text, cursor)) = self.undo.pop() {
                        (self.text, self.cursor, self.anchor) = (text, cursor, cursor);
                        self.rows.clear();
                    }
                }
                0xff50 => self.go(0, shift),
                0xff57 => self.go(self.text.len(), shift),
                _ => return false,
            }
        } else if self.read_only {
            let page = visible.saturating_sub(1).max(1);
            let max = self.rows.len().saturating_sub(visible);
            self.top = match symbol {
                0xff52 => self.top.saturating_sub(1),
                0xff54 => self.top + 1,
                0xff55 => self.top.saturating_sub(page),
                0xff56 | 0x20 => self.top + page,
                0xff50 => 0,
                0xff57 => max,
                _ => return false,
            }
            .min(max);
            return true;
        } else {
            let row = self.row_of(self.cursor);
            match symbol {
                0xff51 => self.go(self.before(self.cursor), shift),
                0xff53 => self.go(self.after(self.cursor), shift),
                0xff52 => self.vertical(f, -1, shift),
                0xff54 => self.vertical(f, 1, shift),
                0xff55 => self.vertical(f, -(visible as isize), shift),
                0xff56 => self.vertical(f, visible as isize, shift),
                0xff50 => self.go(self.rows[row].0, shift),
                0xff57 => self.go(self.rows[row].1, shift),
                0xff0d | 0xff8d => self.insert("\n"),
                0xff08 | 0xffff => {
                    let (mut a, mut b) = self.selection();
                    if a == b {
                        if symbol == 0xff08 { a = self.before(a) } else { b = self.after(b) }
                    }
                    if a < b {
                        self.remember();
                        self.replace(a, b, "");
                    }
                }
                _ => {
                    let c = match symbol {
                        0x20..=0x7e | 0xa0..=0xff => char::from_u32(symbol),
                        0x0100_0100..=0x0110_ffff => char::from_u32(symbol - 0x0100_0000),
                        0xffaa..=0xffb9 => char::from_u32(symbol - 0xff80),
                        _ => None,
                    };
                    let Some(c) = c else { return false };
                    self.insert(c.encode_utf8(&mut [0; 4]));
                }
            }
        }
        self.follow(f, visible);
        true
    }

    /// A click or a drag at a point relative to the first visible line.
    pub fn point(&mut self, f: &mut Fonts, x: i32, y: i32, drag: bool) {
        self.layout(f, self.wrapped);
        let row = (self.top as isize + (y / ROW) as isize - isize::from(y < 0)).max(0) as usize;
        let row = row.min(self.rows.len().saturating_sub(1));
        let at = self.column(f, row, x);
        self.go(at, drag);
    }

    pub fn wheel(&mut self, down: bool, visible: usize) {
        let max = self.rows.len().saturating_sub(visible);
        self.top = if down { (self.top + 3).min(max) } else { self.top.saturating_sub(3) };
    }

    pub fn draw(&mut self, c: &mut Canvas, f: &mut Fonts, r: Rect, caret: bool) {
        self.layout(f, r.w);
        let (from, to) = self.selection();
        let visible = (r.h / ROW).max(0) as usize;
        for (n, &(a, b)) in self.rows.iter().enumerate().skip(self.top).take(visible) {
            let y = r.y + (n - self.top) as i32 * ROW;
            let line = &self.text[a..b];
            f.text(c, r.x, y, line, DARK);
            let (s, e) = (from.clamp(a, b), to.clamp(a, b));
            if s < e {
                let x = r.x + f.width(&self.text[a..s]);
                c.fill(Rect::new(x, y, f.width(&self.text[s..e]), ROW), HILITE);
                f.text(c, x, y, &self.text[s..e], LIGHT);
            }
            if caret && n == self.row_of(self.cursor) {
                let x = r.x + f.width(&self.text[a..self.cursor.clamp(a, b)]);
                c.fill(Rect::new(x.min(r.x + r.w), y, 1, ROW - 1), DARK);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_at_spaces_and_inside_long_words() {
        let text = "aaa bbb ccc\nddddddddd é";
        let rows: Vec<&str> = wrap(text, 7, |_| 1).iter().map(|r| &text[r.0..r.1]).collect();
        assert_eq!(rows, ["aaa bbb ", "ccc", "ddddddd", "dd é"]);
        assert_eq!(wrap("", 7, |_| 1), [(0, 0)]);
        assert_eq!(wrap("a\n", 7, |_| 1), [(0, 1), (2, 2)]);
    }
}
