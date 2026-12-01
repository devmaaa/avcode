//! Extract the final visible text of terminal output.

use std::iter::Peekable;
use std::str::Chars;

pub(crate) fn visible(output: &str) -> String {
    let mut text = String::new();
    let mut row = Line::default();
    let mut characters = output.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\r' => row.cursor = 0,
            '\n' => {
                text.extend(row.cells.drain(..));
                text.push('\n');
                row.cursor = 0;
            }
            '\x08' => row.cursor = row.cursor.saturating_sub(1),
            '\t' => {
                for _ in row.cursor % 8..8 {
                    row.write(' ');
                }
            }
            '\x1b' => escape(&mut characters, &mut row),
            '\u{009b}' => csi(&mut characters, &mut row),
            '\u{0090}' | '\u{0098}' | '\u{009d}' | '\u{009e}' | '\u{009f}' => {
                control_string(&mut characters);
            }
            c if !c.is_control() => row.write(c),
            _ => {}
        }
    }
    text.extend(row.cells);
    text
}

#[derive(Default)]
struct Line {
    cells: Vec<char>,
    cursor: usize,
}

impl Line {
    fn write(&mut self, character: char) {
        if let Some(cell) = self.cells.get_mut(self.cursor) {
            *cell = character;
        } else {
            self.cells.resize(self.cursor, ' ');
            self.cells.push(character);
        }
        self.cursor += 1;
    }

    fn erase(&mut self, parameter: u8) {
        match parameter {
            0 => self.cells.truncate(self.cursor),
            1 => {
                let end = self.cells.len().min(self.cursor.saturating_add(1));
                self.cells[..end].fill(' ');
            }
            2 => self.cells.clear(),
            _ => {}
        }
    }
}

fn escape(characters: &mut Peekable<Chars<'_>>, row: &mut Line) {
    match characters.peek() {
        Some('[') => {
            characters.next();
            csi(characters, row);
        }
        Some(']' | 'P' | 'X' | '^' | '_') => {
            characters.next();
            control_string(characters);
        }
        Some(' '..='~') => {
            while matches!(characters.peek(), Some(' '..='/')) {
                characters.next();
            }
            if matches!(characters.peek(), Some('0'..='~')) {
                characters.next();
            }
        }
        _ => {}
    }
}

fn csi(characters: &mut Peekable<Chars<'_>>, row: &mut Line) {
    let mut parameter = 0u8;
    let mut simple = true;
    while let Some(&character) = characters.peek() {
        match character {
            '0'..='9' => {
                parameter = parameter
                    .saturating_mul(10)
                    .saturating_add(character as u8 - b'0');
            }
            ' '..='?' => simple = false,
            '@'..='~' => {
                characters.next();
                if character == 'K' && simple {
                    row.erase(parameter);
                }
                return;
            }
            _ => return,
        }
        characters.next();
    }
}

fn control_string(characters: &mut Peekable<Chars<'_>>) {
    while let Some(character) = characters.next() {
        match character {
            '\x07' | '\u{009c}' => return,
            '\x1b' if characters.peek() == Some(&'\\') => {
                characters.next();
                return;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_commands_and_long_control_strings_are_removed_from_copy() {
        let telemetry = "x".repeat(10_000);
        let output = format!("\x1b[32m<b>&\x1b[0m\x1b]0;{telemetry}\x07 done");
        assert_eq!(visible(&output), "<b>& done");
        assert_eq!(visible("\x1bPpayload\x1b\\text"), "text");
    }

    #[test]
    fn progress_rewrites_only_the_cells_the_terminal_overwrites() {
        assert_eq!(
            visible("starting\r\n10%\r70%\rDonee\x08!\x1b[K\r\nnext\titem"),
            "starting\nDone!\nnext    item"
        );
        assert_eq!(visible("long progress\rOK"), "OKng progress");
        assert_eq!(visible("long progress\rOK\x1b[K"), "OK");
    }
}
