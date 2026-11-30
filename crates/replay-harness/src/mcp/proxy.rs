//! A replay can pass an interactive test client's stdin and stdout to its bridge.

use std::io;
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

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
    let mut input = bridge.input.take().ok_or_else(invalid)?;
    let mut copy = client.try_clone()?;
    let reader = std::thread::spawn(move || io::copy(&mut copy, &mut input));
    let forwarded = io::copy(&mut bridge.output, &mut client);
    let _ = client.shutdown(Shutdown::Read);
    let _ = reader.join();
    bridge.close()?;
    client.shutdown(Shutdown::Write)?;
    forwarded.map(|_| ())
}
