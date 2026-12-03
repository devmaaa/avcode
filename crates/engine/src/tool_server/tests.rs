#![allow(clippy::unwrap_used, clippy::panic)]

mod endpoint;
mod protocol;
mod transport;

/// The longest base that leaves room for the engine's own folder and socket
/// name inside a Unix socket address.
const LONGEST_BASE: usize = 66;

fn payload(result: &serde_json::Value) -> serde_json::Value {
    assert!(result.get("structuredContent").is_none());
    let parts = result["content"].as_array().unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0]["type"], "text");
    serde_json::from_str(parts[0]["text"].as_str().unwrap()).unwrap()
}

fn scratch() -> tempfile::TempDir {
    // Cargo provides CARGO_TARGET_TMPDIR only to integration tests. Locate
    // this unit test's profile from either Cargo's deps or build layout.
    let executable = std::env::current_exe().unwrap().canonicalize().unwrap();
    let build = executable
        .ancestors()
        .find(|path| path.ends_with("deps") || path.ends_with("build"))
        .unwrap();
    let temporary = build.ancestors().nth(2).unwrap().join("tmp");
    std::fs::create_dir_all(&temporary).unwrap();
    private_directory(&temporary)
}

/// Makes a private scratch folder short enough for a socket address: in the
/// build tree when its path fits, otherwise in the per-user temporary folder.
fn private_directory(build_tree: &std::path::Path) -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;

    const NAME: usize = 3;
    let parent = if build_tree.as_os_str().len() + 1 + NAME <= LONGEST_BASE {
        build_tree.to_owned()
    } else {
        std::env::temp_dir().canonicalize().unwrap()
    };
    tempfile::Builder::new()
        .prefix("")
        .rand_bytes(NAME)
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)
        .unwrap()
}

mod budget;
