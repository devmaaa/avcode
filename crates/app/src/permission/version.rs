//! A version identifies the source that the permission review displayed.

use sha2::{Digest, Sha256};
use std::io::{self, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Version([u8; 32]);

/// The version and the material currently present in the review.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SourceVersion {
    pub(crate) request: Version,
    pub(crate) read_back: bool,
}

impl Version {
    pub(super) fn of(source: &impl serde::Serialize) -> Option<Self> {
        let mut digest = DigestWriter(Sha256::new());
        serde_json::to_writer(&mut digest, source).ok()?;
        Some(Self(digest.0.finalize().into()))
    }
}

struct DigestWriter(Sha256);

impl Write for DigestWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
