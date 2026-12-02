use super::{Stream, replies};
use crate::markdown::{literal, mend, shown, syntax};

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
    for &cut in cuts {
        let text = &reply[..cut];
        let last_before = stream.last();
        let update = stream.update(text, true);
        settled.push_str(&update.settle);
        if !whole.starts_with(&settled) {
            return Err(format!("settled text is not final at {cut}: {settled:?}"));
        }
        let display = format!("{settled}{}", update.tail);
        if syntax::parse(&display).is_none() {
            return Err(format!("the view could not read the state at {cut}"));
        }
        let drawn = blocks(&display);
        for (index, block) in drawn.iter().enumerate().take(drawn.len().saturating_sub(1)) {
            if expected.get(index) != Some(block) {
                return Err(format!(
                    "block {index} above the growing end differs at {cut}: {block:?} vs {:?}",
                    expected.get(index)
                ));
            }
        }
        if mend::mend(&update.tail).text != update.tail {
            return Err(format!(
                "the tail at {cut} still has something open: {:?}",
                update.tail
            ));
        }
        let read = update.parsed;
        let bound = (mend::ROUNDS + 1) * (cut - last_before);
        if read > bound {
            return Err(format!(
                "an update at {cut} parsed {read} bytes; the last block and chunk hold {}",
                cut - last_before
            ));
        }
    }
    let update = stream.update(reply, false);
    settled.push_str(&update.settle);
    if settled != whole || !update.tail.is_empty() {
        return Err(format!(
            "the ended reply differs from the whole: {settled:?}"
        ));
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
fn finished_blocks_settle_only_where_their_spacing_does_not_change() {
    let mut stream = Stream::default();
    let reply = "First.\n\nSecond.\n\n## Heading\n\nThird";
    let update = stream.update(reply, true);
    assert_eq!(update.settle, "First.\n\n");
    assert_eq!(update.tail, "Second.\n\n## Heading\n\nThird");
    let reply = format!("{reply}.\n\nFourth");
    // Fourth is a paragraph still growing; it may yet become a heading.
    let update = stream.update(&reply, true);
    assert_eq!(update.settle, "");
    assert_eq!(update.tail, "Second.\n\n## Heading\n\nThird.\n\nFourth");
    // Fourth is finished; a lone marker might still be a rule, so it stays.
    let update = stream.update(&format!("{reply}.\n\n-"), true);
    assert_eq!(update.settle, "Second.\n\n## Heading\n\nThird.\n\n");
    assert_eq!(update.tail, "Fourth.\n\n");
    let update = stream.update(&format!("{reply}.\n\n- item"), true);
    assert_eq!(update.settle, "Fourth.\n\n");
    assert_eq!(update.tail, "- item");
}
