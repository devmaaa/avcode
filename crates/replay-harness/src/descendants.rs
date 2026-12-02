//! Controlled descendants used to observe process termination.

use std::env;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

pub(crate) fn lock_file(path: &Path) -> io::Result<File> {
    let file = File::create(path)?;
    file.lock()?;
    Ok(file)
}

pub(crate) fn hold_lock(path: &Path) -> io::Result<u8> {
    let mut lock = lock_file(path)?;
    writeln!(lock, "{}", std::process::id())?;
    writeln!(io::stdout(), "ready")?;
    io::stdout().flush()?;
    loop {
        std::thread::park();
    }
}

pub(crate) fn spawn(path: &Path, ignore_term: bool, detached: bool) -> io::Result<()> {
    let executable = env::current_exe()?;
    let mut command = if ignore_term {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "trap '' TERM; exec \"$@\"", "replay"])
            .arg(executable);
        command
    } else {
        Command::new(executable)
    };
    #[cfg(unix)]
    if detached {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.arg("--replay-descendant").arg(path);
    wait_until_ready(&mut command)
}

fn wait_until_ready(command: &mut Command) -> io::Result<()> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(io::Error::other("missing descendant stdout"));
    };
    let mut ready = String::new();
    let read = BufReader::new(stdout).read_line(&mut ready);
    // Such a descendant can outlive its parent; only the driver stops the group.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    read?;
    if ready.trim() == "ready" {
        Ok(())
    } else {
        Err(io::Error::other("descendant did not become ready"))
    }
}
