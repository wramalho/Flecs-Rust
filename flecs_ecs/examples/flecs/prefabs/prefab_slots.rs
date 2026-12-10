use crate::z_ignore_test_common::*;

use flecs_ecs::prelude::*;
// Prefab children stored with the non-fragmenting `Parent` component can be
// used as slots: when the prefab is instantiated, `target(prefab_child)` on the
// instance returns the instance's copy of that child. The lookup adds no
// relationship to the instance, so it does not fragment its archetype.
//
// (Flecs 4.2 replaced the `SlotOf` relationship with this mechanism.)
//
// Without this, an application would have to look up the instantiated
// children by name, like what the hierarchy example does.

fn main() {
    let world = World::new();

    // Create the same prefab hierarchy as from the hierarchy example, but with
    // `Parent` storage so the children can be looked up as slots.
    let spaceship = world.prefab_named("SpaceShip");
    let engine = world
        .entity_named_with_parent(spaceship, "Engine")
        .add(flecs::Prefab::ID);

    let cockpit = world
        .entity_named_with_parent(spaceship, "Cockpit")
        .add(flecs::Prefab::ID);

    // Children at any depth of the prefab tree can be looked up.
    let pilot_seat = world
        .entity_named_with_parent(cockpit, "PilotSeat")
        .add(flecs::Prefab::ID);

    // Create a prefab instance.
    let inst = world.entity_named("my_spaceship").is_a(spaceship);

    // Get the instantiated entities for the prefab children
    let inst_engine = inst.target(engine, 0).unwrap();
    let inst_cockpit = inst.target(cockpit, 0).unwrap();
    let inst_seat = inst.target(pilot_seat, 0).unwrap();

    println!("instance engine: {}", inst_engine.path().unwrap());

    println!("instance cockpit: {}", inst_cockpit.path().unwrap());

    println!("instance seat: {}", inst_seat.path().unwrap());

    // Output:
    //  instance engine: ::my_spaceship::Engine
    //  instance cockpit: ::my_spaceship::Cockpit
    //  instance seat: ::my_spaceship::Cockpit::PilotSeat
}

#[cfg(feature = "flecs_nightly_tests")]
#[test]
fn test() {
    let output_capture = OutputCapture::capture().unwrap();
    main();
    output_capture.test("prefab_slots".to_string());
}
