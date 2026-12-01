use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Local {
    pub(super) path: PathBuf,
    pub(super) line: Option<u32>,
    pub(super) column: Option<u32>,
}

impl Local {
    pub(super) fn label(&self) -> String {
        let mut label = self.path.display().to_string();
        if let Some(line) = self.line {
            label.push_str(&format!(":{line}"));
        }
        if let Some(column) = self.column {
            label.push_str(&format!(":{column}"));
        }
        label
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Target<'a> {
    Web(&'a str),
    File(Local),
}

pub(super) fn resolve<'a>(url: &'a str, root: Option<&Path>) -> Option<Target<'a>> {
    if url.chars().any(char::is_control) {
        return None;
    }
    if let Some((scheme, host)) = url.split_once("://")
        && (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
    {
        return (!host.is_empty()).then_some(Target::Web(url));
    }
    let root = root.filter(|root| root.is_absolute())?;
    let (url, file_uri) = match url.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("file") => {
            if rest.starts_with('/') {
                (rest, true)
            } else {
                let (host, _) = rest.split_once('/')?;
                if !host.eq_ignore_ascii_case("localhost") {
                    return None;
                }
                (&rest[host.len()..], true)
            }
        }
        Some(_) => return None,
        None => (url, false),
    };
    let (path, line, column) = if let Some((path, anchor)) = url.split_once('#') {
        let anchor = anchor.strip_prefix('L')?;
        let (line, column) = match anchor.split_once(['C', ':']) {
            Some((line, column)) => (number(line)?, Some(number(column)?)),
            None => (number(anchor)?, None),
        };
        (path, Some(line), column)
    } else {
        position(url)
    };
    if path.is_empty() || (!file_uri && path.contains(':')) || path.starts_with("//") {
        return None;
    }
    let path = decode(path)?;
    if path.chars().any(char::is_control) {
        return None;
    }
    Some(Target::File(Local {
        path: root.join(path),
        line,
        column,
    }))
}

fn position(url: &str) -> (&str, Option<u32>, Option<u32>) {
    let Some((prefix, last)) = url.rsplit_once(':') else {
        return (url, None, None);
    };
    let Some(last) = number(last) else {
        return (url, None, None);
    };
    if let Some((path, line)) = prefix.rsplit_once(':')
        && let Some(line) = number(line)
    {
        return (path, Some(line), Some(last));
    }
    (prefix, Some(last), None)
}

fn number(text: &str) -> Option<u32> {
    text.parse::<u32>().ok().filter(|&number| number != 0)
}

fn decode(path: &str) -> Option<String> {
    let mut output = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            output.push(((high << 4) | low) as u8);
        } else {
            output.push(byte);
        }
    }
    String::from_utf8(output).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_links_preserve_unicode_absolute_paths_and_positions() {
        let root = Some(Path::new("/project"));
        for (url, label) in [
            ("src/語%20file.rs:12:4", "/project/src/語 file.rs:12:4"),
            ("file:///project/lib.rs#L9C2", "/project/lib.rs:9:2"),
            ("FILE://localhost/project/lib.rs#L13", "/project/lib.rs:13"),
            ("/project/lib.rs:1", "/project/lib.rs:1"),
        ] {
            let Some(Target::File(file)) = resolve(url, root) else {
                panic!("expected file target for {url}");
            };
            assert_eq!(file.label(), label);
        }
        assert_eq!(resolve("lib.rs:1", None), None);
        assert_eq!(resolve("file://host/project/lib.rs#L9", root), None);
    }

    #[test]
    fn web_scheme_matching_is_case_insensitive_and_other_schemes_are_inert() {
        for url in ["HTTPS://example.invalid", "HtTp://example.invalid"] {
            assert_eq!(resolve(url, None), Some(Target::Web(url)));
        }
        let root = Some(Path::new("/project"));
        for url in [
            "javascript:alert(1)",
            "data:text/html,Hello",
            "ftp://example.invalid",
            "mailto:person@example.invalid",
            "https://",
            "a%00b.rs",
        ] {
            assert_eq!(resolve(url, root), None, "{url}");
        }
    }
}
