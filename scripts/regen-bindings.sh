#!/usr/bin/env bash
# Regenerate flecs_ecs_sys/src/bindings{,_release}.rs from flecs.h + flecs_rust.h.
# Uses the same addon feature set as upstream's checked-in bindings.
# Needs nix (libclang + libc headers); run from anywhere.
set -euo pipefail
cd "$(dirname "$0")/.."
LC=$(nix eval --raw nixpkgs#llvmPackages.libclang.lib)
STDENV_CC=$(nix eval --raw nixpkgs#stdenv.cc)
nix build --no-link nixpkgs#llvmPackages.libclang.lib nixpkgs#stdenv.cc
RES=$(ls -d "$LC"/lib/clang/*/include | head -1)
export LIBCLANG_PATH="$LC/lib"
export BINDGEN_EXTRA_CLANG_ARGS="$(cat "$STDENV_CC/nix-support/libc-cflags") -isystem $RES"
FEAT="regenerate_binding,flecs_base,flecs_script,flecs_stats,flecs_metrics,flecs_alerts,flecs_meta,flecs_units,flecs_json,flecs_doc,flecs_log,flecs_app,flecs_http,flecs_rest"
cargo build -p flecs_ecs_sys --features "$FEAT"
