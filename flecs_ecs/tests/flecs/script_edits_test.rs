#![allow(dead_code)]
use crate::common_test::*;

#[derive(Component, Clone, Debug, PartialEq)]
struct Pos {
    x: f32,
    y: f32,
}

#[derive(Component)]
struct Tag;

const SCENE: &str =
    "// The scene\nplayer {\n    Pos: {x: 1, y: 2}\n}\n\nenemy {\n    Pos: {3, 4}\n}\n";

fn world() -> World {
    let world = World::new();
    world
        .component::<Pos>()
        .member(f32::id(), "x")
        .member(f32::id(), "y");
    world.component::<Tag>();
    world
}

#[test]
fn entity_source_of_managed_script() {
    let world = world();
    let script = world.script_named("scene").build_from_code(SCENE);
    let player = world.lookup("player");

    let source = script
        .entity_source(player)
        .expect("declared by the script");
    assert_eq!(source.line, 2);
    assert_eq!(source.column, 1);
    assert!(source.has_scope);
    assert_eq!(source.template, None);
    assert!(source.text.starts_with("player"), "{}", source.text);
    assert_eq!(
        &SCENE[source.offset..source.offset + source.length],
        source.text
    );

    assert!(script.entity_source(world.entity()).is_none());
}

#[test]
fn entity_owner_is_the_managed_script() {
    let world = world();
    let script = world.script_named("scene").build_from_code(SCENE);
    let owner = world
        .script_entity_owner(world.lookup("enemy"))
        .expect("editable");
    assert_eq!(owner.id(), script.id());
    assert!(world.script_entity_owner(world.entity()).is_none());
}

#[test]
fn edits_keep_named_and_positional_style() {
    let world = world();
    let script = world.script_named("scene").build_from_code(SCENE);
    let player = world.lookup("player");
    let enemy = world.lookup("enemy");

    let mut edits = script.edits().expect("script is parsed");
    assert!(edits.is_empty());
    assert!(edits.set(player, &Pos { x: 10.0, y: 20.5 }));
    assert!(edits.set(enemy, &Pos { x: 30.0, y: 40.0 }));
    assert_eq!(edits.len(), 2);

    let code = edits.apply().expect("no conflicts");
    assert!(code.starts_with("// The scene\n"), "comment kept: {code}");
    assert!(code.contains("Pos: {x: 10, y: 20.5}"), "{code}");
    assert!(code.contains("Pos: {30, 40}"), "{code}");
    assert_eq!(
        script.code().as_deref(),
        Some(SCENE),
        "apply leaves the script as is"
    );
}

#[test]
fn edits_add_remove_delete_and_clear() {
    let world = world();
    let script = world.script_named("scene").build_from_code(SCENE);
    let player = world.lookup("player");
    let enemy = world.lookup("enemy");

    let mut edits = script.edits().unwrap();
    assert!(edits.set_expr(player, id::<Tag>(), ""));
    assert!(edits.remove(player, id::<Pos>()));
    assert!(edits.delete(enemy));
    let code = edits.apply().unwrap();
    assert!(!code.contains("enemy"), "{code}");
    assert!(!code.contains("Pos"), "{code}");

    assert!(edits.clear(enemy, None));
    assert!(!edits.clear(enemy, None), "already cleared");
    let code = edits.apply().unwrap();
    assert!(code.contains("enemy {\n    Pos: {3, 4}\n}"), "{code}");
}

#[test]
fn reload_with_edits_then_undo() {
    let world = world();
    let mut script = world.script_named("scene").build_from_code(SCENE);
    let player = world.lookup("player");

    let mut edits = script.edits().unwrap();
    assert!(edits.set(player, &Pos { x: 7.0, y: 8.0 }));
    let code = edits.apply().unwrap();
    assert!(script.reload(Some(&code)));

    let player = world.lookup("player");
    assert_eq!(player.cloned::<&Pos>(), Pos { x: 7.0, y: 8.0 });
    assert_eq!(script.code().as_deref(), Some(code.as_str()));

    // The edit set points into the old code: it no longer works.
    assert!(edits.apply().is_none());
    assert!(!edits.set(player, &Pos { x: 0.0, y: 0.0 }));

    assert!(script.undo());
    assert_eq!(script.code().as_deref(), Some(SCENE));
    assert_eq!(
        world.lookup("player").cloned::<&Pos>(),
        Pos { x: 1.0, y: 2.0 }
    );
    assert!(!script.undo(), "history is empty");
}

#[test]
#[should_panic(expected = "can't be called on a stage")]
fn undo_in_system_panics() {
    let world = world();
    let script = world.script_named("scene").build_from_code(SCENE);
    let id = *script.id();
    world.defer(|stage| {
        ScriptEntityView::new_from(stage, id).undo();
    });
}

#[test]
fn edits_of_template_body() {
    let world = world();
    let code =
        "template Unit {\n    body {\n        Pos: {1, 1}\n    }\n}\n\nu1 { Unit }\nu2 { Unit }\n";
    let script = world.script_named("units").build_from_code(code);
    let body = world.lookup("u1::body");

    let source = script
        .entity_source(body)
        .expect("declared by the template");
    assert_eq!(source.template, Some(world.lookup("Unit").id()));

    let mut edits = script.edits().unwrap();
    assert!(edits.set(body, &Pos { x: 5.0, y: 6.0 }));
    let code = edits.apply().unwrap();
    assert!(code.contains("Pos: {5, 6}"), "{code}");
    assert!(script.clone().reload(Some(&code)));
    assert_eq!(
        world.lookup("u2::body").cloned::<&Pos>(),
        Pos { x: 5.0, y: 6.0 }
    );
}

#[test]
fn edits_of_unmanaged_script() {
    let world = world();
    let script = Script::parse(&world, "scene", SCENE, None).expect("parses");
    assert!(script.eval(None));
    let enemy = world.lookup("enemy");

    let source = script.entity_source(enemy).unwrap();
    assert!(source.text.starts_with("enemy"));

    let mut edits = script.edits().unwrap();
    assert!(edits.set(enemy, &Pos { x: -1.0, y: 0.25 }));
    assert!(edits.apply().unwrap().contains("Pos: {-1, 0.25}"));
}

#[test]
fn script_error_and_code() {
    let world = world();
    let script = world
        .script_named("bad")
        .build_from_code("e { Pos: {1, 2} }");
    assert_eq!(script.error(), None);
    assert_eq!(script.code().as_deref(), Some("e { Pos: {1, 2} }"));
}

#[test]
fn manual_template_instantiated_on_update() {
    let world = world();
    assert!(world.run_code("t", "template Unit {\n    body { Pos: {1, 2} }\n}"));
    let unit = world.lookup("Unit");
    unit.add(world.script_template_manual());

    assert!(world.run_code("u", "u1 { Unit }"));
    let u1 = world.lookup("u1");
    assert!(u1.has((world.script_template_pending(), unit)));
    assert!(
        world.try_lookup("u1::body").is_none(),
        "not instantiated yet"
    );

    assert!(world.script_template_update(u1, unit));
    assert!(!u1.has((world.script_template_pending(), unit)));
    let body = world.lookup("u1::body");
    assert_eq!(body.cloned::<&Pos>(), Pos { x: 1.0, y: 2.0 });
    assert!(body.has((world.script_template_relationship(), unit)));

    assert!(
        !world.script_template_update(world.entity(), unit),
        "not an instance"
    );
}

#[test]
fn type_to_script_roundtrips() {
    let world = world();
    let code = world
        .type_to_script(id::<Pos>())
        .expect("struct with members");
    assert!(code.contains("x: f32"), "{code}");
    assert!(code.contains("y: f32"), "{code}");

    let other = World::new();
    assert!(other.run_code("types", &code), "{code}");
    let pos = other.try_lookup("Pos").expect("recreated");
    assert_eq!(other.type_to_script(pos).as_deref(), Some(code.as_str()));

    assert!(world.type_to_script(f32::id()).is_none(), "primitive");
}
