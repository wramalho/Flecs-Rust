#![allow(clippy::float_cmp)] // exact values are representable
#![allow(dead_code)]
use crate::common_test::*;

use alloc::rc::Rc;
use core::cell::Cell;

/// Scripts copy constant values, so the type implements `Clone`.
#[derive(Component, Clone)]
struct Vec2 {
    x: f64,
    y: f64,
}

#[derive(Component)]
struct Out {
    v: f64,
}

fn world_with_types() -> World {
    let world = World::new();
    world
        .component::<Vec2>()
        .member(f64::id(), "x")
        .member(f64::id(), "y");
    world.component::<Out>().member(f64::id(), "v");
    world
}

fn out(world: &World, name: &str) -> f64 {
    world
        .try_lookup(name)
        .expect("script should create the entity")
        .get::<&Out>(|o| o.v)
}

#[test]
fn script_method_without_args() {
    let world = world_with_types();
    world.script_method::<Vec2, (), f64, _>("length", |p, ()| p.x.hypot(p.y));

    assert!(world.run_code("test", "const p: Vec2 = {3, 4}\ne { Out: {v: p.length()} }"));
    assert_eq!(out(&world, "e"), 5.0);
}

#[test]
fn script_method_with_args() {
    let world = world_with_types();
    world.script_method::<Vec2, (f64, f64), f64, _>("dot", |p, (x, y)| p.x * x + p.y * y);

    assert!(world.run_code(
        "test",
        "const p: Vec2 = {2, 3}\ne { Out: {v: p.dot(10, 100)} }"
    ));
    assert_eq!(out(&world, "e"), 320.0);
}

#[test]
fn script_method_is_child_of_type() {
    let world = world_with_types();
    let m = world.script_method::<Vec2, (), f64, _>("length", |p, ()| p.x.hypot(p.y));
    assert_eq!(
        m.parent().map(|p| p.id()),
        Some(world.component_id::<Vec2>())
    );
}

#[test]
fn script_method_closure_state_dropped_with_world() {
    let state = Rc::new(Cell::new(0));
    {
        let world = world_with_types();
        let s = state.clone();
        world.script_method::<Vec2, (), f64, _>("count", move |_, ()| {
            s.set(s.get() + 1);
            0.0
        });
        assert!(world.run_code("test", "const p: Vec2 = {0, 0}\ne { Out: {v: p.count()} }"));
        assert_eq!(state.get(), 1);
        assert_eq!(Rc::strong_count(&state), 2);
    }
    assert_eq!(Rc::strong_count(&state), 1);
}

#[test]
fn call_script_function_from_rust() {
    let world = World::new();
    let add = world.script_function::<(f64, f64), f64, _>("add", |(a, b)| a + b);
    assert_eq!(
        world.call_script_function::<_, f64>(add, (1.5, 2.0)),
        Some(3.5)
    );
}

#[test]
fn call_script_function_without_args() {
    let world = World::new();
    let f = world.script_function::<(), i32, _>("answer", |()| 42);
    assert_eq!(world.call_script_function::<_, i32>(f, ()), Some(42));
    assert!(world.run_code("test", "const a = answer()"));
}

#[test]
fn call_script_function_wrong_signature_is_none() {
    let world = World::new();
    let add = world.script_function::<(f64, f64), f64, _>("add", |(a, b)| a + b);

    // Wrong argument count, argument type and return type.
    assert_eq!(world.call_script_function::<_, f64>(add, (1.0,)), None);
    assert_eq!(world.call_script_function::<_, f64>(add, (1.0, 2i32)), None);
    assert_eq!(world.call_script_function::<_, i32>(add, (1.0, 2.0)), None);
    // Not a function.
    let e = world.entity();
    assert_eq!(world.call_script_function::<_, f64>(e, (1.0, 2.0)), None);
}

#[test]
fn call_script_method_from_rust() {
    let world = world_with_types();
    let dot = world.script_method::<Vec2, (f64, f64), f64, _>("dot", |p, (x, y)| p.x * x + p.y * y);
    let mut p = Vec2 { x: 2.0, y: 3.0 };
    assert_eq!(
        world.call_script_method::<Vec2, _, f64>(dot, &mut p, (10.0, 100.0)),
        Some(320.0)
    );
}

#[test]
fn call_script_method_of_other_type_is_none() {
    let world = world_with_types();
    let length = world.script_method::<Vec2, (), f64, _>("length", |p, ()| p.x.hypot(p.y));
    let mut o = Out { v: 1.0 };
    assert_eq!(
        world.call_script_method::<Out, _, f64>(length, &mut o, ()),
        None
    );
    // A function is not a method.
    let f = world.script_function::<(), f64, _>("f", |()| 1.0);
    let mut p = Vec2 { x: 0.0, y: 0.0 };
    assert_eq!(
        world.call_script_method::<Vec2, _, f64>(f, &mut p, ()),
        None
    );
}

#[test]
#[should_panic(expected = "method panicked")]
fn script_method_panic_propagates_to_caller() {
    let world = world_with_types();
    let m = world.script_method::<Vec2, (), f64, _>("boom", |_, ()| panic!("method panicked"));
    let mut p = Vec2 { x: 0.0, y: 0.0 };
    let _ = world.call_script_method::<Vec2, _, f64>(m, &mut p, ());
}
