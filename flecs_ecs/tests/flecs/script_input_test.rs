use crate::common_test::*;

use alloc::rc::Rc;
use core::cell::{Cell, RefCell};

/// Registers `log(v)`, which appends `v` to the returned list.
fn log(world: &World) -> Rc<RefCell<Vec<f64>>> {
    let values = Rc::new(RefCell::new(Vec::new()));
    let v = values.clone();
    world.script_async_function("log", move |(x,): (f64,), p: ScriptPromise<f64>| {
        v.borrow_mut().push(x);
        p.resolve(x);
    });
    values
}

/// A world with `button`, a child of `panel`, and a script that waits for events.
fn world_with(code: &str) -> (World, Rc<RefCell<Vec<f64>>>) {
    let world = World::new();
    let values = log(&world);
    let panel = world.entity_named("panel");
    world.entity_named("button").child_of(panel);
    let _script = world
        .script()
        .build_from_code(&format!("using flecs.script\n{code}"));
    world.progress();
    (world, values)
}

fn mouse(target: Entity, buttons: u32) -> ScriptMouseEvent {
    ScriptMouseEvent {
        target: Some(target),
        screen: (30.0, 40.0),
        local: (3.0, 4.0),
        buttons,
        ..Default::default()
    }
}

#[test]
fn script_input_click() {
    let (world, values) = world_with(
        "async {\n while true {\n  const e = await on.click(panel.button)\n  await log(e.local_x)\n }\n}",
    );
    let button = world.lookup("panel::button").id();
    assert_eq!(world.script_event_listeners(button), ["click"]);
    assert!(
        world
            .script_event_listeners(world.lookup("panel"))
            .is_empty()
    );

    assert_eq!(
        world.emit_script_mouse_event(&mouse(button, 1)).listeners,
        0
    );
    assert_eq!(
        world.script_focus(),
        Some(button),
        "pressing moves the focus"
    );
    let released = world.emit_script_mouse_event(&mouse(button, 0));
    assert_eq!(released.listeners, 1);
    assert!(!released.stopped);
    assert_eq!(*values.borrow(), [3.0]);
}

#[test]
fn script_input_keyboard_goes_to_focus_and_parents() {
    let (world, values) = world_with(
        "async {\n const e = await on.key_down(panel)\n if e.key == \"Enter\" {\n  await log(1)\n }\n await e.stop_propagation()\n}",
    );
    let enter = ScriptKeyboardEvent {
        key: "Enter",
        down: true,
        ..Default::default()
    };
    assert_eq!(world.emit_script_keyboard_event(&enter).listeners, 0);
    let button = world.lookup("panel::button").id();
    assert_eq!(world.set_script_focus(Some(button)), Some(button));
    let result = world.emit_script_keyboard_event(&enter);
    assert_eq!(result.listeners, 1);
    assert!(result.stopped);
    assert_eq!(*values.borrow(), [1.0]);
}

#[test]
fn script_input_hooks() {
    let (world, values) =
        world_with("async {\n const e = await on.press(panel)\n await log(e.local_x)\n}");
    let panel = world.lookup("panel").id();
    let button = world.lookup("panel::button").id();
    let source = Rc::new(Cell::new(None));
    let s = source.clone();
    world.set_script_input_hooks(ScriptInputHooks {
        to_local: Some(Box::new(move |world, entity, (x, y)| {
            assert!(world.is_alive(entity));
            assert_eq!(entity, panel);
            (x + 100.0, y)
        })),
        to_focus: Some(Box::new(move |_, entity, current, source| {
            assert_eq!((entity, current), (Some(button), None));
            s.set(Some(source));
            Some(panel)
        })),
        to_screen: None,
    });
    world.emit_script_mouse_event(&mouse(button, 1));
    assert_eq!(*values.borrow(), [130.0]);
    assert_eq!(source.get(), Some(ScriptFocusSource::Press));
    assert_eq!(world.script_focus(), Some(panel));
}

#[test]
fn script_input_hook_panic_propagates() {
    let world = World::new();
    let e = world.entity();
    world.set_script_input_hooks(ScriptInputHooks {
        to_focus: Some(Box::new(|_, _, _, _| panic!("boom"))),
        ..Default::default()
    });
    let result = std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| {
        world.set_script_focus(Some(e.id()))
    }));
    assert!(result.is_err());
    assert_eq!(world.script_focus(), None);
}

#[test]
fn script_input_dead_entities() {
    let world = World::new();
    let dead = world.entity().id();
    world.entity_from_id(dead).destruct();
    let dead_hook = dead;
    assert_eq!(world.set_script_focus(Some(dead)), None);
    let result = world.emit_script_mouse_event(&mouse(dead, 1));
    assert_eq!(result, ScriptEventResult::default());
    assert_eq!(world.script_focus(), None);

    let e = world.entity().id();
    world.set_script_input_hooks(ScriptInputHooks {
        to_focus: Some(Box::new(move |_, _, _, _| Some(dead_hook))),
        ..Default::default()
    });
    assert_eq!(world.set_script_focus(Some(e)), None, "keeps the focus");
}

/// The ids of the module's components are global in C: they must not depend on the
/// components that a world registered before.
#[test]
fn script_input_in_worlds_with_different_components() {
    #[derive(Component)]
    struct First(u64);
    #[derive(Component)]
    struct Second(u64);
    let a = World::new();
    let b = World::new();
    a.component::<First>();
    a.component::<Second>();
    let target = b.entity().id();
    b.emit_script_mouse_event(&mouse(target, 1));
    a.emit_script_mouse_event(&mouse(a.entity().id(), 1));
    assert_eq!(b.script_focus(), Some(target));
    b.emit_script_mouse_event(&mouse(target, 0));
    assert_eq!(b.script_focus(), Some(target));
}

#[test]
#[should_panic(expected = "is not imported")]
fn script_input_needs_module() {
    World::new_mini().script_focus();
}
