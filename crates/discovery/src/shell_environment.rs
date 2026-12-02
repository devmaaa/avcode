//! Read a small selection of exported settings from a login shell.

use std::collections::HashSet;
use std::env::{join_paths, split_paths};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;
use tokio::time::timeout;

use crate::Environment;
use crate::process::{Output, Process};

const PROXIES: &[&str] = &[
    "http_proxy",
    "HTTP_PROXY",
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "ALL_PROXY",
    "ftp_proxy",
    "FTP_PROXY",
    "no_proxy",
    "NO_PROXY",
];
const CERTIFICATES: &[&str] = &[
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
    "GIT_SSL_CAINFO",
    "GIT_SSL_CAPATH",
    "AWS_CA_BUNDLE",
    "PIP_CERT",
    "GRPC_DEFAULT_SSL_ROOTS_FILE_PATH",
];
const LOCALE: &[&str] = &[
    "LANG",
    "LANGUAGE",
    "LC_ALL",
    "LC_CTYPE",
    "LC_COLLATE",
    "LC_MESSAGES",
    "LC_MONETARY",
    "LC_NUMERIC",
    "LC_TIME",
    "LC_ADDRESS",
    "LC_IDENTIFICATION",
    "LC_MEASUREMENT",
    "LC_NAME",
    "LC_PAPER",
    "LC_TELEPHONE",
];
const PROFILE_DIRECTORIES: &[&str] = &["CODEX_HOME", "CLAUDE_CONFIG_DIR", "GEMINI_CLI_HOME"];

/// The settings a login shell can contribute to discovery.
pub(crate) fn shell_names() -> impl Iterator<Item = &'static str> {
    ["PATH"].into_iter().chain(
        PROXIES
            .iter()
            .chain(CERTIFICATES)
            .chain(LOCALE)
            .chain(PROFILE_DIRECTORIES)
            .copied(),
    )
}

/// Why discovery used its inherited settings and known install folders.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShellEnvironmentUnavailable {
    Unavailable,
    TimedOut,
    InvalidOutput,
    NoPath,
}

impl fmt::Display for ShellEnvironmentUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self {
            Self::Unavailable => "Could not read the login shell environment.",
            Self::TimedOut => "The login shell took too long to respond.",
            Self::NoPath => "The login shell did not return an absolute PATH directory.",
            Self::InvalidOutput => "The login shell did not return usable environment settings.",
        };
        f.write_str(reason)
    }
}

/// Merge the login shell's PATH ahead of inherited directories. Inherited
/// profile, proxy and certificate choices take precedence. Take locale as a unit.
pub async fn merge_login_shell(
    environment: &mut Environment,
    shell: &Path,
    deadline: Duration,
    nonce: u128,
) -> Result<(), ShellEnvironmentUnavailable> {
    use ShellEnvironmentUnavailable::{InvalidOutput, NoPath, Unavailable};

    if !shell.is_absolute() || !environment.home.is_absolute() {
        return Err(Unavailable);
    }
    let begin = format!("avcode-{nonce:032x}-begin");
    let end = format!("avcode-{nonce:032x}-end");
    let names = shell_names().collect::<Vec<_>>().join(" ");
    let capture = format!(
        "/usr/bin/awk 'BEGIN {{ printf \"%s%c\", \"{begin}\", 0; \
         n = split(\"{names}\", names, \" \"); for (i = 1; i <= n; i++) {{ \
         k = names[i]; if (!(k in ENVIRON)) continue; v = ENVIRON[k]; \
         if (tolower(k) ~ /^(http|https|all|ftp)_proxy$/ && v ~ /@/) continue; \
         printf \"%s=%s%c\", k, v, 0; \
         }} printf \"%s%c\", \"{end}\", 0 }}' >&3"
    );
    // Keep startup chatter off the capture pipe. Only the command above
    // should write to fd 3, which carries the nonce-delimited records.
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", r#"exec 3>&1; exec "$@" >/dev/null 2>&1"#, "avcode"])
        .arg(shell)
        .args(["-l", "-i", "-c", &capture])
        .env_clear()
        .env("HOME", &environment.home)
        .env(
            "PATH",
            join_paths(&environment.path).map_err(|_| Unavailable)?,
        )
        .envs(
            environment
                .variables
                .iter()
                .filter(|(name, _)| {
                    [
                        "USER",
                        "LOGNAME",
                        "SHELL",
                        "TMPDIR",
                        "ZDOTDIR",
                        "XDG_CONFIG_HOME",
                    ]
                    .iter()
                    .any(|allowed| name == *allowed)
                })
                .cloned(),
        )
        .current_dir(&environment.home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = capture_environment(&mut command, deadline).await?;
    let variables = parse(&output.stdout, begin.as_bytes(), end.as_bytes()).ok_or(InvalidOutput)?;
    merge(environment, variables).then_some(()).ok_or(NoPath)
}

/// Read only PATH from the macOS login session when the shell supplies none.
pub async fn merge_launchctl_path(
    environment: &mut Environment,
    launchctl: &Path,
    deadline: Duration,
) -> Result<(), ShellEnvironmentUnavailable> {
    use ShellEnvironmentUnavailable::{InvalidOutput, NoPath, Unavailable};

    if !launchctl.is_absolute() {
        return Err(Unavailable);
    }
    let mut command = Command::new(launchctl);
    command
        .args(["getenv", "PATH"])
        .env_clear()
        .current_dir(&environment.home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = capture_environment(&mut command, deadline).await?;
    let path = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
    if path.contains(&0) || path.contains(&b'\n') {
        return Err(InvalidOutput);
    }
    let path = OsString::from_vec(path.to_vec());
    prepend_path(environment, &path).then_some(()).ok_or(NoPath)
}

async fn capture_environment(
    command: &mut Command,
    deadline: Duration,
) -> Result<Output, ShellEnvironmentUnavailable> {
    use ShellEnvironmentUnavailable::{InvalidOutput, TimedOut, Unavailable};

    let mut process = Process::spawn_in_session(command).map_err(|_| Unavailable)?;
    let captured = timeout(deadline, process.capture()).await;
    let result = captured.unwrap_or(Err(crate::ProbeFailure::TimedOut));
    let output = process.finish(result).await.map_err(|error| match error {
        crate::ProbeFailure::TimedOut => TimedOut,
        crate::ProbeFailure::OutputLimit => InvalidOutput,
        _ => Unavailable,
    })?;
    if output.code != Some(0) {
        return Err(Unavailable);
    }
    Ok(output)
}

fn parse(bytes: &[u8], begin: &[u8], end: &[u8]) -> Option<Vec<(&'static str, OsString)>> {
    let begin = [b"\0".as_slice(), begin, b"\0"].concat();
    let end = [b"\0".as_slice(), end, b"\0"].concat();
    // Prefix a delimiter to accept a capture at offset zero as well as
    // captures surrounded by other NUL-delimited output.
    let framed = [b"\0".as_slice(), bytes].concat();
    let mut starts = framed
        .windows(begin.len())
        .enumerate()
        .filter(|(_, bytes)| *bytes == begin);
    let (offset, _) = starts.next()?;
    if starts.next().is_some() {
        return None;
    }
    let payload = framed.get(offset + begin.len() - 1..)?;
    let stop = payload.windows(end.len()).position(|bytes| bytes == end)?;
    let records = payload.get(1..stop)?;
    let mut variables = Vec::new();
    let mut seen = HashSet::new();
    for record in records.split(|&byte| byte == 0) {
        let separator = record.iter().position(|&byte| byte == b'=')?;
        let name = shell_names().find(|name| name.as_bytes() == &record[..separator])?;
        if !seen.insert(name) {
            return None;
        }
        let value = OsString::from_vec(record[separator + 1..].to_vec());
        if !value.is_empty() && safe_value(name, &value) {
            variables.push((name, value));
        }
    }
    (!variables.is_empty()).then_some(variables)
}

/// Only accept absolute profile directories and credential-free proxy URLs.
pub(crate) fn safe_value(name: &str, value: &OsStr) -> bool {
    if PROFILE_DIRECTORIES.contains(&name) {
        return Path::new(value).is_absolute();
    }
    if name.eq_ignore_ascii_case("no_proxy") || !PROXIES.contains(&name) {
        return true;
    }
    value.to_str().is_some_and(|value| !value.contains('@'))
}

fn merge(environment: &mut Environment, variables: Vec<(&'static str, OsString)>) -> bool {
    let inherited_locale = environment
        .variables
        .iter()
        .any(|(name, _)| LOCALE.iter().any(|key| name == *key));
    let mut has_path = false;
    for (name, value) in variables {
        if name == "PATH" {
            has_path = prepend_path(environment, &value);
        } else if !(inherited_locale && LOCALE.contains(&name))
            && !environment
                .variables
                .iter()
                .any(|(key, inherited)| key == name && safe_value(name, inherited))
        {
            environment.variables.push((name.into(), value));
        }
    }
    has_path
}

fn prepend_path(environment: &mut Environment, value: &OsStr) -> bool {
    let mut path: Vec<_> = split_paths(value)
        .filter(|path| path.is_absolute())
        .collect();
    if path.is_empty() {
        return false;
    }
    path.append(&mut environment.path);
    environment.path = path;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_one_complete_marked_answer() {
        for (input, expected) in [
            (b"PATH=/wrong\0start\0PATH=/right\0SSL_CERT_FILE=/path\nwith newline\0end\0PATH=/wrong\0".as_slice(),
             Some(vec![("PATH", "/right".into()), ("SSL_CERT_FILE", "/path\nwith newline".into())])),
            (b"start\0PATH=/path\0end\0".as_slice(), Some(vec![("PATH", "/path".into())])),
            (b"start\0end\0".as_slice(), None),
            (b"start\0PATH=/a\0PATH=/b\0end\0".as_slice(), None),
            (b"start\0OPENAI_API_KEY=private\0end\0".as_slice(), None),
            (b"start\0HTTPS_PROXY=https://user:password@proxy.example\0end\0".as_slice(), None),
            (b"start\0PATH=/path\0".as_slice(), None),
            (b"start\0PATH=/path\0end\0start\0PATH=/other\0end\0".as_slice(), None),
        ] {
            assert_eq!(parse(input, b"start", b"end"), expected);
        }
    }

    #[test]
    fn arbitrary_shell_bytes_never_panic() {
        let mut state = 42_u32;
        for size in 0..256 {
            let bytes = (0..size)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    state.to_be_bytes()[0]
                })
                .collect::<Vec<_>>();
            let framed = [b"start\0".as_slice(), &bytes, b"\0end\0"].concat();
            let _ = parse(&bytes, b"start", b"end");
            let _ = parse(&framed, b"start", b"end");
        }
    }
}
