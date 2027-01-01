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
