#![allow(clippy::float_cmp)] // exact values (3.5) are representable; matches other test files
#![allow(dead_code)]
use crate::common_test::*;

use alloc::rc::Rc;
use core::cell::Cell;
use flecs_ecs::sys;

#[test]
fn script_function_add_f64() {
    let world = World::new();

    #[derive(Component)]
    struct Position {
        x: f64,
    }

    world.component::<Position>().member(f64::id(), "x");
    world.script_function::<(f64, f64), f64, _>("add", |(a, b): (f64, f64)| a + b);

    assert!(world.run_code("test", "e { Position: {x: add(1.5, 2.0)} }"));

    let e = world.try_lookup("e").expect("script should create `e`");
    e.get::<&Position>(|p| {
        assert_eq!(p.x, 3.5);
    });
}

#[test]
fn script_function_i32_three_args() {
    let world = World::new();

    #[derive(Component)]
    struct Value {
        v: i32,
    }

    world.component::<Value>().member(i32::id(), "v");
    world
        .script_function::<(i32, i32, i32), i32, _>("sum3", |(a, b, c): (i32, i32, i32)| a + b + c);

    assert!(world.run_code("test", "e { Value: {v: sum3(1, 2, 3)} }"));

    let e = world.try_lookup("e").expect("script should create `e`");
    e.get::<&Value>(|v| {
        assert_eq!(v.v, 6);
    });
}

#[test]
fn script_function_bool_return() {
    let world = World::new();

    #[derive(Component)]
    struct Flags {
        valid: bool,
    }

    world.component::<Flags>().member(bool::id(), "valid");
    world.script_function::<(f64,), bool, _>("is_pos", |(x,): (f64,)| x > 0.0);

    assert!(world.run_code("test", "e { Flags: {valid: is_pos(3.0)} }"));

    let e = world.try_lookup("e").expect("script should create `e`");
    e.get::<&Flags>(|f| {
        assert!(f.valid);
    });
}

#[test]
fn script_function_closure_captures_state() {
    let world = World::new();

    #[derive(Component)]
    struct Position {
        x: f64,
    }

    world.component::<Position>().member(f64::id(), "x");

    let counter = Rc::new(Cell::new(0u32));
    let counter_for_func = Rc::clone(&counter);
    world.script_function::<(f64,), f64, _>("count", move |(x,): (f64,)| {
        counter_for_func.set(counter_for_func.get() + 1);
        x
    });

    assert!(world.run_code(
        "test",
        "a { Position: {x: count(1.0)} }\nb { Position: {x: count(2.0)} }"
    ));

    assert_eq!(counter.get(), 2);
}

#[test]
#[should_panic(expected = "boom")]
fn script_function_panic_propagates_to_caller() {
    let world = World::new();

    #[derive(Component)]
    struct Position {
        x: f64,
    }

    world.component::<Position>().member(f64::id(), "x");
    world.script_function::<(f64,), f64, _>("boom", |(_x,): (f64,)| -> f64 { panic!("boom") });

    // The panic is caught at the script boundary and re-raised here, instead of
    // unwinding through Flecs' script evaluator.
    world.run_code("test", "e { Position: {x: boom(1.0)} }");
}

#[test]
fn script_function_panic_leaves_scripts_usable() {
    let world = World::new();

    #[derive(Component)]
    struct Position {
        x: f64,
    }

    world.component::<Position>().member(f64::id(), "x");
    world.script_function::<(f64,), f64, _>("boom", |(_x,): (f64,)| -> f64 { panic!("boom") });
    world.script_function::<(f64, f64), f64, _>("add", |(a, b): (f64, f64)| a + b);

    // The panic is delivered to this caller and does not corrupt the shared log
    // capture, so the world's script machinery keeps working.
    let result = std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| {
        world.run_code("test", "e { Position: {x: boom(1.0)} }")
    }));
    assert!(result.is_err());

    assert!(world.run_code("test2", "good { Position: {x: add(1.5, 2.0)} }"));
    let good = world
        .try_lookup("good")
        .expect("script should create `good`");
    good.get::<&Position>(|p| assert_eq!(p.x, 3.5));

    assert!(!world.run_code("test3", "broken {"));
}

#[test]
fn script_args_decode_rejects_wrong_type() {
    let value = 3.5f64;
    let argv = [sys::ecs_value_t {
        type_: *flecs::meta::F64,
        ptr: &value as *const f64 as *mut core::ffi::c_void,
    }];

    // The defensive type check rejects a value whose type id does not match,
    // before reading the pointer as the wrong type.
    let wrong_type = unsafe { <(i32,) as ScriptArgs>::decode(argv.as_ptr(), 1) };
    assert!(wrong_type.is_err());

    // Decoding with the matching type reads the value.
    let ok = unsafe { <(f64,) as ScriptArgs>::decode(argv.as_ptr(), 1) };
    assert_eq!(ok.unwrap(), (3.5f64,));

    // A wrong argument count is rejected too.
    assert!(unsafe { <(f64,) as ScriptArgs>::decode(argv.as_ptr(), 0) }.is_err());
    assert!(unsafe { <(f64,) as ScriptArgs>::decode(argv.as_ptr(), 2) }.is_err());
}
