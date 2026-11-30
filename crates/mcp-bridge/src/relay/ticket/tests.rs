#![allow(clippy::unwrap_used)]

use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;

use super::open;

fn scratch() -> tempfile::TempDir {
    let executable = std::env::current_exe().unwrap().canonicalize().unwrap();
    let build = executable
        .ancestors()
        .find(|path| path.ends_with("deps") || path.ends_with("build"))
        .unwrap();
    let temporary = build.ancestors().nth(2).unwrap().join("tmp");
    fs::create_dir_all(&temporary).unwrap();
    tempfile::Builder::new()
        .prefix("")
        .rand_bytes(3)
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(temporary)
        .unwrap()
}

#[test]
fn the_bridge_refuses_unsafe_registration_paths_without_removing_files() {
    let scratch = scratch();
    let directory = scratch.path().join("d");
    fs::create_dir(&directory).unwrap();
    fs::set_permissions(&directory, Permissions::from_mode(0o700)).unwrap();
    let socket = directory.join("mcp.sock");
    let _listener = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, Permissions::from_mode(0o600)).unwrap();
    let path = directory.join("registration-good");
    fs::write(&path, [7; crate::CAPABILITY_BYTES]).unwrap();
    fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
    let wrong_name = directory.join("unrelated");
    fs::write(&wrong_name, [7; crate::CAPABILITY_BYTES]).unwrap();
    assert!(open(&wrong_name).is_err());
    let link = directory.join("registration-link");
    symlink(&path, &link).unwrap();
    assert!(open(&link).unwrap().read().is_err());
    let alias = scratch.path().join("l");
    symlink(&directory, &alias).unwrap();
    assert!(open(&alias.join("registration-good")).is_err());
    fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
    assert!(open(&path).unwrap().read().is_err());
    fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
    for length in [31, 33] {
        fs::write(&path, vec![7; length]).unwrap();
        assert!(open(&path).unwrap().read().is_err());
        assert_eq!(fs::metadata(&path).unwrap().len(), length as u64);
    }
    fs::set_permissions(&socket, Permissions::from_mode(0o666)).unwrap();
    assert!(open(&path).is_err());
    fs::set_permissions(&socket, Permissions::from_mode(0o600)).unwrap();
    fs::set_permissions(&directory, Permissions::from_mode(0o755)).unwrap();
    assert!(open(&path).is_err());
    assert!(path.exists() && link.exists() && wrong_name.exists());
}

#[tokio::test(start_paused = true)]
async fn a_restarted_bridge_can_wait_for_the_engine_to_replace_its_registration() {
    use std::future::{Future, poll_fn};
    use std::task::Poll;
    use std::time::Duration;

    let scratch = scratch();
    let socket = scratch.path().join("mcp.sock");
    let _listener = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, Permissions::from_mode(0o600)).unwrap();
    let path = scratch.path().join("registration-restart");
    let ticket = open(&path).unwrap();
    let limit = Duration::from_millis(60);
    assert_eq!(
        ticket.read_when_ready(limit).await.unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    let mut reading = std::pin::pin!(ticket.read_when_ready(limit));
    poll_fn(|cx| {
        assert!(reading.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    let capability = [4; crate::CAPABILITY_BYTES];
    fs::write(&path, capability).unwrap();
    fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
    tokio::time::advance(Duration::from_millis(20)).await;
    assert_eq!(reading.await.unwrap(), capability);
    assert!(path.exists());
}
