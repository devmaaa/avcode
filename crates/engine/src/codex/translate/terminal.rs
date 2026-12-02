//! Bounded plain-text command output with line replacement and escape filtering.

const TAIL_BYTES: usize = 16 * 1024;

#[derive(Default)]
pub(super) struct Terminal {
    text: String,
    omitted: usize,
    omitted_from_line: usize,
    carriage_return: bool,
    escape: Escape,
}

#[derive(Default)]
enum Escape {
    #[default]
    None,
    Start,
    Csi,
    Osc,
    OscEnd,
}

impl Terminal {
    pub(super) fn push(&mut self, chunk: &str) {
        for char in chunk.chars() {
            self.escape = match self.escape {
                Escape::None => self.normal(char),
                Escape::Start => match char {
                    '[' => Escape::Csi,
                    ']' => Escape::Osc,
                    _ => Escape::None,
                },
                Escape::Csi if ('@'..='~').contains(&char) => Escape::None,
                Escape::Csi => Escape::Csi,
                Escape::Osc if char == '\u{7}' => Escape::None,
                Escape::Osc if char == '\u{1b}' => Escape::OscEnd,
                Escape::Osc => Escape::Osc,
                Escape::OscEnd if char == '\\' => Escape::None,
                Escape::OscEnd => Escape::Osc,
            };
        }
        let start = self.text.len().saturating_sub(TAIL_BYTES);
        let start = self.text.ceil_char_boundary(start);
        if start > 0 {
            self.omitted = self.omitted.saturating_add(start);
            self.omitted_from_line = self.text[..start].rsplit_once('\n').map_or_else(
                || self.omitted_from_line.saturating_add(start),
                |(_, last)| last.len(),
            );
        }
        self.text.drain(..start);
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn omitted_bytes(&self) -> usize {
        self.omitted
    }

    fn normal(&mut self, char: char) -> Escape {
        match char {
            '\u{1b}' => return Escape::Start,
            '\r' => self.carriage_return = true,
            '\n' => {
                self.carriage_return = false;
                self.omitted_from_line = 0;
                self.text.push('\n');
            }
            char if !char.is_control() || char == '\t' => {
                if std::mem::take(&mut self.carriage_return) {
                    let line_start = self.text.rfind('\n').map_or(0, |index| index + 1);
                    self.text.truncate(line_start);
                    if line_start == 0 {
                        self.omitted = self.omitted.saturating_sub(self.omitted_from_line);
                        self.omitted_from_line = 0;
                    }
                }
                self.text.push(char);
            }
            _ => {}
        }
        Escape::None
    }
}
