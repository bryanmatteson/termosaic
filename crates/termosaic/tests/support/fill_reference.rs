//! Slow, direct scan of the ASCII compatibility generator. Check the same
//! input against both versions without changing the frozen 0.1 interpreter.

use super::CompatibilityDoc::{self as Doc, *};

#[derive(Clone, Copy)]
pub enum FillRule {
    NextChild,
    IncludeSuffix,
}

// Count the first line, stopping at the next available break. A mandatory
// break rejects a flat candidate but ends the lookahead in its suffix.
fn columns(doc: &Doc, flat: bool, tail: usize, hard: usize) -> usize {
    match doc {
        Text(s) => {
            assert!(s.is_ascii());
            s.len() + tail
        }
        Line if flat => 1 + tail,
        SoftLine if flat => tail,
        Line | SoftLine => 0,
        HardLine => hard,
        Concat(items) => items
            .iter()
            .rfold(tail, |rest, d| columns(d, flat, rest, hard)),
        Group(d) => columns(d, true, tail, hard),
        Fill(items) => match items.as_slice() {
            [] => tail,
            [only] => columns(only, flat, tail, hard),
            [first, ..] => columns(first, flat, 0, hard),
        },
        Nest(_, d) | Token(_, d) => columns(d, flat, tail, hard),
    }
}

struct Page {
    bytes: Vec<u8>,
    width: usize,
    col: usize,
    rule: FillRule,
}

impl Page {
    fn text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.bytes.last() == Some(&b'\n') {
            self.bytes.extend(std::iter::repeat_n(b' ', self.col));
        }
        self.bytes.extend_from_slice(text.as_bytes());
        self.col += text.len();
    }

    fn newline(&mut self, indent: usize) {
        self.bytes.push(b'\n');
        self.col = indent;
    }

    fn draw(&mut self, doc: &Doc, flat: bool, indent: usize, suffix: usize) {
        match doc {
            Text(s) => self.text(s),
            Line if flat => self.text(" "),
            SoftLine if flat => (),
            Line | SoftLine | HardLine => self.newline(indent),
            Concat(items) => {
                for (i, item) in items.iter().enumerate() {
                    let tail = items[i + 1..]
                        .iter()
                        .rfold(suffix, |rest, d| columns(d, flat, rest, 0));
                    self.draw(item, flat, indent, tail);
                }
            }
            Group(d) => {
                let fits = self.col + columns(d, true, suffix, self.width + 1) <= self.width;
                self.draw(d, fits, indent, suffix);
            }
            Fill(items) => {
                for (i, item) in items.iter().enumerate() {
                    let tail = if i + 1 == items.len() { suffix } else { 0 };
                    if i > 0 {
                        let reserve = match self.rule {
                            FillRule::NextChild => 0,
                            FillRule::IncludeSuffix => tail,
                        };
                        if self.col + 1 + columns(item, true, reserve, self.width + 1) <= self.width
                        {
                            self.text(" ");
                        } else {
                            self.newline(indent);
                        }
                    }
                    self.draw(item, flat, indent, tail);
                }
            }
            Nest(n, d) => self.draw(
                d,
                flat,
                (indent + usize::from(*n)).min(self.width - 1),
                suffix,
            ),
            Token(_, d) => self.draw(d, flat, indent, suffix),
        }
    }
}

pub fn render(doc: &Doc, width: u16, rule: FillRule) -> Vec<u8> {
    let mut page = Page {
        bytes: Vec::new(),
        width: usize::from(width),
        col: 0,
        rule,
    };
    page.draw(doc, false, 0, 0);
    if !page.bytes.ends_with(b"\n") {
        page.bytes.push(b'\n');
    }
    page.bytes
}
