#!/bin/sh
# Every off-screen interface check, each against the same debug build.
# They draw without a window, start no harness and need no display.
# scripts/check.sh does not run them (they need a GPU, which CI lacks):
# run this after any change under crates/app.
set -eu
cd "$(dirname "$0")/.."

cargo build --features snapshots --locked
app="${CARGO_TARGET_DIR:-target}/debug/avcode"

data=$(mktemp -d)
trap 'rm -rf "$data"' EXIT

run() {
    echo "== $*"
    "$app" "$@"
}

run check-shell
run check-shell terminal-scroll
run check-thread-controls
run check-conversation-controls
run check-charts
run check-persistence seed "$data"
run check-persistence reopen "$data"
for checks in engine-event-checks native-checks delegation-checks \
    contract-checks question-checks dock-checks corner-checks \
    permission-review-checks motion-checks tree-checks markdown-stream-checks; do
    run snapshot "$checks"
done
run measure check-work
run measure check-history-window
run measure stress short
echo "All off-screen checks passed."
