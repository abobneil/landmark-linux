#!/bin/bash
# What has to pass before a change is accepted, and the release build.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -z "${HEADLAND_LIBRARIES:-}" ]; then
    exec tools/debian-13.sh tools/check.sh
fi
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release

# For appcheck: a start with traces as long as the shell leaves them, with room
# for the lines of many starts, so that none of them begins a new file.
mkdir -p -m 700 target/full-trace
awk 'BEGIN { for (n = 1; size < 4100000; n++) {
    line = sprintf("{\"seq\":%d,\"t_ms\":%d,\"event\":\"%s\",\"id\":%d,\"text\":\"Settings, 2 of 4. Up or Down, move.\"}",
        n, n * 400, n % 2 ? "queued" : "finished", (n + 1) / 2)
    size += length(line) + 1
    print line
} }' > target/full-trace/trace
cp target/full-trace/trace target/full-trace/trace.old
