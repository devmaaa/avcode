//! Safe descriptions of questions avcode cannot present.

use std::net::Ipv6Addr;

use avcode_events::{QuestionDeclineReason, ThreadEvent};

#[derive(Clone, Debug)]
pub(crate) enum QuestionProblem {
    Secret,
    Url(Option<String>),
    Form,
    Shape,
    OutsideTurn,
}

impl QuestionProblem {
    pub(crate) fn url(url: Option<&str>) -> Self {
        Self::Url(url.and_then(host))
    }

    pub(crate) fn log(&self) -> &'static str {
        match self {
            Self::Secret => "declined a secret question",
            Self::Url(_) => "declined a URL elicitation",
            Self::Form => "declined an unsupported form",
            Self::Shape => "declined an unsupported question",
            Self::OutsideTurn => "declined a question outside the running turn",
        }
    }

    pub(crate) fn notice(self, harness: &str, subagent: Option<String>) -> ThreadEvent {
        let (reason, host) = match self {
            Self::Secret => (QuestionDeclineReason::Secret, None),
            Self::Url(host) => (QuestionDeclineReason::Link, host),
            Self::Form => (QuestionDeclineReason::Form, None),
            Self::Shape => (QuestionDeclineReason::Shape, None),
            Self::OutsideTurn => (QuestionDeclineReason::OutsideTurn, None),
        };
        ThreadEvent::QuestionDeclined {
            reason,
            harness: harness.into(),
            host,
            subagent,
        }
    }
}

pub(crate) fn looks_secret(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let compact: String = lower
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let words = lower.split(|c: char| !c.is_ascii_alphanumeric());
    [
        "password",
        "passphrase",
        "credential",
        "apikey",
        "privatekey",
        "accesstoken",
        "refreshtoken",
        "authtoken",
        "logincode",
        "signin",
        "login",
        "verificationcode",
        "onetimecode",
        "authentication",
        "clientsecret",
        "secretkey",
        "securitycode",
        "tokenvalue",
        "entertoken",
        "providetoken",
        "yourtoken",
        "pasteyour",
        "personalaccesstoken",
        "accesskey",
        "passcode",
        "bearertoken",
        "recoverycode",
        "authenticator",
    ]
    .iter()
    .any(|marker| compact.contains(marker))
        || words
            .into_iter()
            .any(|word| matches!(word, "secret" | "token" | "otp" | "oauth" | "pin" | "pwd"))
}

fn host(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if (!scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http"))
        || url
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b'\\')
    {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if let Some(bracketed) = authority.strip_prefix('[') {
        let (address, port) = bracketed.split_once(']')?;
        valid_port(port)?;
        return Some(format!("[{}]", address.parse::<Ipv6Addr>().ok()?));
    }
    let (host, port) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
    valid_port(port)?;
    let labels = host.strip_suffix('.').unwrap_or(host);
    (labels.len() <= 253 && labels.split('.').all(valid_label)).then(|| host.to_ascii_lowercase())
}

fn valid_port(port: &str) -> Option<()> {
    if !port.is_empty() {
        port.strip_prefix(':')?.parse::<u16>().ok()?;
    }
    Some(())
}

fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_display_host_never_contains_the_rest_of_the_url() {
        for (url, expected) in [
            (
                "https://user:private@example.test:321/path?q=private#fragment",
                Some("example.test"),
            ),
            ("HTTP://EXAMPLE.TEST/ignored", Some("example.test")),
            ("https://[::1]:81/file", Some("[::1]")),
            ("https://bad%20name.test/ignored", None),
            ("https://bad\\host.test/ignored", None),
            ("file:///path/private", None),
        ] {
            assert_eq!(host(url).as_deref(), expected, "{url}");
        }
    }
}
