//! Unsent prompts stored separately from preferences and the thread log.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead as _, BufReader, Read as _, Write};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use avcode_events::ThreadId;
use gpui_kit::{App, AppContext as _, SharedString, Task};

mod writer;
use writer::Writer;

const VERSION: &str = "avcode drafts 1";
pub(crate) const MAX_DRAFT_BYTES: usize = 1024 * 1024;
/// What the person is told when an edit would take a draft past the limit.
pub(crate) const LIMIT_NOTICE: &str = "Drafts can contain up to 1 MiB. This edit was skipped.";
const MAX_ROW_BYTES: usize = MAX_DRAFT_BYTES * 2 + 8192;
/// The row of the unsent first message on the New Thread screen. Thread ids
/// come from the engine and never contain a NUL, so this key cannot collide.
const NEW_THREAD: &str = "\0new thread";

type Drafts = BTreeMap<String, SharedString>;

#[derive(Default)]
pub(crate) struct DraftFile {
    writer: Option<Writer>,
    drafts: Drafts,
    revision: u64,
}

impl DraftFile {
    pub(crate) fn open(path: PathBuf) -> Self {
        match read(&path) {
            Ok(Some(drafts)) => Self {
                writer: Writer::start(path),
                drafts,
                revision: 0,
            },
            Ok(None) => {
                log::warn!("Unrecognized composer drafts file");
                Self::default()
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self {
                writer: Writer::start(path),
                ..Self::default()
            },
            Err(error) => {
                log::warn!(
                    "Could not read the composer drafts file: {:?}",
                    error.kind()
                );
                Self::default()
            }
        }
    }

    pub(crate) fn get(&self, thread: &ThreadId) -> &str {
        self.read(&thread.0)
    }

    pub(crate) fn set(&mut self, thread: &ThreadId, draft: impl Into<SharedString>) {
        self.write(&thread.0, draft.into());
    }

    /// The first message typed on the New Thread screen and not yet started.
    pub(crate) fn new_thread(&self) -> &str {
        self.read(NEW_THREAD)
    }

    pub(crate) fn set_new_thread(&mut self, draft: impl Into<SharedString>) {
        self.write(NEW_THREAD, draft.into());
    }

    fn read(&self, key: &str) -> &str {
        self.drafts.get(key).map_or("", |draft| draft.as_ref())
    }

    fn write(&mut self, key: &str, draft: SharedString) {
        if draft.len() > MAX_DRAFT_BYTES || self.read(key) == draft.as_ref() {
            return;
        }
        if draft.is_empty() {
            self.drafts.remove(key);
        } else {
            self.drafts.insert(key.to_owned(), draft);
        }
        if let Some(writer) = &self.writer {
            self.revision += 1;
            writer.save(self.drafts.clone());
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn flush_in_background(&self, cx: &App) -> Option<Task<()>> {
        let writer = self.writer.clone()?;
        Some(cx.background_spawn(async move { writer.flush() }))
    }

    pub(crate) fn flush_on_quit(&self, cx: &App) {
        if let Some(writer) = self.writer.clone() {
            cx.on_app_quit(move |cx| {
                let writer = writer.clone();
                cx.background_spawn(async move { writer.flush() })
            })
            .detach();
        }
    }

    #[cfg(test)]
    fn flush(&self) {
        if let Some(writer) = &self.writer {
            writer.flush();
        }
    }
}

fn read(path: &Path) -> io::Result<Option<Drafts>> {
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

pub(crate) fn accepts_edit(bytes: usize, replaced: usize, inserted: usize) -> bool {
    bytes.saturating_sub(replaced).saturating_add(inserted) <= MAX_DRAFT_BYTES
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

fn write(path: &Path, drafts: &BTreeMap<String, SharedString>) -> io::Result<()> {
    let staging = path.with_extension(format!("tmp-{}", std::process::id()));
    (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staging)?;
        let result = (|| {
            let mut writer = io::BufWriter::new(&mut file);
            writeln!(writer, "{VERSION}")?;
            for (id, draft) in drafts {
                write_hex(&mut writer, id)?;
                writer.write_all(b"\t")?;
                write_hex(&mut writer, draft)?;
                writer.write_all(b"\n")?;
            }
            writer.flush()
        })();
        let result = result
            .and_then(|()| file.sync_all())
            .and_then(|()| fs::rename(&staging, path));
        if result.is_err() {
            let _ = fs::remove_file(&staging);
        }
        result
    })()
}

fn write_hex(writer: &mut impl Write, text: &str) -> io::Result<()> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut buffer = [0; 8192];
    for chunk in text.as_bytes().chunks(buffer.len() / 2) {
        let encoded = &mut buffer[..chunk.len() * 2];
        for (pair, &byte) in encoded.as_chunks_mut::<2>().0.iter_mut().zip(chunk) {
            pair[0] = HEX[usize::from(byte >> 4)];
            pair[1] = HEX[usize::from(byte & 15)];
        }
        writer.write_all(encoded)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_limit_counts_replaced_and_inserted_utf8_bytes() {
        for (current, removed, added, accepted) in [
            (0, 0, MAX_DRAFT_BYTES, true),
            (0, 0, MAX_DRAFT_BYTES + 1, false),
            (MAX_DRAFT_BYTES, 0, "🙂".len(), false),
            (MAX_DRAFT_BYTES, 4, "🙂".len(), true),
            (MAX_DRAFT_BYTES, 4, 5, false),
            (MAX_DRAFT_BYTES, 2, 0, true),
        ] {
            assert_eq!(accepts_edit(current, removed, added), accepted);
        }
    }

    #[test]
    fn a_damaged_or_oversized_row_does_not_hide_later_drafts() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("drafts");
        let mut disk = fs::File::create(&path)?;
        writeln!(disk, "{VERSION}")?;
        disk.write_all(b"61\t6f6e65\n62\t\xff\n63\t")?;
        disk.write_all(&vec![b'0'; MAX_ROW_BYTES + 1])?;
        disk.write_all(b"\n64\t74776f\n")?;
        let mut file = DraftFile::open(path.clone());
        for (id, draft) in [("a", "one"), ("b", ""), ("c", ""), ("d", "two")] {
            assert_eq!(file.get(&ThreadId::new(id)), draft);
        }
        file.set(&ThreadId::new("a"), "updated");
        file.flush();
        assert_eq!(DraftFile::open(path).get(&ThreadId::new("a")), "updated");
        Ok(())
    }

    #[test]
    fn the_new_thread_draft_survives_reopening_apart_from_thread_drafts() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("drafts");
        let thread = ThreadId::new("new thread");
        let mut file = DraftFile::open(path.clone());
        file.set_new_thread("First message\nfor a thread that does not exist yet");
        file.set(&thread, "A thread's own draft");
        file.flush();
        let mut file = DraftFile::open(path.clone());
        assert_eq!(
            file.new_thread(),
            "First message\nfor a thread that does not exist yet"
        );
        assert_eq!(file.get(&thread), "A thread's own draft");
        file.set_new_thread("");
        file.flush();
        let file = DraftFile::open(path);
        assert_eq!(file.new_thread(), "");
        assert_eq!(file.get(&thread), "A thread's own draft");
        Ok(())
    }

    #[test]
    fn drafts_survive_reopening_and_malformed_rows() -> io::Result<()> {
        let path =
            std::env::temp_dir().join(format!("avcode-composer-drafts-{}", std::process::id()));
        let id = ThreadId::new("a thread");
        let other = ThreadId::new("another thread");
        let mut file = DraftFile::open(path.clone());
        file.set(&id, "Loose text\nwith\tUnicode 💬");
        file.set(&other, "Second draft");
        file.flush();
        fs::OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(b"malformed\n31\tZ3\n")?;
        let mut file = DraftFile::open(path.clone());
        assert_eq!(file.get(&id), "Loose text\nwith\tUnicode 💬");
        assert_eq!(file.get(&other), "Second draft");
        assert_eq!(file.get(&ThreadId::new("1")), "");
        file.set(&id, "");
        file.flush();
        assert_eq!(DraftFile::open(path.clone()).get(&id), "");
        fs::write(&path, "avcode drafts 2\n")?;
        let mut file = DraftFile::open(path.clone());
        file.set(&id, "new");
        file.flush();
        assert_eq!(fs::read_to_string(&path)?, "avcode drafts 2\n");
        fs::remove_file(path)
    }
}
