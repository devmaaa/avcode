//! Version floors for the supported harness protocols.

/// T3 Code's Claude background Monitor and queued-wake captures report
/// Claude Code 2.1.281 and echo the offered prompt UUID as command_uuid.
/// avcode replays its captured 2.1.332 read session after a matching start.
/// A capture proving the echo on an earlier release could lower this floor.
pub(crate) const MIN_CLAUDE_VERSION: &str = "2.1.281";

/// Oldest Codex release checked for echoing the supplied rootTurnId.
pub(crate) const MIN_CODEX_VERSION: &str = "0.171.0";

/// First Antigravity release that offers the account's models to ACP clients
/// without requiring a special client identity.
pub(crate) const MIN_ANTIGRAVITY_VERSION: &str = "1.5.1";

pub(crate) fn supported(version: &str, minimum: &str) -> Option<bool> {
    let (release, prerelease) = version_parts(version)?;
    let minimum = release_parts(minimum)?;
    Some(release > minimum || (release == minimum && !prerelease))
}

pub(crate) fn supported_codex(version: &str) -> Option<bool> {
    let version = version.strip_prefix('v').unwrap_or(version);
    if !avcode_discovery::valid_version(version) {
        return None;
    }
    supported(version, MIN_CODEX_VERSION)
}

pub(crate) fn codex_floor_prerelease(version: &str) -> bool {
    version_parts(version).is_some_and(|(release, prerelease)| {
        prerelease && Some(release) == release_parts(MIN_CODEX_VERSION)
    })
}

fn version_parts(version: &str) -> Option<([u64; 3], bool)> {
    let version = version
        .split_once('+')
        .map_or(version, |(release, _)| release);
    let (release, prerelease) = version
        .split_once('-')
        .map_or((version, false), |(release, _)| (release, true));
    Some((release_parts(release)?, prerelease))
}

fn release_parts(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.');
    let numbers = [
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ];
    parts.next().is_none().then_some(numbers)
}

#[cfg(test)]
pub(crate) const CODEX_VERSIONS: [(&str, Option<bool>); 6] = [
    ("0.171.0-alpha.13.2", Some(false)),
    ("0.171.0", Some(true)),
    ("0.172.0-alpha.1", Some(true)),
    ("0.172.0-alpha.1+build.2", Some(true)),
    ("0.170.9", Some(false)),
    ("0.172.0+", None),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_version_floor_accepts_later_builds_and_rejects_the_floor_prerelease() {
        for (version, expected) in CODEX_VERSIONS {
            assert_eq!(supported_codex(version), expected, "{version}");
            assert_eq!(
                codex_floor_prerelease(version),
                version == "0.171.0-alpha.13.2"
            );
        }
    }
}
