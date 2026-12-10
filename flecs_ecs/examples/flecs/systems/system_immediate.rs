use crate::z_ignore_test_common::*;

use flecs_ecs::prelude::*;

// When an application calls world.progress(), the world is put in readonly mode.
// This ensures that systems (on multiple threads) can safely iterate
// components, without having to worry about components moving around while
// they're being read. This has as side effect that any operations (like adding
// or removing components) are not visible until the end of the frame (see the
// sync_point example for more details).
// Sometimes this is not what you want, and you need a change to be visible
// immediately. For these use cases, applications can use a no_readonly system.
// This temporarily takes the world out of readonly mode, so a system can make
// changes that are directly visible.
// Because they mutate the world directly, no_readonly systems are never ran on
// more than one thread, and no other systems are ran at the same time.

#[derive(Component)]
struct Waiter;

#[derive(Component)]
struct Plate;

fn main() {
    let world = World::new();

    // Create query to find all waiters without a plate
    let mut q_waiter = world
        .query::<()>()
        .with(Waiter)
        .without((Plate, id::<flecs::Wildcard>()))
        .build();

    // System that assigns plates to waiter. By making this system no_readonly
    // plate assignments are assigned directly (not deferred) to waiters, which
    // ensures that we won't assign plates to the same waiter more than once.
    world
        .system_named::<()>("AssignPlate")
        .with(Plate)
        .without((Waiter, id::<flecs::Wildcard>()))
        .immediate(true)
        .each_iter(move |mut it, index, plate| {
            let world = it.world();
            let plate = it.entity(index);

            // Find an available waiter
            if let Some(waiter) = q_waiter.try_first_entity() {
                // An available waiter was found, assign a plate to it so
                // that the next plate will no longer find it. Operations on
                // the actual world (it.real_world()) apply immediately, which
                // is allowed in an immediate system for entities that are not
                // being iterated.
                waiter
                    .mut_current_stage(it.real_world())
                    .add((Plate, plate));

                // The plate is the entity being iterated: moving it to another
                // table now would break the iterator, so this goes through the
                // stage (the default for entities from `it`) and is applied
                // when the system finishes.
                plate.add((Waiter, waiter));

                println!("Assigned {} to {}!", waiter.name(), plate.name());
            }
        });

    let waiter_1 = world.entity_named("waiter_1").add(Waiter);
    world.entity_named("waiter_2").add(Waiter);
    world.entity_named("waiter_3").add(Waiter);

    world.entity_named("plate_1").add(Plate);
    let plate_2 = world.entity_named("plate_2").add(Plate);
    world.entity_named("plate_3").add(Plate);

    waiter_1.add((Plate, plate_2));
    plate_2.add((Waiter, waiter_1));

    // run systems
    world.progress();

    // Output:
    //  Assigned waiter_3 to plate_1!
    //  Assigned waiter_2 to plate_3!
}

#[cfg(feature = "flecs_nightly_tests")]
#[test]
#[ignore = "todo fix"]
fn test() {
    let output_capture = OutputCapture::capture().unwrap();
    main();
    output_capture.test("system_no_readonly".to_string());
}
