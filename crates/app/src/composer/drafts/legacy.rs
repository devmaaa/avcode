//! Import the original flat draft file without changing it.

use std::fs;
use std::io::{self, BufRead as _, BufReader, Read as _};
use std::path::Path;

use super::{Drafts, MAX_DRAFT_BYTES};

const VERSION: &str = "avcode drafts 1";
pub(super) const FIRST_MESSAGE: &str = "\0new thread";
const MAX_ROW_BYTES: usize = MAX_DRAFT_BYTES * 2 + 8192;

pub(super) fn read(path: &Path) -> io::Result<Option<Drafts>> {
    let mut reader = BufReader::new(fs::File::open(path)?);
    let mut row = Vec::new();
    (&mut reader)
        .take((VERSION.len() + 3) as u64)
        .read_until(b'\n', &mut row)?;
    let header = row.strip_suffix(b"\n").unwrap_or(&row);
    if header.strip_suffix(b"\r").unwrap_or(header) != VERSION.as_bytes() {
        return Ok(None);
    }
    let mut drafts = Drafts::new();
    loop {
        row.clear();
        if (&mut reader)
            .take(MAX_ROW_BYTES as u64 + 1)
            .read_until(b'\n', &mut row)?
            == 0
        {
            break;
        }
        if row.len() > MAX_ROW_BYTES {
            if !row.ends_with(b"\n") {
                reader.skip_until(b'\n')?;
            }
            continue;
        }
        if let Some((id, draft)) = decode_row(&row) {
            drafts.insert(id, draft.into());
        }
    }
    Ok(Some(drafts))
}

fn decode_row(row: &[u8]) -> Option<(String, String)> {
    let row = std::str::from_utf8(row).ok()?;
    let (id, draft) = row.trim_end_matches(['\r', '\n']).split_once('\t')?;
    if draft.len() > MAX_DRAFT_BYTES * 2 {
        return None;
    }
    Some((decode_hex(id)?, decode_hex(draft)?))
}

fn decode_hex(text: &str) -> Option<String> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let bytes = text
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let high = char::from(pair[0]).to_digit(16)?;
            let low = char::from(pair[1]).to_digit(16)?;
            Some(((high << 4) | low) as u8)
        })
        .collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok()
}
