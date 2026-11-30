use serde::Deserialize;

use crate::ProbeFailure;

pub(crate) fn decode<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, ProbeFailure> {
    if bytes.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return Err(ProbeFailure::UnrecognizedOutput);
    }
    serde_json::from_slice(bytes).map_err(|_| ProbeFailure::UnrecognizedOutput)
}
