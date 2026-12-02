//! The worst-case values the prepared worst-case demos carry. Each is either
//! something a harness or a person really produces, or the longest value the
//! engine accepts; none is random filler.

/// Delegation titles at or near the engine's 120-byte limit, in several
/// scripts, plus a blank one and a one-letter one.
pub(super) const TITLES: [&str; 6] = [
    // 116 bytes: hyphenated names with stacked diacritics.
    "Refactor anodized dark theme tokens — Đặng Thị Ngọc Hân & Aleksandra Wiśniewska-Kowalczyk (QA)",
    // One German compound, no break opportunity.
    "Donaudampfschifffahrtsgesellschaftskapitänswitwenrentenversicherungsbeitragsrückerstattung",
    // Right-to-left.
    "مراجعة ترتيب إعادة التشغيل بعد انقطاع الاتصال بالخادم",
    // Blank: whitespace only.
    "   ",
    // Markup and an emoji ZWJ sequence that must stay literal text.
    "<script>alert(1)</script> **bold** &amp; 👩🏽‍💻 Priya",
    // One letter.
    "J",
];

/// A realistic multi-line command a harness asks to run: a heredoc that
/// writes a migration, then runs it. Far taller than the card's room.
pub(super) const HEREDOC: &str = "cat > crates/storage/src/schema/012_thread_title_backfill.sql <<'SQL'\n\
-- Backfill titles for threads saved before titles were derived.\n\
UPDATE threads\n   SET title = substr(first_message, 1, 80)\n WHERE title IS NULL\n   AND first_message IS NOT NULL;\n\
UPDATE threads SET title = 'New thread' WHERE title IS NULL;\n\
CREATE INDEX IF NOT EXISTS threads_by_activity ON threads (activity_order DESC);\n\
SQL\n\
sqlite3 \"$HOME/Library/Application Support/avcode/threads.sqlite3\" < crates/storage/src/schema/012_thread_title_backfill.sql && \\\n\
  cargo test -p avcode-storage --test migrations -- --nocapture --test-threads=1 2>&1 | tee /tmp/avcode-migration-$(date +%Y%m%dT%H%M%S).log";

/// A single-line command with no break opportunity for 180 characters.
pub(super) const UNBROKEN: &str = "RUSTFLAGS=-Cforce-frame-pointers=yes,-Csymbol-mangling-version=v0,-Ctarget-cpu=native,-Clink-arg=-Wl,-dead_strip,-Clink-arg=-fuse-ld=/opt/homebrew/opt/llvm/bin/ld64.lld cargo build --profile=release-with-debug-info --target=aarch64-apple-darwin";

/// A deep path whose file name differs only at its end.
pub(super) const DEEP_PATH: &str = "crates/app/src/composer/permission_card/delegation/northwind_industries_holdings/onboarding/Q3 Board Deck — FINAL (revised) v12 [approved by legal].rs";

/// A long URL whose meaningful part is at the end.
pub(super) const URL: &str = "https://example.com/workspaces/northwind-industries-holdings/projects/q3-launch/docs/9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f?tab=comments&filter=unresolved&assignee=bartholomew.fitzgerald%40northwind-industries-holdings.example.com";

/// What Claude Code offers for a command it may remember: its real wording,
/// with the command and folder in the label.
pub(super) const ALWAYS_LABEL: &str = "Yes, and don't ask again for git push --force-with-lease origin feat/first-version-on-prepared-data commands in /Users/aleksandra.wisniewska-kowalczyk/dev/northwind-industries-holdings";
pub(super) const REJECT_LABEL: &str = "No, and tell Claude what to do differently (esc)";

/// The person-facing reply, mixing everything a reply really carries.
pub(super) const REPLY: &str = "I checked the ¦**token export** and the ¦seam calibration. Three things need you:\n\n\
1. The export path `crates/app/src/theme/tokens/anodized_graphite_dark_mode_calibrated_seams_v12_final.rs` is longer than the column.\n\
2. The design note links to https://example.com/workspaces/northwind-industries-holdings/projects/q3-launch/docs/9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f?tab=comments&filter=unresolved\n\
3. A title from the harness reads literally: <script>alert(1)</script> &amp; **not bold**\n\n\
مراجعة ترتيب إعادة التشغيل بعد انقطاع الاتصال بالخادم — this line is right-to-left.\n\n\
王秀英 asked for the CJK review; 👩🏽‍💻 Priya and Jo will pair on it.\n\n\
`aVeryLongIdentifierWithoutAnyBreakOpportunityThatAHarnessReallyEmitsWhenItQuotesAGeneratedSymbolName_9f8e7d6c5b4a4c3d8e2f1a0b9c8d7e6f`\n";

/// A plan as long as a careful harness writes, with long and short steps.
pub(super) const PLAN: [&str; 12] = [
    "Read the thread log",
    "J",
    "Update the replay check so that every saved sequence number is compared with the live one, including pages written before the migration and pages that were only partially flushed when the process stopped",
    "Benachrichtigungseinstellungen",
    "مراجعة ترتيب إعادة التشغيل",
    "<script>alert(1)</script>",
    "Run cargo test --workspace",
    "Check Đặng Thị Ngọc Hân's contrast notes",
    "Write the change summary",
    "Ask Aleksandra Wiśniewska-Kowalczyk to review",
    "Measure the sidebar list at 1,284 threads",
    "Ship it",
];

/// A question header and text at the length a careful harness writes.
pub(super) const HEADER: &str = "Benachrichtigungseinstellungen";
pub(super) const QUESTION: &str = "Which of the dark theme calibrations should I apply before the release? The seam contrast, the anodized catch-light and the recessed well shadow each change every surface, so I want to be sure before I edit the tokens that Aleksandra Wiśniewska-Kowalczyk and Đặng Thị Ngọc Hân approved last week.";

/// Question options: long labels with descriptions, one-letter ones, RTL,
/// markup and German compounds.
pub(super) const OPTIONS: [(&str, Option<&str>); 12] = [
    (
        "Apply the calibrated seams (rgba(0,0,0,0.92) + rgba(255,255,255,0.045)) everywhere",
        Some(
            "Every horizontal and vertical groove in both themes, including the sidebar, the title row and the recessed well.",
        ),
    ),
    ("J", None),
    (
        "Paramètres de confidentialité et de sécurité",
        Some("French copy runs about 30% longer than English."),
    ),
    (
        "Donaudampfschifffahrtsgesellschaftskapitänswitwenrentenversicherungsbeitragsrückerstattung",
        None,
    ),
    (
        "مراجعة ترتيب إعادة التشغيل",
        Some("خيار من اليمين إلى اليسار"),
    ),
    (
        "<b>Keep</b> &amp; **review**",
        Some("Markup that must read literally."),
    ),
    ("Only the catch-light", None),
    (
        "Only the recessed well shadow",
        Some("The well keeps its 13px radius."),
    ),
    ("👩🏽‍💻 Ask Priya", None),
    ("Đặng Thị Ngọc Hân's variant", None),
    (
        "Leave the tokens as they are and write a note in docs/design/anodized-graphite-dark-mode-calibration-notes-v12.md",
        None,
    ),
    ("Other", None),
];

/// A failed turn's detail: what a harness's stack trace really looks like.
pub(super) const FAILURE: &str = "The harness stopped: thread 'tokio-runtime-worker' panicked at crates/storage/src/thread_log/chunks.rs:214:37:\n\
called `Result::unwrap()` on an `Err` value: SqliteFailure(Error { code: DatabaseBusy, extended_code: 5 }, Some(\"database is locked\"))\n\
stack backtrace:\n   0: rust_begin_unwind\n   1: core::panicking::panic_fmt\n   2: core::result::unwrap_failed\n\
   3: avcode_storage::thread_log::chunks::ChunkWriter::flush_pending_pages_before_the_migration_backfill_completes\n\
   4: avcode_storage::thread_log::writer::ThreadLogWriter::append_batch\n\
note: Some details are omitted, run with `RUST_BACKTRACE=full` for a verbose backtrace.";

/// A delegated assignment at the engine's 16 KiB task limit: a real brief
/// repeated as a person pastes a long one.
pub(super) fn long_task() -> String {
    let paragraph = "Review the replay after a failed append. Check which records are durable, where the latest successful sequence is stored, and how a recovered child rejoins its parent. Then outline the smallest regression test that would cover a failed SQLite transaction, with the file and line of each assertion.\n\n";
    let mut task = String::new();
    while task.len() + paragraph.len() <= 16 * 1024 {
        task.push_str(paragraph);
    }
    task
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_fit_the_engine_limit() {
        for title in TITLES {
            assert!(title.len() <= 120, "{title} is {} bytes", title.len());
        }
        assert!(long_task().len() <= 16 * 1024);
        assert!(long_task().len() > 15 * 1024);
    }
}
