use super::preview::{Contents, prepare};
use super::{lines, patch_body};

#[test]
fn distant_replacements_keep_every_other_line() {
    let old = (1..=400).map(|i| format!("line {i}\n")).collect::<String>();
    let new = old
        .replace("line 20\n", "changed 20\n")
        .replace("line 380\n", "changed 380\n");
    let changes = lines(&old, &new);
    assert_eq!(changes.iter().filter(|(mark, _)| *mark == ' ').count(), 398);
    assert_eq!(changes.iter().filter(|(mark, _)| *mark == '-').count(), 2);
    assert_eq!(changes.iter().filter(|(mark, _)| *mark == '+').count(), 2);
}

#[test]
fn byte_exact_lines_preserve_endings() {
    for (old, new) in [
        ("x", "x\n"),
        ("x\n", "x"),
        ("one\r\ntwo\r\n", "one\ntwo\n"),
        ("one\r\ntwo\nthree\r\n", "one\r\n2\nthree"),
        ("has\ra CR", "\u{feff}has\ra CR"),
        ("\told 中\r\n\r\n尾部\t  ", "\tnew 🦀\r\n\r\n尾部\t  \r\n"),
    ] {
        let changes = lines(old, new);
        assert!(
            changes.iter().any(|(mark, _)| *mark != ' '),
            "{old:?} → {new:?}"
        );
        assert_eq!(
            changes
                .iter()
                .filter(|(mark, _)| *mark != '+')
                .map(|(_, line)| *line)
                .collect::<String>(),
            old
        );
        assert_eq!(
            changes
                .iter()
                .filter(|(mark, _)| *mark != '-')
                .map(|(_, line)| *line)
                .collect::<String>(),
            new
        );
    }
}

#[test]
fn unterminated_rows_get_a_patch_marker() {
    assert_eq!(
        patch_body(&lines("x", "x\n")),
        "-x\n\\ No newline at end of file\n+x\n"
    );
}

#[test]
fn sample_patch() {
    assert_eq!(
        prepare("x", Some("x"), "x\n").patch,
        "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,1 +1,1 @@\n-x\n\\ No newline at end of file\n+x\n"
    );
}

#[test]
fn ignores_no_whitespace_and_preserves_short_context() {
    let old = "prefix\n\tvalue\nblank\nunchanged\nlast  \n";
    let new = "prefix\n    value\n\nunchanged\nlast\n";
    assert_eq!(
        lines(old, new),
        [
            (' ', "prefix\n"),
            ('-', "\tvalue\n"),
            ('-', "blank\n"),
            ('+', "    value\n"),
            ('+', "\n"),
            (' ', "unchanged\n"),
            ('-', "last  \n"),
            ('+', "last\n"),
        ],
    );
}

#[test]
fn empty_creation_empty_result_and_no_change_are_distinct() {
    let new = prepare("empty.txt", None, "");
    let same = prepare("empty.txt", Some(""), "");
    let cleared = prepare("empty.txt", Some("old\n"), "");
    let created = prepare("new.txt", None, "first\nlast");
    assert_eq!(new.contents, Contents::CreatedEmpty);
    assert_eq!(same.contents, Contents::Unchanged);
    assert_eq!(cleared.contents, Contents::Emptied);
    assert_eq!(new.rows, 0);
    assert_eq!(same.rows, 0);
    assert_eq!(cleared.rows, 1);
    assert_eq!(
        new.patch,
        "diff --git a/empty.txt b/empty.txt\nnew file mode 100644\n"
    );
    assert!(same.patch.is_empty());
    assert!(
        prepare("same.txt", Some("keep\r\nlast"), "keep\r\nlast")
            .patch
            .is_empty()
    );
    assert!(
        cleared
            .patch
            .contains("+++ b/empty.txt\n@@ -1,1 +0,0 @@\n-old\n")
    );
    assert!(
        created
            .patch
            .contains("--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1,2 @@\n")
    );
    assert_eq!(apply("", &created.patch), "first\nlast");
}

#[test]
fn separate_regions_keep_their_original_coordinates() {
    let old = (1..=95).map(|i| format!("line {i}\n")).collect::<String>();
    let new = old
        .replace("line 10\n", "inserted\nnew 10\n")
        .replace("line 40\n", "")
        .replace("line 70\n", "new 70\n");
    let preview = prepare("ranges.txt", Some(&old), &new);
    let headers: Vec<_> = preview
        .patch
        .lines()
        .filter(|line| line.starts_with("@@"))
        .collect();
    assert_eq!(
        headers,
        ["@@ -7,7 +7,8 @@", "@@ -37,7 +38,6 @@", "@@ -67,7 +67,7 @@"]
    );
    assert_eq!(apply(&old, &preview.patch), new);
}

#[test]
fn sparse_preview_can_open_any_omitted_context_page() {
    let old = (1..=2_000)
        .map(|i| format!("line {i}\r\n"))
        .collect::<String>();
    let new = old
        .replace("line 20\r\n", "added\r\nnew 20\r\n")
        .replace("line 1900\r\n", "new 1900\r\n");
    let preview = prepare("sparse.txt", Some(&old), &new);
    assert!(preview.rows < 100);
    assert!(!preview.omitted_changes);
    assert_eq!(preview.gaps.len(), 3);
    let gap = &preview.gaps[1];
    let (patch, rows, title) = gap.page(&old, 2).unwrap();
    assert_eq!(rows, 16);
    assert_eq!(title, "Unchanged lines 65–80");
    assert!(patch.contains("@@ -65,16 +66,16 @@\n line 65\r\n"));
    assert!(patch.ends_with(" line 80\r\n"));
    assert!(gap.page(&old, gap.pages()).is_none());
    assert_eq!(apply(&old, &preview.patch), new);
}

#[test]
fn labels_endings_and_preserves_lone_carriage_returns_and_bom() {
    let old = "\u{feff}one\r\ntwo\r\nlast\r";
    let new = "one\ntwo\r\nlast";
    let result = prepare("endings.txt", Some(old), new);
    assert_eq!(
        result.endings.as_deref(),
        Some("Line endings · CRLF, no final newline → LF, no final newline")
    );
    assert_eq!(
        result.special_text,
        Some("Changed lines contain a byte order mark and a lone carriage return")
    );
    assert_eq!(apply(old, &result.patch), new);
}

#[test]
fn unified_patches_use_full_paths_and_treat_header_text_as_source() {
    let path = "src/dir [code]/日本\tline\nname.rs";
    let old = " --- prefix\n--- previous\r\n";
    let new = " --- prefix\n+++ current\r";
    let patch = prepare(path, Some(old), new).patch;
    assert!(patch.contains(
        "--- \"a/src/dir [code]/\\346\\227\\245\\346\\234\\254\\011line\\012name.rs\"\n"
    ));
    assert!(patch.contains(
        "+++ \"b/src/dir [code]/\\346\\227\\245\\346\\234\\254\\011line\\012name.rs\"\n"
    ));
    assert!(patch.contains("---- previous\r\n++++ current\r\n\\ No newline"));
    assert_eq!(apply(old, &patch), new);
    let other = prepare("other.txt", Some("old"), "new").patch;
    assert!(other.contains("--- a/other.txt\n+++ b/other.txt\n"));
    assert_eq!(apply("old", &other), "new");
}

#[test]
fn coarse_alignment_is_flagged_and_still_applies() {
    let old = format!("keep\n{}tail\r", "a\n".repeat(500));
    let new = format!("keep\n{}tail\r", "b\r\n".repeat(500));
    let result = prepare("rewrite.txt", Some(&old), &new);
    assert!(!result.exact);
    assert_eq!(result.total_rows, 1002);
    assert!(result.rows < result.total_rows);
    assert!(result.omitted_changes);
    assert!(result.display_patch.contains("-a\n"));
    assert!(result.display_patch.contains("+b\r\n"));
    assert_eq!(apply(&old, &result.patch), new);
}

#[test]
fn huge_rows_are_clipped_on_character_boundaries_in_preview_only() {
    let line = "界".repeat(1024 * 1024);
    let old = format!("\t{line}\r\n");
    let new = format!("\t{line}🦀");
    let result = prepare("long.txt", Some(&old), &new);
    assert!(result.clipped_lines);
    assert_eq!(result.rows, 2);
    assert!(result.display_patch.len() < 4300);
    assert!(result.display_patch.contains("…\r\n"));
    assert!(result.display_patch.contains("…\n\\ No newline"));
    assert_eq!(apply(&old, &result.patch), new);
}

#[test]
fn generated_line_scripts_and_patches_round_trip_byte_for_byte() {
    let mut random = 0xf159_d10b_u32;
    for _ in 0..5_000 {
        let old = generate(&mut random);
        let new = generate(&mut random);
        let change = lines(&old, &new);
        assert_eq!(
            change
                .iter()
                .filter(|(kind, _)| *kind != '+')
                .map(|(_, line)| *line)
                .collect::<String>(),
            old
        );
        assert_eq!(
            change
                .iter()
                .filter(|(kind, _)| *kind != '-')
                .map(|(_, line)| *line)
                .collect::<String>(),
            new
        );
        assert_eq!(
            change.iter().filter(|(kind, _)| *kind != ' ').count(),
            edit_distance(&old, &new)
        );
        assert_eq!(
            apply(&old, &prepare("test.txt", Some(&old), &new).patch),
            new
        );
    }
}

fn generate(random: &mut u32) -> String {
    const PARTS: [&str; 12] = [
        "x\n",
        "y\n",
        "猫\n",
        "\r\n",
        "\t",
        " ",
        "\r",
        "\n",
        "🦀",
        "\u{feff}",
        "--- text\n",
        "+++ text",
    ];
    fn next(random: &mut u32) -> usize {
        *random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (*random >> 16) as usize
    }

    (0..next(random) % 24)
        .map(|_| PARTS[next(random) % PARTS.len()])
        .collect()
}

fn edit_distance(before: &str, after: &str) -> usize {
    let new: Vec<_> = after.split_inclusive('\n').collect();
    let mut row: Vec<_> = (0..=new.len()).collect();
    for (i, old) in before.split_inclusive('\n').enumerate() {
        let mut previous = std::mem::replace(&mut row[0], i + 1);
        for (j, &new) in new.iter().enumerate() {
            let next = if old == new {
                previous
            } else {
                row[j].min(row[j + 1]) + 1
            };
            previous = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[new.len()]
}

// A small independent unified-patch reader. It validates both coordinates
// and counts, consumes the matching old bytes and copies omitted context.
fn apply(before: &str, patch: &str) -> String {
    let original: Vec<_> = before.split_inclusive('\n').collect();
    let mut output = String::new();
    let (mut old, mut new) = (0, 0);
    let mut records = patch.split_inclusive('\n').peekable();
    while let Some(record) = records.next() {
        if !record.starts_with("@@ ") {
            assert!(
                ["diff --git ", "--- ", "+++ ", "new file mode "]
                    .iter()
                    .any(|prefix| record.starts_with(prefix)),
                "{record:?}"
            );
            continue;
        }
        let (old_start, old_count, new_start, new_count) = parse_range(record);
        assert!(old_start >= old);
        output.extend(original[old..old_start].iter().copied());
        new += old_start - old;
        old = old_start;
        assert_eq!(new, new_start);
        while old != old_start + old_count || new != new_start + new_count {
            let text = records.next().unwrap();
            let (marker, mut text) = text.split_at(1);
            if records
                .next_if_eq(&"\\ No newline at end of file\n")
                .is_some()
            {
                text = text.strip_suffix('\n').unwrap();
            }
            assert!(matches!(marker, " " | "-" | "+"));
            if marker != "+" {
                assert_eq!(original[old], text);
                old += 1;
            }
            if marker != "-" {
                output.push_str(text);
                new += 1;
            }
        }
    }
    output.extend(original[old..].iter().copied());
    output
}

fn parse_range(record: &str) -> (usize, usize, usize, usize) {
    assert!(record.ends_with(" @@\n"));
    let mut ranges = record.split_whitespace().skip(1);
    let mut range = |sign| {
        let (start, count) = ranges
            .next()
            .unwrap()
            .strip_prefix(sign)
            .unwrap()
            .split_once(',')
            .unwrap();
        let count: usize = count.parse().unwrap();
        let offset = start.parse::<usize>().unwrap() - usize::from(count > 0);
        (offset, count)
    };
    let (old, removed) = range('-');
    let (new, added) = range('+');
    (old, removed, new, added)
}
