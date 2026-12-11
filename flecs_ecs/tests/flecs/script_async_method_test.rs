#![allow(clippy::float_cmp)] // exact values are representable
#![allow(dead_code)]
use crate::common_test::*;

use alloc::rc::Rc;
use core::cell::RefCell;
use std::sync::mpsc;

/// Scripts copy constant values, so the type implements `Clone`.
#[derive(Component, Clone)]
struct Vec2 {
    x: f64,
    y: f64,
}

/// Async blocks can't contain entity statements, so this reports `v` by
/// calling `done`.
const AWAIT_LENGTH: &str =
    "async {\n const p: Vec2 = {3, 4}\n const v = await p.length()\n const r = await done($v)\n}";

fn world_with_types() -> World {
    let world = World::new();
    world
        .component::<Vec2>()
        .member(f64::id(), "x")
        .member(f64::id(), "y");
    world
}

/// Registers `done(x)`, which stores `x` in the returned cell.
fn done_into_cell(world: &World) -> Rc<RefCell<Option<f64>>> {
    let cell = Rc::new(RefCell::new(None));
    let c = cell.clone();
    world.script_async_function("done", move |(x,): (f64,), p: ScriptPromise<f64>| {
        *c.borrow_mut() = Some(x);
        p.resolve(x);
    });
    cell
}

#[test]
fn async_method_awaited_by_script() {
    let world = world_with_types();
    world.script_async_method::<Vec2, (), f64, _>("length", |p, (), promise| {
        promise.resolve(p.x.hypot(p.y));
    });
    let done = done_into_cell(&world);

    let _script = world.script().build_from_code(AWAIT_LENGTH);
    world.progress_script_tasks();
    assert_eq!(*done.borrow(), Some(5.0));
}

#[test]
fn async_method_with_args_resolved_later() {
    let world = world_with_types();
    type Slot = Rc<RefCell<Option<(f64, ScriptPromise<f64>)>>>;
    let slot: Slot = Rc::new(RefCell::new(None));
    let s = slot.clone();
    world.script_async_method::<Vec2, (f64,), f64, _>("scaled_x", move |p, (k,), promise| {
        // The instance is only valid during the call: copy what is needed.
        *s.borrow_mut() = Some((p.x * k, promise));
    });
    let done = done_into_cell(&world);

    let _script = world.script().build_from_code(
        "async {\n const p: Vec2 = {2, 0}\n const v = await p.scaled_x(10)\n const r = await done($v)\n}",
    );
    world.progress_script_tasks();
    assert_eq!(*done.borrow(), None, "still waiting on the method");

    let (value, promise) = slot.borrow_mut().take().expect("method was called");
    assert!(promise.resolve(value));
    world.progress_script_tasks();
    assert_eq!(*done.borrow(), Some(20.0));
}

#[test]
fn async_method_is_child_of_type() {
    let world = world_with_types();
    let m = world.script_async_method::<Vec2, (), f64, _>("length", |_, (), p| {
        p.resolve(0.0);
    });
    assert_eq!(
        m.parent().map(|p| p.id()),
        Some(world.component::<Vec2>().id())
    );
}

#[test]
fn async_method_rejected() {
    let world = world_with_types();
    world.script_async_method::<Vec2, (), f64, _>("length", |_, (), promise| {
        promise.reject("no length today");
    });
    let script = Script::parse(
        &world,
        "test",
        "const p: Vec2 = {3, 4}\nconst v = await p.length()",
        None,
    )
    .expect("script should parse");
    let mut task = script.task(None).expect("task");
    match task.resume() {
        ScriptTaskStatus::Error(msg) => assert!(msg.contains("no length today"), "{msg}"),
        other => panic!("expected an error, got {other:?}"),
    }
}

#[test]
fn async_method_closure_dropped_with_world() {
    let marker = Rc::new(());
    {
        let world = world_with_types();
        let m = marker.clone();
        world.script_async_method::<Vec2, (), f64, _>("length", move |_, (), p| {
            let _ = &m;
            p.resolve(0.0);
        });
        assert_eq!(Rc::strong_count(&marker), 2);
    }
    assert_eq!(Rc::strong_count(&marker), 1);
}

#[test]
fn async_method_panic_propagates() {
    let world = world_with_types();
    world.script_async_method::<Vec2, (), f64, _>("length", |_, (), _p| panic!("boom"));
    let script = Script::parse(
        &world,
        "test",
        "const p: Vec2 = {3, 4}\nconst v = await p.length()",
        None,
    )
    .expect("script should parse");
    let mut task = script.task(None).expect("task");
    let caught = std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| task.resume()));
    let payload = caught.expect_err("the panic is re-raised");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"boom"));
}

#[test]
fn call_async_function_resolved_inside_callback() {
    let world = World::new();
    let double = world.script_async_function("double", |(x,): (f64,), p: ScriptPromise<f64>| {
        p.resolve(x * 2.0);
    });
    let future = world
        .call_script_async_function::<_, f64>(double, (1.5,))
        .expect("signature matches");
    assert_eq!(future.status(), ScriptFutureStatus::Resolved(3.0));
    assert_eq!(future.value(), Some(3.0));
}

#[test]
fn call_async_function_resolved_from_other_thread() {
    let world = World::new();
    let (tx, rx) = mpsc::channel::<(f64, ScriptPromise<f64>)>();
    let fetch = world.script_async_function("fetch", move |(x,): (f64,), p: ScriptPromise<f64>| {
        tx.send((x, p)).unwrap();
    });
    let future = world
        .call_script_async_function::<_, f64>(fetch, (4.0,))
        .expect("signature matches");
    assert_eq!(future.status(), ScriptFutureStatus::Pending);

    let worker = std::thread::spawn(move || {
        let (x, p) = rx.recv().unwrap();
        p.resolve(x + 1.0)
    });
    assert!(worker.join().unwrap());
    assert_eq!(future.value(), Some(5.0));
}

#[test]
fn call_async_function_rejected_with_error() {
    let world = World::new();
    let my_error = world.entity_named("MyError");
    let id = my_error.id();
    let fetch = world.script_async_function("fetch", move |(): (), p: ScriptPromise<f64>| {
        p.reject_with(id, "it failed");
    });
    let future = world
        .call_script_async_function::<_, f64>(fetch, ())
        .expect("signature matches");
    assert_eq!(
        future.status(),
        ScriptFutureStatus::Rejected {
            message: "it failed".into(),
            error: Some(id),
        }
    );
}

#[test]
fn call_async_function_cancelled() {
    let world = World::new();
    let slot: Rc<RefCell<Option<ScriptPromise<f64>>>> = Rc::new(RefCell::new(None));
    let s = slot.clone();
    let fetch = world.script_async_function("fetch", move |(): (), p: ScriptPromise<f64>| {
        *s.borrow_mut() = Some(p);
    });
    let future = world
        .call_script_async_function::<_, f64>(fetch, ())
        .expect("signature matches");
    future.cancel();
    assert_eq!(future.status(), ScriptFutureStatus::Cancelled);

    let promise = slot.borrow_mut().take().expect("function was called");
    assert!(promise.is_cancelled());
    assert!(!promise.resolve(1.0));
}

#[test]
fn call_async_function_future_dropped_first() {
    let world = World::new();
    let slot: Rc<RefCell<Option<ScriptPromise<f64>>>> = Rc::new(RefCell::new(None));
    let s = slot.clone();
    let fetch = world.script_async_function("fetch", move |(): (), p: ScriptPromise<f64>| {
        *s.borrow_mut() = Some(p);
    });
    drop(
        world
            .call_script_async_function::<_, f64>(fetch, ())
            .expect("signature matches"),
    );
    let promise = slot.borrow_mut().take().expect("function was called");
    assert!(promise.resolve(1.0), "the promise still owns the future");
}

#[test]
fn call_async_function_wrong_signature() {
    let world = World::new();
    let fetch = world.script_async_function("fetch", |(x,): (f64,), p: ScriptPromise<f64>| {
        p.resolve(x);
    });
    let sync = world.script_function::<(f64,), f64, _>("sync", |(x,)| x);

    assert!(
        world
            .call_script_async_function::<_, f64>(fetch, ())
            .is_none()
    );
    assert!(
        world
            .call_script_async_function::<_, i32>(fetch, (1.0,))
            .is_none()
    );
    assert!(
        world
            .call_script_async_function::<_, f64>(fetch, (1_i32,))
            .is_none()
    );
    assert!(
        world
            .call_script_async_function::<_, f64>(sync, (1.0,))
            .is_none()
    );
    assert!(
        world
            .call_script_function::<_, f64>(fetch, (1.0,))
            .is_none()
    );
}

#[test]
fn call_async_function_panic_propagates() {
    let world = World::new();
    let fetch =
        world.script_async_function("fetch", |(): (), _p: ScriptPromise<f64>| panic!("boom"));
    let caught = std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| {
        world.call_script_async_function::<_, f64>(fetch, ())
    }));
    let payload = caught.expect_err("the panic is re-raised");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"boom"));
}
