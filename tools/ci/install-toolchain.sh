#!/usr/bin/env bash
set -euo pipefail

toolchain=$(sed -n 's/^rust-version = "\([^"]*\)"$/\1/p' Cargo.toml)
rustup toolchain install "${toolchain:?Cargo.toml has no rust-version}" --profile minimal
echo "RUSTUP_TOOLCHAIN=$toolchain" >> "$GITHUB_ENV"
