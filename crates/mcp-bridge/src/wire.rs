//! Bounded newline framing and the wire messages used by the offline relay.

use serde_json::{Map, Value, json};
use std::io;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

pub const MAX_FRAME: usize = 128 * 1024;
pub const HANDSHAKE_READY: u8 = 0;
pub const HANDSHAKE_OK: u8 = 1;
pub const HANDSHAKE_FULL: u8 = 2;
const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

#[derive(Debug)]
pub enum Frame {
    Line(Vec<u8>),
    Oversized,
}

#[derive(Debug, Default)]
pub struct Reader {
    line: Vec<u8>,
    oversized: bool,
}

impl Reader {
    /// The partial frame lives here so a select loop can resume the read.
    pub async fn read(
        &mut self,
        reader: &mut (impl AsyncBufRead + Unpin),
    ) -> io::Result<Option<Frame>> {
        loop {
            let chunk = reader.fill_buf().await?;
            if chunk.is_empty() {
                return Ok((self.oversized || !self.line.is_empty()).then(|| self.complete()));
            }
            let end = chunk.iter().position(|&byte| byte == b'\n');
            let size = end.unwrap_or(chunk.len());
            self.oversized |= self.line.len() + size > MAX_FRAME;
            if !self.oversized {
                self.line.extend_from_slice(&chunk[..size]);
            }
            reader.consume(size + usize::from(end.is_some()));
            if end.is_some() {
                return Ok(Some(self.complete()));
            }
        }
    }

    fn complete(&mut self) -> Frame {
        if std::mem::take(&mut self.oversized) {
            self.line.clear();
            Frame::Oversized
        } else {
            Frame::Line(std::mem::take(&mut self.line))
        }
    }
}

impl Frame {
    pub fn parse(&self) -> Result<Value, Value> {
        match self {
            Self::Line(line) => {
                serde_json::from_slice(line).map_err(|_| error(Value::Null, -32700, "Parse error"))
            }
            Self::Oversized => Err(error(
                Value::Null,
                -32700,
                "MCP frame exceeds the size limit",
            )),
        }
    }
}

pub async fn write(writer: &mut (impl AsyncWrite + Unpin), value: &Value) -> io::Result<()> {
    let mut line = serde_json::to_vec(value).map_err(io::Error::other)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await
}

pub fn response(id: Value, result: Value) -> Value {
    Value::Object(Map::from_iter([
        ("jsonrpc".into(), "2.0".into()),
        ("id".into(), id),
        ("result".into(), result),
    ]))
}

pub fn error(id: Value, code: i64, message: &str) -> Value {
    Value::Object(Map::from_iter([
        ("jsonrpc".into(), "2.0".into()),
        ("id".into(), id),
        ("error".into(), json!({"code":code,"message":message})),
    ]))
}

pub fn initialize(requested: &str) -> Value {
    let version = VERSIONS
        .iter()
        .find(|&&version| version == requested)
        .unwrap_or(&VERSIONS[0]);
    json!({"protocolVersion":version,"capabilities":{"tools":{}},
        "serverInfo":{"name":"avcode","version":env!("CARGO_PKG_VERSION")}})
}

pub fn engine_unavailable(cancel: bool) -> Value {
    let message = if cancel {
        "Tell the person the stop is unconfirmed because avcode is unavailable."
    } else {
        "Continue without delegation because avcode is unavailable."
    };
    tool_result(
        &json!({"code":"engine_unavailable","message":message}),
        true,
    )
}

pub fn tool_result(payload: &Value, failed: bool) -> Value {
    json!({"isError":failed,"content":[{"type":"text","text":payload.to_string()}]})
}
