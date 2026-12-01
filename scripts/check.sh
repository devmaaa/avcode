#!/bin/sh
# Everything CI checks, in the same order. Run it before pushing.
set -eu
cd "$(dirname "$0")/.."

cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

# A file under src/ holds one idea (docs/engineering.md). Past this many lines
# it holds several and must be split.
limit=600
too_long=$(find crates -path '*/src/*' -name '*.rs' -exec wc -l {} + |
    awk -v limit="$limit" '$2 != "total" && $1 > limit { print "  " $2 ": " $1 " lines" }')
if [ -n "$too_long" ]; then
    echo "Source files over $limit lines:" >&2
    echo "$too_long" >&2
    exit 1
fi
