//! The engine's MCP endpoint and the per-session registration handed to drivers.

mod registration;
pub(crate) use registration::{Registration, is_tool, own_tool, reports_unsupported};
pub(crate) type ServerSlot = Option<Server>;

#[cfg(unix)]
mod accept;
#[cfg(unix)]
mod connection;
#[cfg(unix)]
mod endpoint;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod model_result;
#[cfg(unix)]
pub(crate) mod process;
#[cfg(unix)]
mod protocol;
#[cfg(unix)]
mod server;
#[cfg(unix)]
mod session;
#[cfg(unix)]
mod tools;

#[cfg(unix)]
pub(crate) use endpoint::SocketPath;
#[cfg(unix)]
pub(crate) use server::{Message, Server, request_id};

#[cfg(not(unix))]
pub(crate) struct Server;
#[cfg(not(unix))]
pub(crate) enum Message {}
#[cfg(not(unix))]
#[derive(Debug)]
pub(crate) struct SocketPath;

#[cfg(not(unix))]
impl Server {
    pub(crate) async fn next(_server: &mut Option<Self>) -> Message {
        std::future::pending().await
    }
}

#[cfg(unix)]
pub(crate) struct Call {
    pub thread: avcode_events::ThreadId,
    pub turn: avcode_events::TurnId,
    pub session: tokio::sync::watch::Receiver<process::Harness>,
    pub progress: Option<tokio::sync::oneshot::Sender<()>>,
    pub call: avcode_events::DelegationCall,
    pub reply: tokio::sync::oneshot::Sender<Reply>,
}

/// The live ledger's delivery state accompanies a tool reply only over MCP.
#[cfg(unix)]
#[derive(Debug)]
pub(crate) struct Reply {
    pub answer: avcode_events::DelegationReply,
    pub delivery: Option<crate::delegation::policy::ResultDelivery>,
}

#[cfg(not(unix))]
pub(crate) fn start(
    _runtime: &tokio::runtime::Runtime,
    _database: Option<&std::path::Path>,
    _executable: std::path::PathBuf,
    _base: Option<&std::path::Path>,
) -> std::io::Result<(Server, SocketPath)> {
    Err(std::io::ErrorKind::Unsupported.into())
}

#[cfg(unix)]
pub(crate) fn start(
    runtime: &tokio::runtime::Runtime,
    database: Option<&std::path::Path>,
    executable: std::path::PathBuf,
    base: Option<&std::path::Path>,
) -> std::io::Result<(Server, SocketPath)> {
    let (listener, path) = endpoint::bind(database, base)?;
    let _guard = runtime.enter();
    let listener = tokio::net::UnixListener::from_std(listener)?;
    Ok((Server::new(listener, path.directory(), executable), path))
}

#[cfg(all(test, unix))]
mod tests;
