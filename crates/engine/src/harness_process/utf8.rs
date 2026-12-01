//! A corrupt display string can be recovered without changing protocol identifiers.

use std::str;

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Frame {
    Clean,
    Repaired(Vec<u8>),
    Damaged,
}

pub(super) fn decode(line: &[u8]) -> Frame {
    if str::from_utf8(line).is_ok() {
        return Frame::Clean;
    }
    let Some(bytes) = repair_strings(line) else {
        return Frame::Damaged;
    };
    if serde_json::from_slice::<serde_json::Value>(&bytes).is_err() {
        return Frame::Damaged;
    }
    Frame::Repaired(bytes)
}

fn repair_strings(line: &[u8]) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(line.len());
    let mut cursor = 0;
    let mut display = false;
    while cursor < line.len() {
        let prefix = line[cursor..]
            .iter()
            .position(|&byte| byte == b'"')
            .map_or(line.len(), |offset| cursor + offset);
        let outside = &line[cursor..prefix];
        output.extend_from_slice(str::from_utf8(outside).ok()?.as_bytes());
        if prefix == line.len() {
            break;
        }
        let end = string_end(line, prefix + 1)?;
        let following = line[end..].iter().find(|byte| !byte.is_ascii_whitespace());
        let key = following == Some(&b':');
        let token = &line[prefix..end];
        if !key
            && display
            && outside
                .iter()
                .copied()
                .filter(|byte| !byte.is_ascii_whitespace())
                .eq(*b":")
        {
            output.extend_from_slice(String::from_utf8_lossy(token).as_bytes());
        } else {
            output.extend_from_slice(str::from_utf8(token).ok()?.as_bytes());
        }
        display = key && display_field(token);
        cursor = end;
    }
    Some(output)
}

fn string_end(line: &[u8], mut cursor: usize) -> Option<usize> {
    while let Some(byte) = line.get(cursor) {
        cursor += 1;
        match byte {
            b'"' => return Some(cursor),
            b'\\' => cursor += 1,
            _ => {}
        }
    }
    None
}

fn display_field(token: &[u8]) -> bool {
    // Match decoded keys so escaping a key cannot change its treatment.
    serde_json::from_slice::<String>(token).is_ok_and(|name| {
        matches!(
            name.as_str(),
            "text" | "message" | "delta" | "summary" | "output" | "aggregatedOutput" | "result"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_bad_bytes_in_display_fields_only() {
        for (input, expected) in [
            (
                b"{\"id\":1,\"result\":{\"text\":\"a\xffb\"}}\r".as_slice(),
                r#"{"id":1,"result":{"text":"a�b"}}"#.as_bytes(),
            ),
            (
                b"{\"method\":\"test\",\"params\":{\"\\u0074ext\":\"a\\\"\xff\"}}".as_slice(),
                r#"{"method":"test","params":{"\u0074ext":"a\"�"}}"#.as_bytes(),
            ),
        ] {
            let Frame::Repaired(bytes) = decode(input) else {
                panic!("expected repair");
            };
            assert_eq!(
                str::from_utf8(&bytes).unwrap().trim_end(),
                str::from_utf8(expected).unwrap()
            );
        }
    }

    #[test]
    fn refuses_to_repair_wire_identity_or_json_structure() {
        for input in [
            b"{\"id\":\"a\xffb\",\"id\":\"valid\",\"text\":\"x\xff\"}".as_slice(),
            b"{\"method\":\"tool\xff/start\",\"message\":\"x\xff\"}",
            b"{\"sessionId\":\"a\xffb\",\"toolCallId\":\"a\xffb\"}",
            b"{\"te\xffxt\":\"a\xffb\"}",
            b"{\"text\":\xff}",
            b"{\"text\":\"\\\xff\"}",
            b"\xff{\"text\":\"x\"}",
        ] {
            assert_eq!(decode(input), Frame::Damaged);
        }
    }
}
