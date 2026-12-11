#![allow(clippy::float_cmp)] // exact values are representable; matches other test files
use crate::common_test::*;

#[derive(Component, Clone, Default, Debug, PartialEq)]
struct Point {
    x: f64,
    y: f64,
}

fn world() -> World {
    let world = World::new();
    world
        .component::<Point>()
        .member(f64::id(), "x")
        .member(f64::id(), "y");
    world
}

#[test]
fn script_const_var_used_by_script() {
    let world = world();
    assert!(world.script_const_var("speed", 2.5f64).is_some());
    assert!(world.script_const_var("speed", 1.0f64).is_none(), "in use");
    assert!(world.run_code("t", "export const twice = $speed * 2"));
    assert_eq!(world.get_script_const_var::<f64>("twice"), Some(5.0));
    assert_eq!(world.get_script_const_var::<f64>("speed"), Some(2.5));
    assert_eq!(world.get_script_const_var::<f64>("nope"), None);
    assert_eq!(world.get_script_mut_var::<f64>("speed"), None, "not mut");
}

#[test]
fn script_var_numeric_conversion() {
    let world = world();
    assert!(world.run_code("t", "export const n = 10"));
    assert_eq!(world.get_script_const_var::<i32>("n"), Some(10));
    assert_eq!(world.get_script_const_var::<u8>("n"), Some(10));
    assert_eq!(world.get_script_const_var::<f32>("n"), Some(10.0));
    assert_eq!(world.get_script_const_var::<bool>("n"), Some(true));
    assert_eq!(world.get_script_const_var::<String>("n"), None);
}

#[test]
fn script_var_of_component_type_is_not_readable() {
    let world = world();
    assert!(world.run_code("t", "export const p: Point = {1, 2}"));
    assert_eq!(world.get_script_const_var::<f64>("p"), None);
    assert_eq!(world.get_script_const_var::<String>("p"), None);
}

#[test]
fn script_var_string() {
    let world = world();
    world
        .script_const_var("hello", String::from("hello"))
        .unwrap();
    assert!(world.run_code("t", "export const s = \"{$hello} world\""));
    let s = world.get_script_const_var::<String>("s");
    assert_eq!(s.as_deref(), Some("hello world"));
    assert_eq!(world.get_script_const_var::<f64>("s"), None);
}

#[test]
fn script_var_in_namespace() {
    let world = world();
    assert!(world.script_mut_var("config::size", 1i32).is_some());
    assert!(world.script_mut_var("config::size", 2i32).is_none());
    assert!(world.script_const_var("config.size", 2i32).is_none());
    assert_eq!(world.get_script_mut_var::<i32>("config::size"), Some(1));
}

#[test]
fn script_mut_var_reevaluates_script() {
    let world = world();
    world.script_mut_var("size", 1.0f64).unwrap();
    let _script = world
        .script()
        .build_from_code("e { Point: {x: $size, y: 0} }");
    let x = || world.lookup("e").cloned::<&Point>().x;
    assert_eq!(x(), 1.0);
    assert!(world.set_script_mut_var("size", 3i32), "converted to f64");
    assert_eq!(world.get_script_mut_var::<f64>("size"), Some(3.0));
    assert_eq!(x(), 3.0);
    assert!(!world.set_script_mut_var("size", String::from("a")));
    assert!(!world.set_script_mut_var("nope", 1.0f64));
    assert_eq!(x(), 3.0);

    world.script_mut_var("name", String::from("a")).unwrap();
    assert!(world.set_script_mut_var("name", String::from("b")));
    let name = world.get_script_mut_var::<String>("name");
    assert_eq!(name.as_deref(), Some("b"));
}
