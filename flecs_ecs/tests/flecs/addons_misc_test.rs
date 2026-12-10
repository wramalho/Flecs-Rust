#![allow(dead_code)]
use crate::common_test::*;

#[test]
fn script_ast_can_be_called_multiple_times() {
    let world = World::new();

    let mut script =
        Script::parse(&world, "test_script", "ent_a {}", None).expect("script should parse");

    let first = script.ast();
    assert!(first.is_some());

    let second = script.ast();
    assert_eq!(first, second);

    let third = script.ast();
    assert_eq!(first, third);
}

#[test]
fn script_builder_reuse_file_then_code() {
    let world = World::new();

    let path = std::env::temp_dir().join(format!(
        "flecs_rust_script_builder_reuse_file_then_code_{}.flecs",
        std::process::id()
    ));
    std::fs::write(&path, "file_ent {}").unwrap();

    let mut builder = world.script();

    let from_file = builder.build_from_file(path.to_str().unwrap());
    assert_ne!(*from_file.id(), 0);
    assert!(world.try_lookup("file_ent").is_some());

    let from_code = builder.build_from_code("code_ent {}");
    assert_ne!(*from_code.id(), 0);
    assert!(world.try_lookup("code_ent").is_some());

    std::fs::remove_file(&path).ok();
}

#[test]
fn script_builder_reuse_code_then_file() {
    let world = World::new();

    let path = std::env::temp_dir().join(format!(
        "flecs_rust_script_builder_reuse_code_then_file_{}.flecs",
        std::process::id()
    ));
    std::fs::write(&path, "file_ent2 {}").unwrap();

    let mut builder = world.script();

    let from_code = builder.build_from_code("code_ent2 {}");
    assert_ne!(*from_code.id(), 0);
    assert!(world.try_lookup("code_ent2").is_some());

    let from_file = builder.build_from_file(path.to_str().unwrap());
    assert_ne!(*from_file.id(), 0);
    assert!(world.try_lookup("file_ent2").is_some());

    std::fs::remove_file(&path).ok();
}

#[test]
fn script_reload_from_code() {
    let world = World::new();

    let mut script = world.script().build_from_code("Foo {}");

    assert!(world.try_lookup("Foo").is_some());

    assert!(script.reload(Some("Bar {}")));
    assert!(world.try_lookup("Foo").is_none());
    assert!(world.try_lookup("Bar").is_some());

    assert!(!script.reload(Some("invalid {")));
    assert!(world.try_lookup("Bar").is_some());
}

#[test]
fn script_save_without_file() {
    let world = World::new();

    let mut script = world.script().build_from_code("save_ent {}");

    assert!(script.save());
}

#[test]
fn script_from_scene_updates_code() {
    #[derive(Component, Clone)]
    struct ScriptValue {
        value: i32,
    }

    let world = World::new();
    world.component::<ScriptValue>().member(i32::id(), "value");

    let mut script = world
        .script()
        .build_from_code("scene_ent { ScriptValue: {value: 10} }");

    let entity = world
        .try_lookup("scene_ent")
        .expect("script should create scene_ent");
    entity.set(ScriptValue { value: 20 });

    assert_eq!(script.from_scene(), Some(true));
    assert_eq!(script.from_scene(), Some(false));
}

#[test]
fn alert_builder_try_build() {
    let world = World::new();
    world.import::<AlertsModule>();
    world.component::<Position>();

    let valid = world.alert::<&Position>().try_build();
    assert!(valid.is_some());

    let invalid = world.alert::<()>().expr("invalid syntax!!!").try_build();
    assert!(invalid.is_none());
}

#[test]
fn system_builder_try_build() {
    let world = World::new();

    extern "C-unwind" fn noop_iter(_it: *mut flecs_ecs::sys::ecs_iter_t) {}

    let desc = flecs_ecs::sys::ecs_system_desc_t {
        callback: Some(noop_iter),
        ..Default::default()
    };
    let valid = world
        .system_builder_from_desc::<&Position>(desc)
        .try_build();
    assert!(valid.is_some());

    let desc = flecs_ecs::sys::ecs_system_desc_t {
        callback: Some(noop_iter),
        ..Default::default()
    };
    let invalid = world
        .system_builder_from_desc::<()>(desc)
        .expr("invalid syntax!!!")
        .try_build();
    assert!(invalid.is_none());
}

#[test]
fn observer_builder_try_build() {
    use flecs_ecs::core::private::internal_SystemAPI;

    let world = World::new();

    extern "C-unwind" fn noop_iter(_it: *mut flecs_ecs::sys::ecs_iter_t) {}

    let mut valid_builder = world.observer::<flecs::OnSet, &Position>();
    valid_builder.set_desc_callback(Some(noop_iter));
    assert!(valid_builder.try_build().is_some());

    let mut invalid_builder = world.observer::<flecs::OnSet, ()>();
    invalid_builder.expr("invalid syntax!!!");
    invalid_builder.set_desc_callback(Some(noop_iter));
    assert!(invalid_builder.try_build().is_none());
}

#[test]
fn system_observer_debug_display_eq() {
    let world = World::new();

    let sys_a = world.system::<&Position>().each(|_pos| {});
    let sys_a_again = world.system_from(*sys_a);
    let sys_b = world.system::<&Position>().each(|_pos| {});

    assert_eq!(sys_a, sys_a_again);
    assert_ne!(sys_a, sys_b);
    assert!(!format!("{sys_a:?}").is_empty());
    assert!(!format!("{sys_a}").is_empty());

    let obs_a = world.observer::<flecs::OnSet, &Position>().each(|_pos| {});
    let obs_a_again = world.observer_from(*obs_a);
    let obs_b = world.observer::<flecs::OnSet, &Position>().each(|_pos| {});

    assert_eq!(obs_a, obs_a_again);
    assert_ne!(obs_a, obs_b);
    assert!(!format!("{obs_a:?}").is_empty());
    assert!(!format!("{obs_a}").is_empty());
}
