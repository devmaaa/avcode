use std::fmt;
use std::io;
use std::path::Path;

/// Safe launcher diagnostics shared by discovery and the drivers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LaunchFailure {
    ExecutableChanged,
    SelectionChanged,
    UpdateNeeded,
    DiscoveryRequired,
    MissingNativePackage,
    MissingInterpreter,
    UnsupportedCommand,
    InvalidConfiguration,
}

impl fmt::Display for LaunchFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl LaunchFailure {
    /// Guidance for the person using the harness.
    pub fn message(self) -> &'static str {
        match self {
            Self::DiscoveryRequired => {
                "Discovery has no verified executable for this harness. Refresh discovery before trying again."
            }
            Self::ExecutableChanged => {
                "The harness executable changed. Refresh discovery before trying again."
            }
            Self::SelectionChanged => {
                "Discovery now prefers another installation. Restore the previous selection before continuing this thread."
            }
            Self::UpdateNeeded => {
                "Update this harness to a supported version, then refresh discovery and try again."
            }
            Self::MissingNativePackage => {
                "The harness launcher could not find its native package. Reinstall the harness."
            }
            Self::MissingInterpreter => {
                "The harness launcher could not start its interpreter. Check the harness installation and PATH."
            }
            Self::UnsupportedCommand => {
                "The installed harness does not support the required command. Update the harness and refresh discovery."
            }
            Self::InvalidConfiguration => {
                "The harness could not load its configuration. Check it using the harness CLI."
            }
        }
    }

    /// Classify known diagnostics without keeping the process output.
    pub fn from_output(bytes: &[u8]) -> Option<Self> {
        String::from_utf8_lossy(bytes)
            .lines()
            .find_map(classify_line)
    }

    /// A runnable path with no interpreter is reported as ENOENT on Unix.
    pub fn from_spawn(error: &io::Error, executable: &Path, folder: &Path) -> Option<Self> {
        let unresolved = error.kind() == io::ErrorKind::NotFound
            || error.raw_os_error() == Some(rustix::io::Errno::NOEXEC.raw_os_error());
        (unresolved && executable.is_absolute() && executable.is_file() && folder.is_dir())
            .then_some(Self::MissingInterpreter)
    }
}

fn classify_line(line: &str) -> Option<LaunchFailure> {
    use LaunchFailure::*;

    let line = strip_terminal_color(line).to_ascii_lowercase();
    let mut words = line.split_ascii_whitespace();
    let first = words.next()?;
    let line = std::iter::once(first)
        .chain(words)
        .collect::<Vec<_>>()
        .join(" ");
    let diagnostic = line.trim_start_matches("error: ");
    if diagnostic.starts_with("missing optional dependency @openai/codex-")
        || diagnostic.starts_with("missing optional dependency @anthropic-ai/claude-code-")
        || line.starts_with("error [err_module_not_found]: cannot find package ")
    {
        Some(MissingNativePackage)
    } else if diagnostic.starts_with("env: ")
        && (diagnostic.ends_with(": no such file or directory")
            || diagnostic.ends_with(": not found"))
        || diagnostic.contains(": bad interpreter:")
    {
        Some(MissingInterpreter)
    } else if [
        "unexpected argument",
        "unrecognized subcommand",
        "unknown subcommand",
        "unknown command",
    ]
    .iter()
    .any(|prefix| diagnostic.starts_with(prefix))
        && [
            "'app-server'",
            "`app-server`",
            "\"app-server\"",
            "'acp'",
            "`acp`",
            "\"acp\"",
        ]
        .iter()
        .any(|command| diagnostic.contains(command))
    {
        Some(UnsupportedCommand)
    } else if [
        "invalid config",
        "error loading default config after config error",
        "error loading config",
    ]
    .iter()
    .any(|prefix| diagnostic.starts_with(prefix))
        || diagnostic.starts_with("config.toml is invalid")
    {
        Some(InvalidConfiguration)
    } else {
        None
    }
}

fn strip_terminal_color(line: &str) -> String {
    let mut clean = String::new();
    let mut characters = line.chars().peekable();
    while let Some(ch) = characters.next() {
        if ch == '\u{1b}' && characters.peek() == Some(&'[') {
            characters.next();
        } else if ch != '\u{9b}' {
            clean.push(ch);
            continue;
        }
        for parameter in characters.by_ref() {
            if ('@'..='~').contains(&parameter) {
                break;
            }
        }
    }
    clean
}
