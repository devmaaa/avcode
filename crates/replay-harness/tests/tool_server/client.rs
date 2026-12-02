//! MCP plans for the replay harness and a direct stdio client for endpoint loss.

use serde_json::{Map, Value, json};

pub(super) fn request(id: u64, method: &str, params: Value) -> Value {
    let mut request = json!({"jsonrpc":"2.0","id":id,"method":method});
    request["params"] = params;
    request
}

pub(super) fn send(value: Value) -> Value {
    Value::Object(Map::from_iter([("mcp_send".into(), value)]))
}

pub(super) fn receive(value: Value) -> Value {
    Value::Object(Map::from_iter([("mcp_receive".into(), value)]))
}

pub(super) fn tool(id: u64, operation: &str, args: Value, progress: bool) -> Value {
    let mut params = json!({"name":format!("avcode_{operation}")});
    params["arguments"] = args;
    if progress {
        params["_meta"] = json!({"progressToken":format!("approval-{id}")});
    }
    request(id, "tools/call", params)
}

pub(super) fn handshake() -> Vec<Value> {
    let tools: Vec<_> = [
        "avcode_capabilities",
        "avcode_delegate",
        "avcode_status",
        "avcode_cancel",
    ]
    .into_iter()
    .map(|name| json!({"name":name}))
    .collect();
    vec![
        send(initialize()),
        receive(
            json!({"id":1,"result":{"protocolVersion":"2025-11-25","serverInfo":{"name":"avcode"}}}),
        ),
        send(initialized()),
        send(request(2, "tools/list", json!({}))),
        receive(json!({"id":2,"result":{"tools":tools}})),
    ]
}

pub(super) fn initialize() -> Value {
    request(
        1,
        "initialize",
        json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"replay","version":"1"}}),
    )
}

pub(super) fn initialized() -> Value {
    json!({"jsonrpc":"2.0","method":"notifications/initialized"})
}

pub(super) fn launch(id: u64, title: &str, progress: bool) -> Value {
    tool(
        id,
        "delegate",
        json!({"title":title,"assignment":"Review the change.","harness":"codex","model":"review"}),
        progress,
    )
}

pub(super) fn progress(id: u64) -> Value {
    receive(
        json!({"method":"notifications/progress","params":{"progressToken":format!("approval-{id}"),"progress":1}}),
    )
}

pub(super) fn success(id: u64, payload: &Value) -> Value {
    receive(json!({"id":id,"result":{"isError":false,
        "content":[{"type":"text","text":payload}]
    }}))
}

pub(super) fn payload(result: &Value) -> Value {
    assert!(result.get("structuredContent").is_none(), "{result}");
    let parts = result["content"].as_array().unwrap();
    assert_eq!(parts.len(), 1, "{result}");
    assert_eq!(parts[0]["type"], "text", "{result}");
    let text = parts[0]["text"].as_str().unwrap();
    let payload: Value = serde_json::from_str(text).unwrap();
    assert_eq!(payload.to_string(), text);
    payload
}

pub(super) fn launched(id: u64, capture: &str) -> Value {
    success(id, &json!({"delegation_id":format!("{{{{{capture}}}}}")}))
}

use std::path::Path;
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines};
use tokio::net::UnixStream;
use tokio::process::{Child, Command};

use super::{PATIENCE, REPLAY};

pub(super) struct Direct {
    child: Option<Child>,
    input: Box<dyn AsyncWrite + Unpin>,
    output: Lines<BufReader<Box<dyn AsyncRead + Unpin>>>,
}

impl Direct {
    pub(super) async fn open(ticket: Option<&Path>) -> Self {
        let mut client = Self::spawn(ticket);
        client.negotiate().await;
        client
    }

    pub(super) fn spawn(ticket: Option<&Path>) -> Self {
        let mut command = Command::new(REPLAY);
        command
            .arg(avcode_mcp_bridge::COMMAND)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(ticket) = ticket {
            command.env(avcode_mcp_bridge::REGISTRATION_ENV, ticket);
        }
        let mut child = command.spawn().unwrap();
        let input = child.stdin.take().unwrap();
        let output =
            BufReader::new(Box::new(child.stdout.take().unwrap()) as Box<dyn AsyncRead + Unpin>)
                .lines();
        Self {
            child: Some(child),
            input: Box::new(input),
            output,
        }
    }

    pub(super) async fn connect(path: &Path) -> Self {
        let (input, output) = UnixStream::connect(path).await.unwrap().into_split();
        let mut client = Self {
            child: None,
            input: Box::new(output),
            output: BufReader::new(Box::new(input) as Box<dyn AsyncRead + Unpin>).lines(),
        };
        client.negotiate().await;
        client
    }

    async fn negotiate(&mut self) {
        self.send(initialize()).await;
        assert_eq!(self.result(1).await["serverInfo"]["name"], "avcode");
        self.send(initialized()).await;
    }

    pub(super) async fn send(&mut self, value: Value) {
        let line = format!("{value}\n");
        self.input.write_all(line.as_bytes()).await.unwrap();
        self.input.flush().await.unwrap();
    }

    pub(super) async fn recv(&mut self) -> Value {
        let line = tokio::time::timeout(PATIENCE, self.output.next_line())
            .await
            .expect("MCP response in time")
            .unwrap()
            .expect("MCP response");
        serde_json::from_str(&line).unwrap()
    }

    pub(super) async fn expect_eof(&mut self) {
        assert!(
            tokio::time::timeout(PATIENCE, self.output.next_line())
                .await
                .unwrap()
                .unwrap()
                .is_none()
        );
    }

    pub(super) async fn result(&mut self, id: u64) -> Value {
        let response = self.recv().await;
        assert_eq!(response["id"], id, "{response}");
        assert!(response.get("error").is_none(), "{response}");
        response["result"].clone()
    }

    pub(super) async fn call(&mut self, id: u64, operation: &str, args: Value) -> Value {
        self.send(tool(id, operation, args, false)).await;
        self.result(id).await
    }

    pub(super) async fn close(self) {
        let Self {
            child,
            input,
            mut output,
        } = self;
        drop(input);
        if let Some(child) = child {
            let output = tokio::time::timeout(PATIENCE, child.wait_with_output())
                .await
                .unwrap()
                .unwrap();
            assert!(output.status.success());
            assert!(output.stderr.is_empty());
        } else {
            while tokio::time::timeout(PATIENCE, output.next_line())
                .await
                .unwrap()
                .unwrap()
                .is_some()
            {}
        }
    }
}
