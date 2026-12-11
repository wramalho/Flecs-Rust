#![allow(clippy::float_cmp)] // exact values (3.0) are representable; matches other test files
#![allow(dead_code)]
use crate::common_test::*;

use alloc::rc::Rc;
use core::cell::{Cell, RefCell};
use core::time::Duration;
use flecs_ecs::sys;
use std::sync::mpsc;

#[derive(Component, Clone)]
struct Position {
    x: f64,
}

const AWAIT_INTO_POSITION: &str = "const v = await fetch(1.5)\ne { Position: {x: $v} }";

/// Async blocks can't contain entity statements, so this reports `v` by calling `done`.
const ASYNC_BLOCK: &str = "async {\n const v = await fetch(1.5)\n const r = await done($v)\n}";

/// Registers `done(x)`, which stores `x` in the returned cell.
fn done_into_cell(world: &World) -> Rc<Cell<f64>> {
    let cell = Rc::new(Cell::new(0.0));
    let c = cell.clone();
    world.script_async_function("done", move |(x,): (f64,), p: ScriptPromise<f64>| {
        c.set(x);
        p.resolve(x);
    });
    cell
}

fn world() -> World {
    let world = World::new();
    world.component::<Position>().member(f64::id(), "x");
    world
}

fn parse<'a>(world: &'a World, code: &str) -> Script<'a> {
    Script::parse(world, "test", code, None).expect("script should parse")
}

#[track_caller]
fn assert_e_x(world: &World, x: f64) {
    let e = world.try_lookup("e").expect("script should create `e`");
    e.get::<&Position>(|p| assert_eq!(p.x, x));
}

/// Registers `fetch(x)`, which parks its promise in the returned slot.
fn fetch_into_slot(world: &World) -> Rc<RefCell<Option<ScriptPromise<f64>>>> {
    let slot = Rc::new(RefCell::new(None));
    let s = slot.clone();
    world.script_async_function("fetch", move |(_x,): (f64,), p: ScriptPromise<f64>| {
        *s.borrow_mut() = Some(p);
    });
    slot
}

#[track_caller]
fn assert_error(status: &ScriptTaskStatus, contains: &str) {
    match status {
        ScriptTaskStatus::Error(msg) => assert!(msg.contains(contains), "{msg}"),
        other => panic!("expected an error containing {contains:?}, got {other:?}"),
    }
}

#[test]
fn async_function_resolved_inside_callback() {
    let world = world();
    world.script_async_function("fetch", |(x,): (f64,), p: ScriptPromise<f64>| {
        assert!(!p.is_cancelled());
        assert!(p.resolve(x * 2.0));
    });
    let script = parse(&world, AWAIT_INTO_POSITION);
    let mut task = script.task(None).unwrap();
    assert!(world.try_lookup("e").is_none(), "runs only when resumed");
    assert_eq!(task.resume(), ScriptTaskStatus::Done);
    assert_e_x(&world, 3.0);
    // Resuming a finished task is a no-op.
    assert_eq!(task.resume(), ScriptTaskStatus::Done);
}

#[test]
fn async_function_resolved_from_other_thread() {
    let world = world();
    let (tx, rx) = mpsc::channel::<(f64, ScriptPromise<f64>)>();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    world.script_async_function("fetch", move |(x,): (f64,), p: ScriptPromise<f64>| {
        tx.send((x, p)).unwrap();
    });
    let worker = std::thread::spawn(move || {
        let (x, promise) = rx.recv().unwrap();
        go_rx.recv().unwrap();
        assert!(promise.resolve(x * 2.0));
    });

    let script = parse(&world, AWAIT_INTO_POSITION);
    let mut task = script.task(None).unwrap();
    assert_eq!(task.resume(), ScriptTaskStatus::Pending);
    assert!(!task.is_ready());
    assert_eq!(task.resume(), ScriptTaskStatus::Pending);

    go_tx.send(()).unwrap();
    for _ in 0..1000 {
        if task.is_ready() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(task.is_ready());
    assert_eq!(task.resume(), ScriptTaskStatus::Done);
    assert_e_x(&world, 3.0);
    worker.join().unwrap();
}

#[test]
fn async_function_rejected() {
    let world = world();
    world.script_async_function("fetch", |_: (f64,), p: ScriptPromise<f64>| {
        assert!(p.reject("nope %s")); // not interpreted as a format string
    });
    let script = parse(&world, AWAIT_INTO_POSITION);
    let mut task = script.task(None).unwrap();
    assert_error(&task.resume(), "nope %s");
    assert!(world.try_lookup("e").is_none());
}

#[test]
fn async_promise_dropped_rejects() {
    let world = world();
    world.script_async_function("fetch", |_: (f64,), p: ScriptPromise<f64>| drop(p));
    let script = parse(&world, AWAIT_INTO_POSITION);
    let mut task = script.task(None).unwrap();
    assert_error(&task.resume(), "dropped without a result");
}

#[test]
fn async_task_cancel_marks_promise_cancelled() {
    let world = world();
    let slot = fetch_into_slot(&world);
    let script = parse(&world, AWAIT_INTO_POSITION);
    let mut task = script.task(None).unwrap();
    assert_eq!(task.resume(), ScriptTaskStatus::Pending);
    let promise = slot.borrow_mut().take().unwrap();
    assert!(!promise.is_cancelled());
    task.cancel();
    assert!(promise.is_cancelled());
    assert!(!promise.resolve(1.0));
    assert_eq!(task.resume(), ScriptTaskStatus::Cancelled);
}

#[test]
fn async_task_cancelled_when_entity_deleted() {
    let world = world();
    let slot = fetch_into_slot(&world);
    let script = parse(&world, AWAIT_INTO_POSITION);
    let owner = world.entity();
    let mut task = script.task(Some(owner.id())).unwrap();
    assert_eq!(task.resume(), ScriptTaskStatus::Pending);
    owner.destruct();
    assert!(slot.borrow().as_ref().unwrap().is_cancelled());
    assert_eq!(task.resume(), ScriptTaskStatus::Cancelled);
}

#[test]
fn async_promise_outlives_world() {
    let promise = {
        let world = world();
        let slot = fetch_into_slot(&world);
        let script = parse(&world, AWAIT_INTO_POSITION);
        let mut task = script.task(None).unwrap();
        assert_eq!(task.resume(), ScriptTaskStatus::Pending);
        slot.borrow_mut().take().unwrap()
    };
    assert!(promise.is_cancelled());
    assert!(!promise.resolve(1.0));
}

/// A worker thread can be preempted inside `ScriptPromise::resolve`, between
/// resolving and releasing the future, until after the world is gone.
#[test]
fn async_resolved_future_released_after_world() {
    let future = {
        let world = world();
        let fetch = world.script_async_function("fetch", |(x,): (f64,), p: ScriptPromise<f64>| {
            assert!(p.resolve(x * 2.0));
        });
        let mut x = 1.5f64;
        let arg = sys::ecs_value_t {
            type_: *flecs::meta::F64,
            ptr: (&raw mut x).cast(),
        };
        // SAFETY: valid world and function, and one argument of the declared type.
        unsafe { sys::ecs_async_function_call(world.ptr_mut(), *fetch.id(), 1, &arg) }
    };
    // SAFETY: the call above returned a future retained on behalf of the caller,
    // resolved with an `f64`. It is released once.
    unsafe {
        let value = sys::ecs_script_future_get_value(future);
        assert_eq!(*(*value).ptr.cast::<f64>(), 3.0);
        sys::ecs_script_future_release(future);
    }
}

#[test]
fn async_leaked_task_keeps_script_alive() {
    let world = world();
    let slot = fetch_into_slot(&world);
    let script = parse(&world, AWAIT_INTO_POSITION);
    let mut task = script.task(None).unwrap();
    assert_eq!(task.resume(), ScriptTaskStatus::Pending);
    core::mem::forget(task);
    drop(script);
    assert!(slot.borrow_mut().take().unwrap().resolve(1.0));
}

#[test]
#[should_panic(expected = "boom")]
fn async_function_panic_propagates() {
    let world = world();
    world.script_async_function("fetch", |_: (f64,), _p: ScriptPromise<f64>| panic!("boom"));
    let script = parse(&world, AWAIT_INTO_POSITION);
    let mut task = script.task(None).unwrap();
    let _ = task.resume();
}

#[test]
fn async_function_panic_rejects_and_leaves_scripts_usable() {
    let world = world();
    world.script_async_function("fetch", |_: (f64,), _p: ScriptPromise<f64>| panic!("boom"));
    let script = parse(&world, AWAIT_INTO_POSITION);
    let mut task = script.task(None).unwrap();
    let panic = std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| task.resume()));
    assert!(panic.is_err());
    assert!(matches!(task.resume(), ScriptTaskStatus::Error(_)));
    assert!(world.run_code("ok", "e { Position: {x: 3} }"));
    assert!(!world.run_code("bad", "broken {"));
    assert_e_x(&world, 3.0);
}

#[test]
fn async_block_progressed_by_world() {
    let world = world();
    let slot = fetch_into_slot(&world);
    let done = done_into_cell(&world);
    let _script = world.script().build_from_code(ASYNC_BLOCK);
    assert_eq!(world.progress_script_tasks(), 1, "starts, then awaits");
    assert_eq!(world.progress_script_tasks(), 0, "not ready");
    assert!(slot.borrow_mut().take().unwrap().resolve(3.0));
    assert_eq!(world.progress_script_tasks(), 1);
    assert_eq!(done.get(), 3.0);
    assert_eq!(world.progress_script_tasks(), 0, "completed and freed");
}

#[test]
fn async_block_progressed_by_pipeline() {
    let world = world();
    let slot = fetch_into_slot(&world);
    let done = done_into_cell(&world);
    let _script = world.script().build_from_code(ASYNC_BLOCK);
    world.progress();
    assert!(slot.borrow_mut().take().unwrap().resolve(3.0));
    assert_eq!(done.get(), 0.0);
    world.progress();
    assert_eq!(done.get(), 3.0);
}

#[test]
fn async_block_panic_propagates_through_progress() {
    let world = world();
    world.script_async_function("fetch", |_: (f64,), _p: ScriptPromise<f64>| panic!("boom"));
    let _done = done_into_cell(&world);
    let _script = world.script().build_from_code(ASYNC_BLOCK);
    let result = std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| world.progress()));
    let payload = result.expect_err("the panic should reach the caller of progress");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"boom"));
    // Like after a panic in any system, the frame was not finished: don't run `ecs_fini`.
    core::mem::forget(world);
}

#[test]
fn async_task_entity_must_be_alive_and_not_on_a_stage() {
    let world = world();
    let _slot = fetch_into_slot(&world);
    let dead = world.entity();
    let dead_id = dead.id();
    dead.destruct();
    let owner = world.entity().id();
    let script = parse(&world, AWAIT_INTO_POSITION);
    assert!(script.task(Some(dead_id)).is_none());
    assert!(script.task(Some(owner)).is_some());
    world.defer(|stage| {
        let script = Script::parse(stage, "test", AWAIT_INTO_POSITION, None).unwrap();
        assert!(script.task(Some(owner)).is_none());
    });
}

#[test]
fn async_task_fails_when_scope_entity_deleted() {
    let world = world();
    let slot = fetch_into_slot(&world);
    let script = parse(
        &world,
        "e {\n const v = await fetch(1.5)\n Position: {x: $v}\n}",
    );
    let mut task = script.task(None).unwrap();
    assert_eq!(task.resume(), ScriptTaskStatus::Pending);
    world.lookup("e").destruct();
    assert!(slot.borrow_mut().take().unwrap().resolve(3.0));
    assert_error(&task.resume(), "an entity it is in was deleted");
}

#[test]
fn async_task_fails_when_variable_type_deleted() {
    let world = world();
    let slot = fetch_into_slot(&world);
    world
        .component_untyped_named("Foo")
        .member(flecs::meta::String, "name");
    let code = "const p: Foo = {\"a name\"}\nconst v = await fetch(1.5)\ne { Position: {x: $v} }";
    let script = parse(&world, code);

    let mut task = script.task(None).unwrap();
    assert_eq!(task.resume(), ScriptTaskStatus::Pending);
    let promise = slot.borrow_mut().take().unwrap();
    let mut dropped = script.task(None).unwrap();
    assert_eq!(dropped.resume(), ScriptTaskStatus::Pending);

    world.lookup("Foo").destruct();
    drop(dropped);
    assert!(promise.resolve(3.0));
    assert_error(&task.resume(), "type of a variable was deleted");
}

#[test]
fn async_task_interrupted_by_observer_panic() {
    let world = world();
    world.script_async_function("fetch", |(x,): (f64,), p: ScriptPromise<f64>| {
        p.resolve(x);
    });
    world
        .observer::<flecs::OnSet, &Position>()
        .each(|_| panic!("observer"));
    let script = parse(&world, AWAIT_INTO_POSITION);
    let mut task = script.task(None).unwrap();
    let panic = std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| task.resume()));
    assert!(panic.is_err());
    assert_error(&task.resume(), "interrupted by a panic");
    drop(task);
    drop(script);
    // The observer panic unwound through Flecs: don't run `ecs_fini`.
    core::mem::forget(world);
}

#[test]
#[should_panic(expected = "can't be called on a stage")]
fn async_progress_tasks_in_system_panics() {
    let world = world();
    world.defer(|stage| {
        stage.progress_script_tasks();
    });
}

#[test]
fn async_promise_rejected_with_error_entity() {
    let world = world();
    let lost = world.entity_named("ConnectionLost");
    world.entity_named("OtherError");
    let id = lost.id();
    world.script_async_function("fetch", move |_: (f64,), p: ScriptPromise<f64>| {
        assert!(p.reject_with(id, "offline"));
    });
    let done = done_into_cell(&world);
    let script = parse(
        &world,
        "try {\n await fetch(1)\n} catch(OtherError) {\n await done(1)\n} catch(ConnectionLost) {\n await done(2)\n}",
    );
    let mut task = script.task(None).unwrap();
    assert_eq!(task.resume(), ScriptTaskStatus::Done);
    assert_eq!(done.get(), 2.0);

    // An uncaught error reports the entity, also when it no longer exists.
    let script = parse(&world, AWAIT_INTO_POSITION);
    assert_error(
        &script.task(None).unwrap().resume(),
        "ConnectionLost: offline",
    );
    let mut task = script.task(None).unwrap();
    lost.destruct();
    assert_error(&task.resume(), "offline");
}
