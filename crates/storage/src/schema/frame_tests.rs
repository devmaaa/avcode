use std::io::{self, Read as _};

use avcode_events::{ReplayPage, Seq, ThreadEvent, ThreadId};
use rusqlite::{params, types::Value};

use crate::Store;

pub(super) fn frame(json: &str) -> Vec<u8> {
    let mut compressor = zstd::bulk::Compressor::new(1).unwrap();
    compressor.include_checksum(true).unwrap();
    compressor.compress(json.as_bytes()).unwrap()
}

fn chunk(text: &str) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}

fn compressed(text: &str) -> (Vec<u8>, i64) {
    let json = serde_json::to_string(&chunk(text)).unwrap();
    (frame(&json), json.len() as i64)
}

fn bomb(bytes: u64) -> Vec<u8> {
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), 1).unwrap();
    encoder.set_pledged_src_size(Some(bytes)).unwrap();
    io::copy(&mut io::repeat(b' ').take(bytes), &mut encoder).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn s2_tampered_frames_cost_only_their_row() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path().join("threads.sqlite")).unwrap();
    let connection = &store.connection;
    connection
        .execute(
            "INSERT INTO threads (id, title, driver_json, created_at_ms, updated_at_ms)
         VALUES ('root', 'T', '{\"driver\":\"scripted\",\"script\":\"tour\"}', 1, 1)",
            [],
        )
        .unwrap();
    let cases = frame_cases();
    for (index, (_, body, codec, bytes, _)) in cases.iter().enumerate() {
        connection
            .execute(
                "INSERT INTO thread_log (thread_id, seq, time_ms, event_json, codec, decoded_bytes)
             VALUES ('root', ?1, ?2, ?3, ?4, ?5)",
                params![index as i64 + 1, 100 - index as i64, body, codec, bytes],
            )
            .unwrap();
    }
    let seq = Seq(cases.len() as u64 + 1);
    connection
        .execute(
            "INSERT INTO thread_log (thread_id, seq, time_ms, event_json)
         VALUES ('root', ?1, 10, '{\"type\":\"message_chunk\",\"text\":\"after\"}')",
            [seq.0 as i64],
        )
        .unwrap();
    let root = ThreadId::new("root");
    let page = store
        .read_page(
            &root,
            None,
            ReplayPage {
                before: None,
                limit: 32,
                forward: true,
            },
        )
        .unwrap()
        .entries;
    let after = store.read_after(&root, None).unwrap();
    assert_eq!(page, after);
    for (index, (name, _, _, _, event)) in cases.into_iter().enumerate() {
        let expected = &after[index];
        assert_eq!(expected.seq, Seq(index as u64 + 1), "{name}");
        assert_eq!(expected.time_ms, 100 - index as u64, "{name}");
        assert_eq!(expected.event, event, "{name}");
        assert_eq!(
            store
                .read_permission_entry(&root, expected.seq)
                .unwrap()
                .as_ref(),
            Some(expected),
            "{name}"
        );
    }
    assert_eq!(after.last().unwrap().seq, seq);
    assert_eq!(after.last().unwrap().event, chunk("after"));
}

type FrameCase = (&'static str, Value, i64, Option<i64>, ThreadEvent);

fn frame_cases() -> [FrameCase; 16] {
    use io::Write as _;
    let text = "abc ".repeat(100);
    let other = "xyz ".repeat(120);
    let (good, bytes) = compressed(&text);
    let (other_frame, other_bytes) = compressed(&other);
    let big = 200 << 20;
    let bomb = bomb(big);
    let json = serde_json::to_string(&chunk(&text)).unwrap();
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), 1).unwrap();
    encoder.include_contentsize(false).unwrap();
    encoder.write_all(json.as_bytes()).unwrap();
    let no_size = encoder.finish().unwrap();

    let damaged =
        |name, body, codec, size| (name, body, codec, size, ThreadEvent::LogEntryUnreadable);
    [
        ("good", good.clone().into(), 1, Some(bytes), chunk(&text)),
        damaged("text marked compressed", json.into(), 1, Some(bytes + 100)),
        damaged("frame marked raw", good.clone().into(), 0, None),
        damaged("size too small", good.clone().into(), 1, Some(bytes - 1)),
        damaged("size too large", good.clone().into(), 1, Some(bytes + 1)),
        damaged(
            "truncated",
            good[..good.len() - 5].to_vec().into(),
            1,
            Some(bytes),
        ),
        damaged(
            "trailing bytes",
            [good.as_slice(), b"\0\0"].concat().into(),
            1,
            Some(bytes),
        ),
        damaged(
            "two frames",
            [good.as_slice(), &good].concat().into(),
            1,
            Some(bytes * 2),
        ),
        damaged(
            "bomb declared honestly",
            bomb.clone().into(),
            1,
            Some(big as i64),
        ),
        damaged("bomb declared small", bomb.into(), 1, Some(1_000)),
        damaged("frame without size", no_size.into(), 1, Some(bytes)),
        (
            "other row frame",
            other_frame.into(),
            1,
            Some(other_bytes),
            chunk(&other),
        ),
        damaged("zero size", good.clone().into(), 1, Some(0)),
        damaged("negative size", good.clone().into(), 1, Some(-5)),
        damaged("unknown codec", good.clone().into(), 2, Some(bytes)),
        damaged("null size", good.into(), 1, None),
    ]
}
