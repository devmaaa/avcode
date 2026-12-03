//! Names the exact match used by the engine's standing thread grant.

use super::value::ValueLine;

pub(super) struct Scope {
    pub(super) subject: String,
    pub(super) folder: Option<String>,
    description: &'static str,
}

impl Scope {
    /// The grant's subject and folder are exact values: marked and escaped.
    pub(super) fn words(&self, waiting: usize) -> ValueLine {
        let mut line = ValueLine::new()
            .words("Allow ")
            .words(self.description)
            .words(" “")
            .value(&self.subject)
            .words("” in this thread");
        if let Some(folder) = &self.folder {
            line = line.words(" in folder “").value(folder).words("”");
        }
        if waiting > 0 {
            let noun = if waiting == 1 {
                " other waiting request"
            } else {
                " other waiting requests"
            };
            line = line.words(" · also answers ").number(waiting).words(noun);
        }
        line
    }
}

pub(super) fn scope(key: &str) -> Scope {
    if let Ok([kind, folder, command]) = serde_json::from_str::<[String; 3]>(key)
        && kind == "codex-command"
    {
        return Scope {
            subject: command,
            folder: Some(folder),
            description: "exact command",
        };
    }
    let (description, subject) = if let Some(host) = key.strip_prefix("WebFetch host:") {
        ("fetches to", host)
    } else if matches!(key.split_once(' '), Some(("Bash" | "PowerShell", _))) {
        ("exact command", key)
    } else if key.starts_with("mcp__") {
        ("tool", key)
    } else {
        ("requests matching", key)
    };
    Scope {
        subject: subject.to_owned(),
        folder: None,
        description,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grant_words_name_the_actual_match_and_other_waiting_requests() {
        let cases = [
            (
                "mcp__files__read",
                2,
                "Allow tool “mcp__files__read” in this thread · also answers 2 other waiting requests",
            ),
            (
                "WebFetch host:example.test",
                0,
                "Allow fetches to “example.test” in this thread",
            ),
            (
                "Bash printf notes",
                1,
                "Allow exact command “Bash printf notes” in this thread · also answers 1 other waiting request",
            ),
            (
                r#"["codex-command","/project","printf notes"]"#,
                0,
                "Allow exact command “printf notes” in this thread in folder “/project”",
            ),
        ];
        for (key, waiting, words) in cases {
            assert_eq!(scope(key).words(waiting).text(), words);
        }
    }
}
