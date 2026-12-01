#!/usr/bin/env bash
# Everything that runs without a desktop, credentials or the network: formatting, lints,
# unit tests and the CLI integration tests. CI runs this; run it before committing.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
