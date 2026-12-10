# Flecs 4.2 fork of Flecs-Rust

Base: `Indra-db/Flecs-Rust@bf956db9` (Flecs core `6e4cd338a`), upgraded to Flecs **v4.2.0**.
Maintained until upstream Flecs-Rust ships 4.2 support.

The Rust API keeps its 4.1 shape. Where Flecs 4.2 removed a core feature the
binding depends on, the fork restores it in the C core behind `[flecs-rust]`
markers (`grep -n "flecs-rust" flecs_ecs_sys/src/flecs*.{c,h}`), instead of
moving the Rust API to the C++ 4.2 style (`it.stage()`, `entity.mut(stage)`).

## C core (`flecs_ecs_sys/src/flecs.c`, `flecs.h`, `flecs_rust.{c,h}`)

- **Rebased Flecs-Rust patch** (`ecs_get_ptr_t`, `FLECS_MUT_ALIAS_LOCKS`, `flecs_record_get_id`,
  `on_replace` `prev_table` / `it.other_table`) onto v4.2.0. `flecs_record_get_id` follows 4.2's
  inherited-component lookup. Dropped hunks fixed upstream (destructive move without `move_ctor`,
  `ecs_entity_init` `.set`).
- **World defer mode** (removed from the 4.2 core). `ecs_stage_t::rust_defer` + `flecs_is_deferred()`,
  used at every point where 4.2 decides between queueing and executing (formerly
  `ecs_is_stage(world)`). The world queues on stage 0 while:
  - the binding defers it (`ecs_rust_defer_begin/end/suspend/resume`, Rust `World::defer*`);
  - it is readonly (4.1 behavior; single-threaded only, asserts otherwise);
  - a **binding callback** runs (`flecs_rust_cb_begin/end` around hooks, observers and systems whose
    `callback_ctx`/`run_ctx` is set). C core callbacks are unaffected.

  The outermost `defer_end` flushes only at top level: inside an operation, system run, emit or
  readonly frame the enclosing scope flushes, as in 4.1. `flecs_suspend_readonly` saves/clears the
  depth so component registration and naming run immediately.
- **`with` id** (removed from the 4.2 core): `ecs_stage_t::rust_with`, applied to new entities in
  `ecs_entity_init`; `ecs_rust_set_with/get_with`.
- **`ecs_rust_iter_world(it)`**: the world handle callbacks get, with 4.1 semantics (the stage inside
  an operation/system/frame, else the actual world).
- `ecs_rust_set` leaves the command scope open; `set_helper` closes it after writing the value
  (same fix as 4.2 C++ `write_component`).
- `flecs_record_get_id` / `flecs_record_get_mut_id` accept a stage.

## Build
- `build.rs` enables the features 4.2 moved to addons (`FLECS_PREFAB`, `FLECS_CACHED_QUERIES`,
  `FLECS_QUERY_PLANS`, `FLECS_ENTITY_RANGES`, `FLECS_FRAME`, `FLECS_CONSTRAINT_TRAITS`, `FLECS_MULTI_WORLD`).
- Regenerate bindings after any C header change: `nix develop <shell> -c scripts/regen-bindings.sh`.

## Rust API changes (follow upstream 4.2)
- Builtin entity ids renumbered in 4.2: `c_types.rs` synced; `flecs_ids.rs` tests guard it.
- `flecs::Override` -> `flecs::Copy` (deprecated type alias kept); `OnInstantiatePolicy::Copy`;
  the derive accepts `(OnInstantiate, Override)` and `(OnInstantiate, Copy)`.
- Removed with the core feature: `SlotOf`, `EntityView::slot_of/slot` (use `Parent` storage +
  `inst.target(prefab_child)`), `DefaultChildComponent`, `TableIter::to_str`.
- Explicit stages queue until merged (`refs_from_stage` merges).
- New shims in `flecs_ecs_sys`: `ecs_record_find`, `flecs_components_get_any`, `iter_world`.

## Status
`cargo test -p flecs_ecs`: all suites pass (2300 integration, 327 doctests) except `compile_fail`,
whose four `*_not_send` stderr snapshots also mismatch on the unmodified base (rustc drift).
