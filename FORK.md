# Flecs 4.2 fork of Flecs-Rust

Base: `Indra-db/Flecs-Rust@bf956db9` (Flecs core `6e4cd338a`), upgraded to Flecs **v4.2.0**.
Maintained at `wramalho/Flecs-Rust` for good: it is notatree-uo's binding, not a stopgap
until upstream Flecs-Rust ships 4.2 (notatree-uo RFC-0034). It takes Flecs releases and
upstream Flecs-Rust changes into itself.

The Rust API follows Flecs 4.2's model instead of emulating 4.1: **operations on
the world execute immediately; operations on a stage are queued.** Safety comes
from Rust-side borrow guards backed by Flecs table locks, and from C checks this
fork keeps on in release builds, so misuse is a checked error, never UB.

## C core: pristine Flecs + a patch series

`flecs_ecs_sys/src/flecs.{c,h}` are generated, never edited directly:

```
Flecs $(cat flecs_ecs_sys/patches/FLECS_VERSION)  (distr/flecs.{c,h})
  + flecs_ecs_sys/patches/0001-flecs-rust-carried-changes.patch
  + flecs_ecs_sys/patches/0002-native-stage-model.patch
```

- `scripts/update-flecs.sh --check` verifies it (CI job `flecs-patches`).
- `scripts/update-flecs.sh <tag>` moves to another Flecs release; if a patch
  stops applying, fix the sources by hand and run `scripts/update-flecs.sh --refresh`
  (rewrites the last patch). Then `scripts/regen-bindings.sh` and the tests.
- **0001**: upstream Flecs-Rust's own C changes, rebased onto 4.2.0 (`ecs_get_ptr_t`,
  `FLECS_MUT_ALIAS_LOCKS` column locks, `flecs_record_get_id` following 4.2's
  inherited-component lookup, `on_replace` with `prev_table` / `it.other_table`).
  Hunks fixed upstream are dropped (destructive move without `move_ctor`,
  `ecs_entity_init` `.set`).
- **0002**: this fork's changes, each marked `[flecs-rust]`:
  - table lock checks (`flecs_check_unlocked`, `ECS_TABLE_LOCK`) in all builds;
  - modifying the world while it is readonly (in a system) aborts in all builds;
  - `flecs_record_get_id` / `flecs_record_get_mut_id` accept a stage;
  - script futures copy their type info, so resolving or releasing one from another
    thread never reads the world (upstream documents both as threadsafe, but reads
    the world, also after it was freed);
  - a suspended script task keeps the type info of its variables alive, and fails
    instead of resuming when such a type or an entity it is in was deleted;
  - `world->set_value`: a `set()` that adds a component without constructing it
    moves its value into the new storage (table column, sparse or `DontFragment`)
    before `on_add` hooks and `OnAdd` observers run, so they never read
    uninitialized memory. The deferred flush does the same for `EcsCmdEmplace`;
  - the batched deferred flush moves a queued value into a default constructed
    component with `move_dtor` when the type has no `move` hook (Rust types),
    instead of a byte copy that leaked the default value;
  - the component records an iterator finds live with the iterator (`cr_cache`), not
    with the query. Flecs 4.2.0 kept them in the query after they were freed, so a
    query with a variable target could miss the pairs of an entity whose id was
    recycled. Backport from Flecs after 4.2.0: drop it when moving to a release that
    has it.

`flecs_rust.{c,h}` (binding shims, not part of Flecs) are edited directly:
`ecs_record_find`, `flecs_components_get_any`, `iter_world`,
`ecs_rust_script_async_task_count`.

### What `OnAdd` sees when `set()` adds a component

| Type | `on_add` hook and `OnAdd` observers see | Compared to Flecs 4.2 |
| :--- | :--- | :--- |
| implements `Default` | the default value; `set()` then assigns the value | as `set()` in C++ |
| no `Default` | the value passed to `set()` | Flecs leaves it undefined, so any valid value fits |

`set()` default constructs only when an `on_add` hook or an `OnAdd` observer can
see the component; otherwise it moves the value in without constructing. An
`on_add` hook that changes a value without `Default` keeps its change. Use
`OnSet` to react to the value that was set.

## Rust API: the stage model

| Flecs-Rust 0.2 (Flecs 4.1) | This fork (Flecs 4.2) |
| :--- | :--- |
| `world.defer_begin(); …; world.defer_end();` | `world.defer(\|stage\| { … })` |
| `world.defer(\|\| e.set(..))` | `world.defer(\|stage\| { e.mut_current_stage(stage).set(..); })` |
| `world.entity()` inside `defer` | `stage.entity()`; keep it with `world.entity_from_id(id)` |
| `defer_suspend` / `defer_resume` / `is_deferred` / `is_defer_suspended` | removed: use the world for immediate, a stage for queued |
| `world.with(id, \|\| …)`, `e.with(\|\| …)`, `with_first/second/enum*` | removed (gone from Flecs 4.2): add the id explicitly, or `e.scope(\|w\| …)` for `ChildOf` |
| `it.world()` in systems/observers | the iteration's stage: operations through it, and through `it.entity(i)`, are queued until the callback's scope ends |
| `q.each_iter(…)` inside `defer` | `q.iter_stage(stage).each_iter(…)` |

- `world.defer` merges once, when the outermost scope ends (also on panic). The
  stage is a borrow of the closure and cannot escape it. Called on a stage
  (inside a system), `func` gets that stage.
- Borrow guards (`get`, column guards, entity slices) lock the tables they read
  (`StorageLock`). A structural change to a locked table through a captured
  world handle is a `LOCKED_STORAGE` abort instead of a dangling reference;
  route it through the stage instead.

## Script functions

- `world.script_function(name, |(a, b): (f64, f64)| a + b)`: typed functions for scripts.
- `world.script_async_function(name, |(x,): (f64,), promise: ScriptPromise<f64>| …)`:
  functions scripts `await`. The promise is `Send` and may outlive the world; dropping
  it unresolved rejects it, so the awaiting task fails instead of hanging.
- `script.task(entity)` runs a parsed script that uses `await`; `async { … }` blocks are
  resumed by `world.progress()`, or by `world.progress_script_tasks()` without a pipeline.
- `world.script_method::<Vec2, (), f64, _>("length", |p, ()| p.x.hypot(p.y))`: methods on a
  component type, called from scripts as `p.length()`. The type needs `#[flecs(meta)]`
  and `Clone`, because scripts copy const values.
- `world.call_script_function(func, (1.0, 2.0))` and `world.call_script_method(method,
  &mut instance, args)` call functions and methods from Rust. They return `None` when the
  arguments or the return type do not match the function, since Flecs would abort.
- `world.script_async_method::<Vec2, (), f64, _>("length", |p, (), promise| …)`: async
  methods, awaited as `await p.length()`. The instance is only valid during the call.
- `world.call_script_async_function(func, args)` calls an async function from Rust and
  returns a `ScriptFuture`: `status()` (`Pending`, `Resolved(v)`, `Rejected`,
  `Cancelled`), `value()` and `cancel()`. Dropping it releases it.
- Editing scripts while keeping their text: `script.edits()` (on a `ScriptEntityView` or a
  parsed `Script`) records `set`, `set_expr`, `remove` and `delete` per entity, and
  `apply()` returns the new code; `reload` it, and `undo()` goes back. An edit set of a
  managed script stops working (returns `false`/`None`) once the script is reloaded,
  because its edits point into the old code. `entity_source(e)` and
  `world.script_entity_owner(e)` find the statement and the script that declared an
  entity; `code()` and `error()` read the script.
- Manual templates: add `world.script_template_manual()` to a template, and
  `world.script_template_update(instance, template)` instantiates it on demand.
  `world.type_to_script(type)` returns the code that declares a type.
- `promise.reject_with(error_entity, msg)` raises an error scripts can `catch(Error)`.
- Global variables: `script_const_var`, `script_mut_var`, `set_script_mut_var` and the
  getters, for numbers, `bool` and `String`.
- Input (`flecs_script_input`): `emit_script_mouse_event`, `emit_script_keyboard_event`,
  `set_script_focus`, `set_script_input_hooks`; scripts wait with `flecs.script.on`. The
  input and shell modules are imported when a world is created: their component ids are
  global in C, so they must be the same in every world.
- Shell (`flecs_script_shell`): `script_shell_session`, `run_script_shell`. Like in Flecs it
  is in the default features, and the REST addon then serves it too.
- Opt-in, as in Flecs: `flecs_script_math` (`world.import::<ScriptMath>()`) and
  `flecs_script_platform` (`ScriptPlatform`).
- `examples/flecs/script` has the scripts of Flecs 4.2.0; `script_examples_run` runs them.
- A panic in either kind of function is re-raised to the Rust caller after Flecs has
  cleaned up.

Other 4.2 changes, following upstream:

- Builtin entity ids renumbered: `c_types.rs` synced; `flecs_ids.rs` tests guard it.
- `flecs::Override` → `flecs::Copy` (deprecated alias kept); `OnInstantiatePolicy::Copy`;
  the derive accepts `(OnInstantiate, Override)` and `(OnInstantiate, Copy)`.
- Removed with the core feature: `SlotOf`, `EntityView::slot_of/slot` (use `Parent`
  storage + `inst.target(prefab_child)`), `DefaultChildComponent`, `TableIter::to_str`.
- Before pushing: `scripts/check.sh` (the Linux CI jobs on the CI toolchain; `--quick` skips release tests).
- Toolchain: `nix develop` (current Rust, C toolchain, libclang for bindgen) or
  `nix develop .#msrv` (rustc 1.97.1, as CI). `scripts/regen-bindings.sh` enters the
  dev shell itself. Bindings depend on the libclang version (nix's libclang 21 emits
  `*mut` for `const T*` struct fields such as `ecs_query_iter_t::ops`, as upstream's
  committed bindings do), so CI's `bindings-check` regenerates inside the flake too.
- `build.rs` enables the features 4.2 moved to addons (`FLECS_PREFAB`,
  `FLECS_CACHED_QUERIES`, `FLECS_QUERY_PLANS`, `FLECS_ENTITY_RANGES`, `FLECS_FRAME`,
  `FLECS_CONSTRAINT_TRAITS`, `FLECS_MULTI_WORLD`).

## Flecs 4.2 C API without a Rust wrapper

`ecs_insert_w_values` has no wrapper on purpose: it is `ecs_new` followed by
`ecs_set_id` for each value, which copies the values, so `world.entity().set(a).set(b)`
does the same and moves them instead. Global script variables of component types are
only accessible from scripts.

Wrapped in this fork: shell resources (`create_script_shell_resource`,
`read_script_shell_resource`, `running_script_shell_session`), `CachedRef::from_ptr`
(`ecs_ref_from_ptr`, unsafe: the pointer must be the entity's component) and
`world.entity_from_range(range)` (`ecs_new_from_range`). Entity ranges remember their
world, and using one in another world panics, because Flecs only checks it in debug
builds.

## Status and testing

`cargo test --workspace`: all pass (2286 integration, 331 doctests). The
`compile_fail` stderr snapshots include std source snippets that rustc prints
only with the `rust-src` component, which CI installs. A toolchain without it
(nix's rustc) mismatches on exactly those lines; the native branch matches the
snapshots otherwise (checked on 1.97.1). Never bless them without `rust-src`.

The superseded first attempt (4.1 API restored in C) is kept on
`archive/flecs-4.2-emulate-4.1` (local only).
