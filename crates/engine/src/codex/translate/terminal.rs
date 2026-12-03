//! Bounded plain-text command output with line replacement and escape filtering.

const TAIL_BYTES: usize = 16 * 1024;

#[derive(Default)]
pub(super) struct Terminal {
    text: String,
    head: String,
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
    pub(super) fn push(&mut self, chunk: &str) -> (usize, String) {
        let retained = self.append(chunk);
        let new = &self.text[retained.saturating_sub(self.omitted)..];
        let delta = new.to_owned();
        if retained < TAIL_BYTES {
            self.head
                .truncate(self.head.floor_char_boundary(retained.min(self.head.len())));
            let length = new.floor_char_boundary(new.len().min(TAIL_BYTES - self.head.len()));
            self.head.push_str(&new[..length]);
        }
        self.trim();
        (retained, delta)
    }

    pub(super) fn complete(chunk: &str) -> String {
        let mut output = Self::default();
        output.append(chunk);
        output.text
    }

    pub(super) fn head(&self) -> &str {
        let length = self
            .head
            .floor_char_boundary(self.head.len().min(self.omitted));
        &self.head[..length]
    }

    fn append(&mut self, chunk: &str) -> usize {
        let mut retained = self.omitted + self.text.len();
        for char in chunk.chars() {
            self.escape = match self.escape {
                Escape::None => self.normal(char, &mut retained),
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
        retained
    }

    fn trim(&mut self) {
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

    fn normal(&mut self, char: char, retained: &mut usize) -> Escape {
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
                    *retained = (*retained).min(self.omitted + line_start);
                }
                self.text.push(char);
            }
            _ => {}
        }
        Escape::None
    }
}
