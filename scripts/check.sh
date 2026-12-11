#!/usr/bin/env bash
# Local gate: the Linux CI jobs, on the CI toolchain (rustc RUST_MIN_VER via the flake's
# `msrv` shell). Run before every push.
#   scripts/check.sh            fmt, clippy -D warnings, patch check, tests (debug + release)
#   scripts/check.sh --quick    fmt, clippy, debug tests only
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -z "${IN_NIX_SHELL:-}" ]; then
  exec nix develop "$PWD#msrv" --command "$0" "$@"
fi
step() { printf '\n== %s\n' "$*"; }
step "cargo fmt --check";                 cargo fmt --all --check
step "clippy -D warnings";                cargo clippy --all-targets --workspace -- -D warnings
step "flecs.{c,h} == release + patches";  scripts/update-flecs.sh --check
# compile_fail snapshots need the rust-src component, which nix's rustc lacks; CI runs them.
step "cargo test";                        cargo test --workspace --quiet -- --skip compile_fail
step "script tests with opt-in addons";  cargo test -p flecs_ecs --features flecs_script_math,flecs_script_platform --test flecs --quiet script_
if [ "${1:-}" != "--quick" ]; then
  step "cargo test --release";            cargo test --workspace --release --quiet -- --skip compile_fail
fi
printf '\nOK\n'
