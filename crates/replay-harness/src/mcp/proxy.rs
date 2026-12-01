//! A replay can pass an interactive test client's stdin and stdout to its bridge.

use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::ChildStdin;

use super::{Bridge, invalid};

pub(super) fn start(path: &Path, bridge: Bridge) -> io::Result<()> {
    let listener = UnixListener::bind(path)?;
    std::thread::spawn(move || {
        if let Ok((client, _)) = listener.accept() {
            let _ = forward(client, bridge);
        }
    });
    Ok(())
}

fn forward(mut client: UnixStream, mut bridge: Bridge) -> io::Result<()> {
    let input = bridge.input.take().ok_or_else(invalid)?;
    let requests = client.try_clone()?;
    let reader = std::thread::spawn(move || forward_requests(requests, input));
    let forwarded = io::copy(&mut bridge.output, &mut client);
    let _ = client.shutdown(Shutdown::Read);
    let _ = reader.join();
    bridge.close()?;
    client.shutdown(Shutdown::Write)?;
    forwarded.map(|_| ())
}

fn forward_requests(mut client: UnixStream, mut input: ChildStdin) -> io::Result<()> {
    // On Linux, socket-to-pipe io::copy can stall a short request until EOF.
    // Write each read to the bridge while the client is still waiting for its reply.
    let mut buffer = [0; 8192];
    loop {
        match client.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(count) => input.write_all(&buffer[..count])?,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}
