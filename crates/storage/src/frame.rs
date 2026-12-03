//! Independently readable saved event bodies.

use avcode_events::ThreadEvent;
use rusqlite::{Row, types::ValueRef};
use zstd::bulk::{Compressor, Decompressor};
use zstd::zstd_safe::{find_frame_compressed_size, get_frame_content_size};

const RAW: i64 = 0;
const ZSTANDARD: i64 = 1;
// Pay for the codec and decoded length only when a frame saves space.
const MIN_SAVING: usize = 8;
const MIN_COMPRESS_BYTES: usize = 64;

#[derive(Default)]
pub(crate) struct Encoder {
    compressor: Option<Compressor<'static>>,
    bytes: Vec<u8>,
}

pub(crate) struct Body<'a> {
    pub(crate) data: ValueRef<'a>,
    pub(crate) codec: i64,
    pub(crate) decoded_bytes: Option<i64>,
}

pub(crate) fn parse_event(bytes: &[u8]) -> serde_json::Result<ThreadEvent> {
    // Validate once before deserializing. In particular, long input strings
    // can use serde_json's string-backed reader after validating UTF-8.
    match str::from_utf8(bytes) {
        Ok(json) => serde_json::from_str(json),
        Err(_) => serde_json::from_slice(bytes),
    }
}

impl Encoder {
    pub(crate) fn encode<'a>(&'a mut self, raw: &'a [u8], limit: usize) -> Body<'a> {
        if (MIN_COMPRESS_BYTES..=limit).contains(&raw.len()) && self.compress(raw).is_some() {
            Body {
                data: ValueRef::Blob(&self.bytes),
                codec: ZSTANDARD,
                decoded_bytes: Some(raw.len() as i64),
            }
        } else {
            Body {
                data: ValueRef::Text(raw),
                codec: RAW,
                decoded_bytes: None,
            }
        }
    }

    fn compress(&mut self, raw: &[u8]) -> Option<()> {
        if self.compressor.is_none() {
            let mut compressor = Compressor::new(1).ok()?;
            compressor.include_checksum(true).ok()?;
            self.compressor = Some(compressor);
        }
        let limit = raw.len() - MIN_SAVING;
        self.bytes.clear();
        self.bytes.reserve_exact(limit);
        self.compressor
            .as_mut()?
            .compress_to_buffer(raw, &mut self.bytes)
            .ok()?;
        (self.bytes.len() <= limit).then_some(())
    }
}

#[derive(Default)]
pub(crate) struct Decoder {
    decompressor: Option<Decompressor<'static>>,
    bytes: Vec<u8>,
}

impl Decoder {
    pub(crate) fn read<'a>(
        &'a mut self,
        row: &'a Row<'_>,
        column: usize,
        raw_limit: usize,
        frame_limit: usize,
    ) -> rusqlite::Result<Option<&'a [u8]>> {
        let data = row.get_ref(column)?;
        let codec = row.get_ref(column + 1)?;
        let decoded_bytes = row.get_ref(column + 2)?;
        Ok(match (data, codec, decoded_bytes) {
            (ValueRef::Text(raw), ValueRef::Integer(RAW), ValueRef::Null)
                if raw.len() <= raw_limit =>
            {
                Some(raw)
            }
            // The upgrade streams oversized legacy text into a raw BLOB to
            // avoid materializing it again while making the new SQLite row.
            (ValueRef::Blob(raw), ValueRef::Integer(RAW), ValueRef::Null)
                if raw.len() > crate::tool_payload::REVIEW_BYTES as usize
                    && raw.len() <= raw_limit =>
            {
                Some(raw)
            }
            (ValueRef::Blob(frame), ValueRef::Integer(ZSTANDARD), ValueRef::Integer(bytes)) => {
                usize::try_from(bytes)
                    .ok()
                    .filter(|bytes| *bytes <= frame_limit)
                    .and_then(|bytes| self.decompress(frame, bytes))
            }
            _ => None,
        })
    }

    fn decompress(&mut self, frame: &[u8], bytes: usize) -> Option<&[u8]> {
        if frame.len().checked_add(MIN_SAVING)? > bytes
            || get_frame_content_size(frame).ok()? != Some(bytes as u64)
            || find_frame_compressed_size(frame).ok()? != frame.len()
        {
            return None;
        }
        if self.decompressor.is_none() {
            self.decompressor = Some(Decompressor::new().ok()?);
        }
        let decompressor = self.decompressor.as_mut()?;
        let size = if self.bytes.len() >= bytes {
            decompressor.decompress_to_buffer(frame, &mut self.bytes[..bytes])
        } else {
            if self.bytes.capacity() != bytes {
                self.bytes = Vec::with_capacity(bytes);
            }
            // The codec initializes the new buffer up to its exact capacity.
            decompressor.decompress_to_buffer(frame, &mut self.bytes)
        }
        .ok()?;
        (size == bytes).then(|| &self.bytes[..bytes])
    }
}
