//! Bounded parse cache so closed `chart` fences are parsed once and reused on scroll.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::parse::parse;
use super::spec::{ChartError, ChartSpec};
use super::summary::summary_sentence;
use super::table::to_markdown_table;

const MAX_CACHE_ENTRIES: usize = 256;

/// Cached artifacts derived once per closed `chart` fence body.
#[derive(Clone, Debug)]
pub(crate) struct CachedChart {
    pub(crate) spec: ChartSpec,
    pub(crate) summary: String,
    pub(crate) markdown_table: String,
}

/// Cached outcome of parsing a closed `chart` fence body.
pub(crate) type ParseOutcome = Arc<Result<CachedChart, ChartError>>;

#[derive(Default)]
struct ParseCache {
    entries: HashMap<u64, Vec<(String, ParseOutcome)>>,
    count: usize,
}

static CACHE: OnceLock<Mutex<ParseCache>> = OnceLock::new();
static PARSE_COUNT: AtomicU64 = AtomicU64::new(0);

/// Return the cached parse result for `body`, parsing and validating it only on a miss.
pub(crate) fn parse_cached(body: &str) -> ParseOutcome {
    let key = hash_body(body);
    let cache = CACHE.get_or_init(|| Mutex::new(ParseCache::default()));
    if let Ok(guard) = cache.lock()
        && let Some(bucket) = guard.entries.get(&key)
        && let Some((_, outcome)) = bucket.iter().find(|(stored, _)| stored == body)
    {
        return outcome.clone();
    }

    PARSE_COUNT.fetch_add(1, Ordering::Relaxed);
    let outcome: ParseOutcome = Arc::new(parse(body).map(|spec| {
        let summary = summary_sentence(&spec);
        let markdown_table = to_markdown_table(&spec);
        CachedChart {
            spec,
            summary,
            markdown_table,
        }
    }));

    if let Ok(mut guard) = cache.lock() {
        if guard.count >= MAX_CACHE_ENTRIES {
            guard.entries.clear();
            guard.count = 0;
        }
        let bucket = guard.entries.entry(key).or_default();
        if !bucket.iter().any(|(stored, _)| stored == body) {
            bucket.push((body.to_owned(), outcome.clone()));
            guard.count += 1;
        }
    }

    outcome
}

/// Total number of fresh chart parses performed in this process.
#[cfg(feature = "snapshots")]
pub(crate) fn parse_count() -> u64 {
    PARSE_COUNT.load(Ordering::Relaxed)
}

pub(crate) fn hash_body(body: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    body.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_body_is_served_from_the_cache() {
        // Pointer identity proves the second lookup did not parse again; a global
        // counter would race with the other tests running in parallel.
        let body = r#"{"kind":"bar","title":"Cache check","labels":["A","B"],"series":[{"values":[3,7]}]}"#;
        let first = parse_cached(body);
        assert!(first.is_ok());
        for _ in 0..25 {
            assert!(Arc::ptr_eq(&first, &parse_cached(body)));
        }
    }
}
