use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::Path;

use avcode_mcp_bridge::CAPABILITY_BYTES;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

use crate::{DatabaseOpenError, DatabaseOpenFailure, EngineConfig, start};

use super::super::endpoint;
use super::scratch;

#[tokio::test]
async fn permissions_owner_lock_and_stale_socket_replacement() {
    let directory = scratch();
    let long = directory.path().join("long".repeat(50));
    fs::create_dir(&long).unwrap();
    let database = long.join("threads.sqlite");
    let config = || {
        EngineConfig::default()
            .database_path(&database)
            .mcp_bridge(std::env::current_exe().unwrap())
            .tool_server_base(directory.path())
    };
    let (mut engine, _) = start(config()).unwrap();
    let private = endpoint::directory(Some(&database), directory.path()).unwrap();
    let socket = private.join("mcp.sock");
    assert!(database.as_os_str().len() > 103);
    assert!(socket.as_os_str().len() <= 103);
    assert_mode(&private, 0o700);
    assert_mode(&socket, 0o600);
    let original = fs::metadata(&socket).unwrap().ino();
    let error = start(config()).unwrap_err();
    assert_eq!(
        error
            .get_ref()
            .unwrap()
            .downcast_ref::<DatabaseOpenError>()
            .unwrap()
            .kind,
        DatabaseOpenFailure::AlreadyRunning
    );
    assert_eq!(fs::metadata(&socket).unwrap().ino(), original);
    assert_rejected(&socket, &[0; CAPABILITY_BYTES]).await;
    engine.shutdown();
    assert!(!socket.exists());

    fs::DirBuilder::new()
        .recursive(true)
        .create(&private)
        .unwrap();
    fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
    let stale = UnixListener::bind(&socket).unwrap();
    let stale_inode = fs::metadata(&socket).unwrap().ino();
    fs::write(private.join("registration-stale"), [0; CAPABILITY_BYTES]).unwrap();
    let (mut reopened, _) = start(config()).unwrap();
    assert_ne!(fs::metadata(&socket).unwrap().ino(), stale_inode);
    assert!(!private.join("registration-stale").exists());
    assert_rejected(&socket, &[0; CAPABILITY_BYTES]).await;
    reopened.shutdown();
    drop(stale);
}

#[test]
fn directory_validation_refuses_links_wrong_mode_and_foreign_owner() {
    let scratch = scratch();
    let base = scratch.path().join("b");
    fs::DirBuilder::new().create(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(endpoint::bind(None, Some(&base)).is_err());
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let info = fs::metadata(&base).unwrap();
    assert!(!endpoint::private_owner(&info, info.uid().wrapping_add(1)));
    let link = scratch.path().join("l");
    std::os::unix::fs::symlink(&base, &link).unwrap();
    assert!(endpoint::bind(None, Some(&link)).is_err());
    let nested = base.join("b");
    fs::create_dir(&nested).unwrap();
    fs::set_permissions(&nested, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(endpoint::bind(None, Some(&link.join("b"))).is_err());
    assert!(fs::read_dir(&nested).unwrap().next().is_none());
}

#[test]
fn a_writable_parent_disables_the_socket_base() {
    let scratch = scratch();
    let parent = scratch.path().join("p");
    let base = parent.join("b");
    fs::create_dir_all(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    for mode in [0o720, 0o702, 0o777, 0o1777] {
        fs::set_permissions(&parent, fs::Permissions::from_mode(mode)).unwrap();
        assert!(matches!(
            endpoint::bind(None, Some(&base)),
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied
        ));
        assert!(fs::read_dir(&base).unwrap().next().is_none());
    }
}

#[test]
fn the_socket_base_parent_must_belong_to_the_effective_user_or_root() {
    let uid = 1000;
    for (owner, mode, trusted) in [
        (uid, 0o700, true),
        (0, 0o755, true),
        (uid + 1, 0o700, false),
        (uid, 0o720, false),
        (0, 0o702, false),
        (0, 0o1777, false),
    ] {
        assert_eq!(endpoint::trusted_parent(owner, mode, uid), trusted);
    }
}

#[test]
fn stale_cleanup_never_follows_a_leaf_link_or_removes_a_regular_socket_path() {
    let scratch = scratch();
    let database = scratch.path().join("db");
    fs::write(&database, "").unwrap();
    let leaf = endpoint::directory(Some(&database), scratch.path()).unwrap();
    let sentinel = scratch.path().join("registration-sentinel");
    fs::write(&sentinel, "keep").unwrap();
    std::os::unix::fs::symlink(scratch.path(), &leaf).unwrap();
    assert!(endpoint::bind(Some(&database), Some(scratch.path())).is_err());
    assert_eq!(fs::read_to_string(&sentinel).unwrap(), "keep");
    fs::remove_file(&leaf).unwrap();
    fs::create_dir(&leaf).unwrap();
    fs::set_permissions(&leaf, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(leaf.join("mcp.sock"), "keep this too").unwrap();
    assert!(endpoint::bind(Some(&database), Some(scratch.path())).is_err());
    assert_eq!(
        fs::read_to_string(leaf.join("mcp.sock")).unwrap(),
        "keep this too"
    );
}

#[test]
#[allow(clippy::print_stderr)]
fn the_maximum_supported_runtime_base_fits_in_a_unix_address() {
    let scratch = scratch();
    let depth = super::LONGEST_BASE.saturating_sub(scratch.path().as_os_str().len() + 1);
    if depth == 0 {
        eprintln!(
            "skipping socket length test: the build's scratch path leaves no room for the test directory"
        );
        return;
    }
    let base = scratch.path().join("b".repeat(depth));
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (_listener, owned) = endpoint::bind(None, Some(&base)).unwrap();
    assert_eq!(owned.directory().join("mcp.sock").as_os_str().len(), 103);
}

#[test]
fn engines_sweep_abandoned_in_memory_registrations_but_keep_live_ones() {
    let scratch = scratch();
    let (_live_listener, live) = endpoint::bind(None, Some(scratch.path())).unwrap();
    fs::write(live.directory().join("registration-live"), "keep").unwrap();
    let stale = scratch.path().join("am-0123456789abcdef01234567");
    fs::create_dir(&stale).unwrap();
    fs::set_permissions(&stale, fs::Permissions::from_mode(0o700)).unwrap();
    let owner = stale.join("owner.lock");
    fs::write(&owner, "").unwrap();
    fs::set_permissions(&owner, fs::Permissions::from_mode(0o600)).unwrap();
    let listener = UnixListener::bind(stale.join("mcp.sock")).unwrap();
    drop(listener);
    fs::write(stale.join("registration-stale"), [0; CAPABILITY_BYTES]).unwrap();
    let (_next_listener, _next) = endpoint::bind(None, Some(scratch.path())).unwrap();
    assert!(!stale.exists());
    assert_eq!(
        fs::read_to_string(live.directory().join("registration-live")).unwrap(),
        "keep"
    );
}

fn assert_mode(path: &Path, mode: u32) {
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        mode
    );
}

async fn assert_rejected(path: &Path, capability: &[u8; CAPABILITY_BYTES]) {
    let mut stream = UnixStream::connect(path).await.unwrap();
    assert_eq!(
        stream.read_u8().await.unwrap(),
        avcode_mcp_bridge::wire::HANDSHAKE_READY
    );
    stream.write_all(capability).await.unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).await.unwrap();
    assert!(bytes.is_empty());
}
