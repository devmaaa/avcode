use super::{Stream, replies};
use crate::markdown::{literal, mend, shown, source, syntax};

/// Each top-level block of `display`: its kind and the text it draws.
fn blocks(display: &str) -> Vec<(String, String)> {
    let Some(root) = syntax::parse(display) else {
        return vec![("unparsed".into(), display.into())];
    };
    root.children()
        .into_iter()
        .flatten()
        .filter_map(|child| {
            let range = syntax::span(child)?;
            let kind = format!("{child:?}");
            let kind = kind
                .split(['(', ' ', '{'])
                .next()
                .unwrap_or_default()
                .to_owned();
            Some((kind, shown::text(&display[range])))
        })
        .collect()
}

/// Feeds `reply` cut at `cuts` (ascending, ending at its length), checks
/// every state, and returns the most bytes one update parsed per byte of
/// the last block and the chunk.
fn run(reply: &str, cuts: &[usize]) -> Result<(), String> {
    let whole = literal::source(reply).into_owned();
    let expected = blocks(&whole);
    let mut stream = Stream::default();
    let mut settled = String::new();
    let mut tail = String::new();
    for &cut in cuts {
        let text = &reply[..cut];
        let last_before = stream.last();
        let update = stream.update(text);
        for piece in update.settled {
            settled.push_str(&piece.display);
        }
        if !update.keep_tail {
            tail = update.tail.map_or_else(String::new, |piece| piece.display);
        }
        let display = format!("{settled}{tail}");
        if syntax::parse(&display).is_none() {
            return Err(format!("the view could not read the state at {cut}"));
        }
        // A definition can still change earlier text. The off-screen
        // every-split check verifies that change at the final swap.
        if !source::needs_document(reply) {
            let drawn = blocks(&display);
            for (index, block) in drawn.iter().enumerate().take(drawn.len().saturating_sub(1)) {
                if expected.get(index) != Some(block) {
                    return Err(format!(
                        "block {index} above the growing end differs at {cut}: {block:?} vs {:?}",
                        expected.get(index)
                    ));
                }
            }
        }
        let read = update.parsed;
        let bound = (2 * mend::ROUNDS + 5) * (cut - last_before);
        if read > bound {
            return Err(format!(
                "an update at {cut} parsed {read} bytes; the last block and chunk hold {}",
                cut - last_before
            ));
        }
    }
    Ok(())
}

fn boundaries(text: &str) -> Vec<usize> {
    (1..=text.len())
        .filter(|&at| text.is_char_boundary(at))
        .collect()
}

#[test]
fn every_cut_of_the_short_replies_draws_like_the_whole() {
    for reply in replies::SHORT {
        let every = boundaries(reply);
        run(reply, &every).unwrap_or_else(|error| panic!("{reply:?}: {error}"));
        for &cut in &every {
            let cuts = if cut == reply.len() {
                vec![cut]
            } else {
                vec![cut, reply.len()]
            };
            run(reply, &cuts).unwrap_or_else(|error| panic!("{reply:?} cut at {cut}: {error}"));
        }
    }
}

#[test]
fn a_sample_of_cuts_of_a_long_reply_draws_like_the_whole() {
    let reply = replies::long();
    let mut state = 0x2545_f491_u32;
    for _ in 0..6 {
        let mut cuts = Vec::new();
        let mut at = 0;
        while at < reply.len() {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            at = (at + 1 + (state % 64) as usize).min(reply.len());
            while !reply.is_char_boundary(at) {
                at += 1;
            }
            cuts.push(at);
        }
        run(&reply, &cuts).unwrap_or_else(|error| panic!("{error}"));
    }
}

#[test]
fn headings_settle_without_waiting_for_a_neighbour_with_plain_spacing() {
    let mut stream = Stream::default();
    let line = "# Heading &amp;\n\n";
    let text = line.repeat(1_000);
    for count in 1..=1_000 {
        let update = stream.update(&text[..count * line.len()]);
        assert_eq!(update.settled.len(), usize::from(count > 1));
        assert_eq!(
            update.tail.as_ref().map(|tail| tail.kind),
            Some(super::Kind::Heading(1))
        );
        assert!(update.parsed <= line.len() * 5, "parsed {}", update.parsed);
    }
}

#[test]
fn an_open_fence_does_not_keep_parsing_its_prefix() {
    let text = format!("\x60\x60\x60text\n{}", "a".repeat(24 * 1024 - 8));
    let mut stream = Stream::default();
    let total: usize = (48..=text.len())
        .step_by(48)
        .map(|end| stream.update(&text[..end]).parsed)
        .sum();
    assert!(
        total <= 4 * text.len(),
        "parsed {total} bytes for {} input bytes",
        text.len()
    );
}

#[test]
fn long_blocks_fit_the_stream_work_budget() {
    let mut failures = Vec::new();
    for (label, text) in replies::long_blocks() {
        let mut stream = Stream::default();
        let mut parsed = 0;
        let mut input = 0;
        for end in (48..text.len()).step_by(48).chain([text.len()]) {
            let update = stream.update(&text[..end]);
            parsed += update.parsed;
            input += update
                .settled
                .iter()
                .chain(&update.tail)
                .map(|piece| piece.display.len())
                .sum::<usize>();
        }
        if parsed > 5 * text.len() || input > 9 * text.len() {
            failures.push(format!(
                "{label}: {parsed} parser bytes, {input} view bytes, {} source bytes",
                text.len()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_split_ordered_list_keeps_counting_from_the_original_start() {
    let source = format!(
        "7. first\n{}",
        "1. another item to be numbered in order\n".repeat(70)
    );
    let mut stream = Stream::default();
    let mut ordinal = 7;
    for end in (48..source.len()).step_by(48).chain([source.len()]) {
        for piece in stream.update(&source[..end]).settled {
            let root = syntax::parse(&piece.display).expect("a Markdown fragment");
            let Some(markdown::mdast::Node::List(list)) =
                root.children().and_then(|nodes| nodes.first())
            else {
                panic!("fragment lost its ordered list: {:?}", piece.display);
            };
            assert_eq!(list.start, Some(ordinal));
            ordinal += u32::try_from(list.children.len()).unwrap();
        }
    }
    assert!(ordinal > 49, "long list did not settle its completed items");
}
