#!/usr/bin/env bash
# Regenerate flecs_ecs_sys/src/bindings{,_release}.rs from flecs.h + flecs_rust.h.
# Uses the same addon feature set as upstream's checked-in bindings.
# Runs inside the flake's dev shell (libclang + libc headers); run from anywhere.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -z "${IN_NIX_SHELL:-}" ]; then
  exec nix develop "$PWD" --command "$0" "$@"
fi
FEAT="regenerate_binding,flecs_base,flecs_script,flecs_script_async,flecs_script_math,flecs_script_platform,flecs_script_input,flecs_script_shell,flecs_stats,flecs_metrics,flecs_alerts,flecs_meta,flecs_units,flecs_json,flecs_doc,flecs_log,flecs_app,flecs_http,flecs_rest"
cargo build -p flecs_ecs_sys --features "$FEAT"
