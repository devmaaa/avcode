use crate::process::{Output, Probe};
use crate::{Harness, ProbeFailure};

pub(crate) async fn check(probe: &Probe<'_>) -> Result<String, ProbeFailure> {
    let output = probe.capture(&["--version"]).await?;
    parse(probe.harness, &output).inspect_err(|_| probe.classify_failed_output(&output))
}

fn parse(harness: Harness, output: &Output) -> Result<String, ProbeFailure> {
    if output.code != Some(0) {
        return Err(ProbeFailure::UnexpectedExit { code: output.code });
    }
    let stdout = text(&output.stdout)?;
    let line = if stdout.is_empty() {
        text(&output.stderr)?
    } else {
        stdout
    };
    let version = match harness {
        Harness::ClaudeCode => line.strip_suffix(" (Claude Code)").unwrap_or(line),
        Harness::Codex => line.strip_prefix("codex-cli ").unwrap_or(line),
        Harness::Antigravity => line
            .strip_prefix("agy ")
            .or_else(|| line.strip_prefix("Antigravity CLI "))
            .unwrap_or(line),
        Harness::Unknown => return Err(ProbeFailure::Unknown),
    };
    let version = version.strip_prefix('v').unwrap_or(version);
    if valid_version(version) {
        Ok(version.to_owned())
    } else {
        Err(ProbeFailure::UnrecognizedOutput)
    }
}

pub(crate) fn antigravity_handshake(name: &str, version: &str) -> Option<String> {
    if name != "antigravity-acp" {
        return None;
    }
    let version = version
        .strip_prefix("agy_acp_server_")
        .or_else(|| version.strip_prefix('v'))
        .unwrap_or(version);
    valid_version(version).then(|| version.to_owned())
}

/// Whether a harness reported a bounded version with a valid release and suffixes.
pub fn valid_version(version: &str) -> bool {
    if version.len() > 64 {
        return false;
    }
    let (release, build) = split_suffix(version, '+');
    let (release, prerelease) = split_suffix(release, '-');
    let mut parts = release.split('.');
    parts
        .by_ref()
        .take(3)
        .filter(|part| {
            part.bytes().all(|byte| byte.is_ascii_digit()) && part.parse::<u64>().is_ok()
        })
        .count()
        == 3
        && parts.next().is_none()
        && [build, prerelease]
            .into_iter()
            .flatten()
            .all(|suffix| suffix.split('.').all(valid_identifier))
}

fn split_suffix(text: &str, separator: char) -> (&str, Option<&str>) {
    text.split_once(separator)
        .map_or((text, None), |(part, suffix)| (part, Some(suffix)))
}

fn valid_identifier(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

pub(crate) fn text(bytes: &[u8]) -> Result<&str, ProbeFailure> {
    std::str::from_utf8(bytes)
        .map(str::trim)
        .map_err(|_| ProbeFailure::UnrecognizedOutput)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_version_lines_and_rejects_ambiguous_output() {
        for (harness, line, expected) in [
            (
                Harness::ClaudeCode,
                "2.1.118 (Claude Code)\n",
                Ok("2.1.118"),
            ),
            (
                Harness::Codex,
                "codex-cli 0.171.0-alpha.1+build.2\n",
                Ok("0.171.0-alpha.1+build.2"),
            ),
            (
                Harness::Codex,
                "codex-cli 0.172.0+\n",
                Err(ProbeFailure::UnrecognizedOutput),
            ),
            (Harness::Antigravity, "v1.5.12\n", Ok("1.5.12")),
            (
                Harness::Antigravity,
                "version unknown\n1.5.12\n",
                Err(ProbeFailure::UnrecognizedOutput),
            ),
            (
                Harness::Antigravity,
                "1.5.12+\n",
                Err(ProbeFailure::UnrecognizedOutput),
            ),
        ] {
            let output = Output {
                stdout: line.as_bytes().to_vec(),
                stderr: vec![],
                code: Some(0),
            };
            assert_eq!(
                parse(harness, &output).as_deref(),
                expected.as_ref().copied()
            );
        }
    }
}
