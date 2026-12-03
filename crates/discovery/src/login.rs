use serde::Deserialize;

use crate::process::{Output, Probe};
use crate::version::text;
use crate::{Harness, LoginKind, LoginState, ProbeFailure, json_object};

pub(crate) async fn check(probe: &Probe<'_>) -> Result<LoginState, ProbeFailure> {
    let args: &[&str] = match probe.harness {
        Harness::ClaudeCode => &["auth", "status", "--json"],
        Harness::Codex => &["login", "status"],
        Harness::Antigravity | Harness::Unknown => return Err(ProbeFailure::Unknown),
    };
    let output = probe.capture(args).await?;
    (if probe.harness == Harness::ClaudeCode {
        claude(&output)
    } else {
        codex(&output)
    })
    .inspect_err(|_| probe.classify_failed_output(&output))
}

#[derive(Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
struct ClaudeStatus {
    logged_in: bool,
    auth_method: String,
}

fn claude(output: &Output) -> Result<LoginState, ProbeFailure> {
    let code = login_exit_code(output.code)?;
    let status: ClaudeStatus = json_object::decode(&output.stdout)?;
    if let Ok(other) = json_object::decode::<ClaudeStatus>(&output.stderr)
        && other != status
    {
        return Err(ProbeFailure::UnrecognizedOutput);
    }
    let login = claude_status(&status)?;
    check_other_stream(login, None, &output.stderr)?;
    confirm(code, login)
}

fn claude_status(status: &ClaudeStatus) -> Result<LoginState, ProbeFailure> {
    let kind = match (status.logged_in, status.auth_method.as_str()) {
        (false, "none") => return Ok(LoginState::NotSignedIn),
        (true, "claude.ai") => LoginKind::SubscriptionLogin,
        (true, "api_key" | "api_key_helper") => LoginKind::ApiKey,
        (true, method) if valid_unfamiliar_method(method) => LoginKind::Unspecified,
        _ => return Err(ProbeFailure::UnrecognizedOutput),
    };
    Ok(LoginState::SignedIn { kind })
}

fn valid_unfamiliar_method(method: &str) -> bool {
    !method.is_empty()
        && method.trim() == method
        && method != "none"
        && !method.chars().any(char::is_control)
}

const API_KEY_NOTICE: &str = "Authentication is checked when you send a request.";

fn codex(output: &Output) -> Result<LoginState, ProbeFailure> {
    let code = login_exit_code(output.code)?;
    let stdout = text(&output.stdout)?;
    let stderr = text(&output.stderr).ok();
    // The CLI has printed its status on either stream. Prefer stdout when it
    // supplies a status. Only an empty stdout or the known PATH warning makes
    // stderr the status stream.
    let state = if stdout.is_empty() || stdout == "WARNING: proceeding without PATH aliases" {
        stderr.and_then(codex_status)
    } else {
        let state = codex_status(stdout);
        if let Some(state) = state {
            check_other_stream(state, stderr.and_then(codex_status), &output.stderr)?;
        }
        state
    };
    confirm(code, state.ok_or(ProbeFailure::UnrecognizedOutput)?)
}

fn codex_status(status: &str) -> Option<LoginState> {
    let kind = match status {
        "Not logged in" => return Some(LoginState::NotSignedIn),
        "Logged in using ChatGPT" => LoginKind::SubscriptionLogin,
        "Logged in using Amazon Bedrock API key" => LoginKind::ApiKey,
        "Logged in using access token"
        | "Logged in using personal access token"
        | "Logged in using workload identity"
        | "Logged in using Agent Identity"
        | "Logged in using Amazon Bedrock AWS access keys" => LoginKind::Unspecified,
        status if masked_codex_key(status) => LoginKind::ApiKey,
        _ => return None,
    };
    Some(LoginState::SignedIn { kind })
}

fn check_other_stream(
    status: LoginState,
    other_status: Option<LoginState>,
    other: &[u8],
) -> Result<(), ProbeFailure> {
    let contradictory_diagnostic = String::from_utf8_lossy(other).lines().any(|line| {
        let line = line.trim();
        line.starts_with("Error checking login status:")
            || (matches!(status, LoginState::SignedIn { .. })
                && matches!(line, "Not logged in" | "Authentication required"))
    });
    if contradictory_diagnostic || other_status.is_some_and(|other| other != status) {
        Err(ProbeFailure::UnrecognizedOutput)
    } else {
        Ok(())
    }
}

fn masked_codex_key(status: &str) -> bool {
    // Codex's status prints a placeholder or a partially masked key. Retain
    // only the fact that the reported mode was an API key.
    let mut lines = status.lines();
    let mask = lines.next().and_then(|line| {
        line.strip_prefix("API key configured - ")
            .or_else(|| line.strip_prefix("Logged in using an API key - "))
    });
    let valid = match mask {
        Some("***") => true,
        Some(mask) => mask.split_once("***").is_some_and(|(head, tail)| {
            head.len() == 8
                && tail.len() == 5
                && [head, tail].iter().all(|part| {
                    part.bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                })
        }),
        None => false,
    };
    valid && matches!(lines.next(), None | Some(API_KEY_NOTICE)) && lines.next().is_none()
}

fn login_exit_code(code: Option<i32>) -> Result<i32, ProbeFailure> {
    match code {
        Some(code @ (0 | 1)) => Ok(code),
        _ => Err(ProbeFailure::UnexpectedExit { code }),
    }
}

fn confirm(code: i32, state: LoginState) -> Result<LoginState, ProbeFailure> {
    let expected = i32::from(state == LoginState::NotSignedIn);
    if code == expected {
        Ok(state)
    } else {
        Err(ProbeFailure::UnexpectedExit { code: Some(code) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_checks_the_method_and_status_together() {
        let samples = [
            (
                r#"{"loggedIn":true,"authMethod":"claude.ai","futureField":{}}"#,
                0,
                Ok(LoginState::SignedIn {
                    kind: LoginKind::SubscriptionLogin,
                }),
            ),
            (
                r#"{"loggedIn":true,"authMethod":"api_key"}"#,
                0,
                Ok(LoginState::SignedIn {
                    kind: LoginKind::ApiKey,
                }),
            ),
            (
                r#"{"loggedIn":false,"authMethod":"none"}"#,
                1,
                Ok(LoginState::NotSignedIn),
            ),
            (
                r#"{"loggedIn":true,"authMethod":"claude.ai"}"#,
                1,
                Err(ProbeFailure::UnexpectedExit { code: Some(1) }),
            ),
            (
                r#"{"loggedIn":false,"authMethod":"none"}"#,
                0,
                Err(ProbeFailure::UnexpectedExit { code: Some(0) }),
            ),
            (
                r#"{"loggedIn":true,"authMethod":"future"}"#,
                0,
                Ok(LoginState::SignedIn {
                    kind: LoginKind::Unspecified,
                }),
            ),
            (
                r#"{"loggedIn":true,"loggedIn":false,"authMethod":"none"}"#,
                1,
                Err(ProbeFailure::UnrecognizedOutput),
            ),
            (
                r#"{"loggedIn":true,"authMethod":"none"}"#,
                0,
                Err(ProbeFailure::UnrecognizedOutput),
            ),
            (
                r#"{"loggedIn":false,"authMethod":"future"}"#,
                1,
                Err(ProbeFailure::UnrecognizedOutput),
            ),
            (
                r#"{"loggedIn":true,"authMethod":"future"}"#,
                1,
                Err(ProbeFailure::UnexpectedExit { code: Some(1) }),
            ),
            ("malformed", 0, Err(ProbeFailure::UnrecognizedOutput)),
        ];
        for (stdout, code, expected) in samples {
            assert_eq!(claude(&sample(stdout, "", code)), expected);
        }
    }

    #[test]
    fn codex_accepts_known_text_and_treats_other_errors_as_indeterminate() {
        let samples = [
            (
                "Logged in using ChatGPT\n",
                0,
                Ok(LoginState::SignedIn {
                    kind: LoginKind::SubscriptionLogin,
                }),
            ),
            (
                "API key configured - example0***00000\nAuthentication is checked when you send a request.\n",
                0,
                Ok(LoginState::SignedIn {
                    kind: LoginKind::ApiKey,
                }),
            ),
            (
                "Logged in using an API key - ***\n",
                0,
                Ok(LoginState::SignedIn {
                    kind: LoginKind::ApiKey,
                }),
            ),
            ("Not logged in\n", 1, Ok(LoginState::NotSignedIn)),
            (
                "Not logged in\n",
                0,
                Err(ProbeFailure::UnexpectedExit { code: Some(0) }),
            ),
            (
                "Error checking login status: failure\n",
                1,
                Err(ProbeFailure::UnrecognizedOutput),
            ),
            (
                "Logged in using ChatGPT?\n",
                0,
                Err(ProbeFailure::UnrecognizedOutput),
            ),
            (
                "API key configured - garbage\n",
                0,
                Err(ProbeFailure::UnrecognizedOutput),
            ),
            (
                "Not logged in\nLogged in using ChatGPT\n",
                0,
                Err(ProbeFailure::UnrecognizedOutput),
            ),
        ];
        for (stderr, code, expected) in samples {
            assert_eq!(codex(&sample("", stderr, code)), expected);
        }
    }

    #[test]
    fn wrapper_warnings_cannot_override_a_recognized_status() {
        let signed_in = LoginState::SignedIn {
            kind: LoginKind::SubscriptionLogin,
        };
        let warning = "WARNING: proceeding without PATH aliases";
        let status = "Logged in using ChatGPT";
        for (out, err, code, expected) in [
            (status, warning, 0, Ok(signed_in)),
            (warning, status, 0, Ok(signed_in)),
            (status, "arbitrary startup diagnostic", 0, Ok(signed_in)),
            (
                status,
                warning,
                1,
                Err(ProbeFailure::UnexpectedExit { code: Some(1) }),
            ),
            (
                status,
                "Not logged in",
                0,
                Err(ProbeFailure::UnrecognizedOutput),
            ),
            (
                status,
                "Error checking login status: unavailable",
                0,
                Err(ProbeFailure::UnrecognizedOutput),
            ),
            (
                "unknown status",
                warning,
                0,
                Err(ProbeFailure::UnrecognizedOutput),
            ),
            (
                "unknown status",
                status,
                0,
                Err(ProbeFailure::UnrecognizedOutput),
            ),
        ] {
            assert_eq!(codex(&sample(out, err, code)), expected);
        }
        let claude_status = r#"{"loggedIn":true,"authMethod":"claude.ai"}"#;
        assert_eq!(claude(&sample(claude_status, warning, 0)), Ok(signed_in));
        assert_eq!(
            claude(&sample(claude_status, "Authentication required", 0)),
            Err(ProbeFailure::UnrecognizedOutput)
        );
    }

    #[test]
    fn claude_rejects_contradictory_status_even_when_both_methods_are_unfamiliar() {
        let future = r#"{"loggedIn":true,"authMethod":"future"}"#;
        let other = r#"{"loggedIn":true,"authMethod":"another"}"#;
        let signed_out = r#"{"loggedIn":false,"authMethod":"none"}"#;
        for contradiction in [other, signed_out] {
            assert_eq!(
                claude(&sample(future, contradiction, 0)),
                Err(ProbeFailure::UnrecognizedOutput)
            );
        }
    }

    #[test]
    fn status_parsers_accept_arbitrary_bytes_without_panicking() {
        let mut state = 0x1234_abcd_u32;
        for len in 0..256 {
            let mut bytes = Vec::with_capacity(len);
            for _ in 0..len {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                bytes.push(state.to_be_bytes()[0]);
            }
            let output = Output {
                stdout: bytes.iter().rev().copied().collect(),
                stderr: bytes,
                code: Some(i32::from(len % 2 != 0)),
            };
            let _ = claude(&output);
            let _ = codex(&output);
        }
    }

    fn sample(stdout: &str, stderr: &str, code: i32) -> Output {
        Output {
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
            code: Some(code),
        }
    }
}
