//! The app's stdio relay role and the framing shared with the engine.

#[cfg(unix)]
#[doc(hidden)]
pub mod unix_path;
pub mod wire;

#[cfg(unix)]
mod relay;

pub const COMMAND: &str = "mcp-bridge";
pub const REGISTRATION_ENV: &str = "AVCODE_MCP_REGISTRATION";
pub const CAPABILITY_BYTES: usize = 32;

pub fn run() {
    #[cfg(unix)]
    relay::run();
}
