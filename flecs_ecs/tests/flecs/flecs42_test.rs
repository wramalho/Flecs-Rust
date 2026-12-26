//! Regression tests for behavior changes introduced by Flecs 4.2.0.
//!
//! Each test documents one behavior that the Rust test suite did not cover
//! before the upgrade. See `FORK.md` for the stage model used by this fork:
//! operations on the world execute immediately, operations on a stage are
//! queued and merged when the stage scope ends.

use crate::common_test::*;

#[derive(Component)]
struct StructuralA {
    value: i32,
}

#[derive(Component)]
struct StructuralB;

/// Flecs 4.2 locks the table while an `OnAdd` hook runs. A structural change
/// to the same entity through the world handle therefore aborts with
/// `LOCKED_STORAGE`. Routing the change through the hook's stage would queue
/// it instead.
#[test]
#[should_panic(expected = "flecs abort")]
fn hook_on_add_structural_change_via_world_panics() {
    let world = World::new();
    let _guard = FlecsPanicAbortGuard::install();

    world.component::<StructuralB>();

    world.component::<StructuralA>().on_add(|e, _| {
        // `e.world()` is the hook's stage; `real_world()` is the world handle.
        // Adding through the world is immediate and hits the locked table.
        e.world()
            .real_world()
            .entity_from_id(e.id())
            .add(StructuralB::id());
    });

    world.entity().set(StructuralA { value: 1 });
}

/// An `OnAdd` observer may change the world through its iterator stage. The
/// change is queued and applied before `set()` returns.
#[test]
fn observer_on_add_structural_change_via_stage_applies() {
    let world = World::new();

    world
        .observer::<flecs::OnAdd, ()>()
        .with(StructuralA::id())
        .each_iter(|it, i, ()| {
            // `it.entity(i)` is bound to the observer's stage.
            it.entity(i).add(StructuralB::id());
        });

    let e = world.entity().set(StructuralA { value: 1 });

    assert!(e.has(StructuralB::id()));
}

/// Inside one deferred scope, two `ecs_ensure_id` calls for the same entity and
/// component return the same command-buffer pointer (Flecs 4.2 reuses the
/// pending command; 4.1 allocated a new slot per call).
#[test]
fn ensure_twice_returns_same_pointer() {
    let world = World::new();
    world.component::<Position>();

    let e = world.entity();
    let position_id = *world.component_id::<Position>();

    let (first, second) = world.defer(|stage| {
        // SAFETY: `stage` is a live stage of `world`, and `position_id` with
        // `size_of::<Position>()` describes the registered `Position` type, so
        // `ecs_ensure_id` returns valid pointers to `Position`-sized slots.
        unsafe {
            let world_ptr = stage.world_ptr_mut();
            let first = flecs_ecs::sys::ecs_ensure_id(
                world_ptr,
                *e.id(),
                position_id,
                core::mem::size_of::<Position>(),
            );
            let second = flecs_ecs::sys::ecs_ensure_id(
                world_ptr,
                *e.id(),
                position_id,
                core::mem::size_of::<Position>(),
            );

            assert!(!first.is_null());
            assert_eq!(first, second);

            // Writing through the shared slot is what `ensure` is for; the
            // deferred ensure copies the value into the entity on merge.
            *(first as *mut Position) = Position { x: 10, y: 20 };

            (first, second)
        }
    });

    assert_eq!(first, second);
    assert!(e.has(Position::id()));
    let value = e.get::<&Position>(|pos| (pos.x, pos.y));
    assert_eq!(value, (10, 20));
}

#[derive(Component)]
struct NonFragmentingSource {
    value: i32,
}

#[derive(Component, Default)]
struct FragmentingTarget {
    value: i32,
}

/// A `DontFragment` component may only have `(With, X)` when `X` is also
/// `DontFragment`. Flecs aborts when such a trait is added.
#[test]
#[should_panic(expected = "flecs abort")]
#[cfg(debug_assertions)]
fn dont_fragment_with_target_must_be_dont_fragment() {
    let world = World::new();
    let _guard = FlecsPanicAbortGuard::install();

    world
        .component::<NonFragmentingSource>()
        .add_trait::<flecs::DontFragment>();

    // `FragmentingTarget` is not DontFragment, so registering the `With`
    // trait aborts.
    world
        .component::<NonFragmentingSource>()
        .add_trait::<(flecs::With, FragmentingTarget)>();
}

/// An observer term traversing `up(ChildOf)` receives the event for a child
/// when the component is set on the parent. The event does not reach
/// unrelated entities.
#[test]
fn observer_up_term_receives_event_from_parent() {
    let world = World::new();

    let hits = alloc::rc::Rc::new(core::cell::RefCell::new(Vec::new()));
    let hits_clone = hits.clone();

    world
        .observer::<flecs::OnSet, &Position>()
        .term_at(0)
        .self_()
        .up()
        .each_iter(move |it, i, _pos| {
            hits_clone.borrow_mut().push(*it.entity_id(i));
        });

    let parent = world.entity();
    let child = world.entity().child_of(parent);
    let unrelated = world.entity();

    parent.set(Position { x: 10, y: 20 });

    let hits = hits.borrow();
    assert!(
        hits.contains(&*child.id()),
        "observer traversing up(ChildOf) did not fire for the child"
    );
    assert!(
        !hits.contains(&*unrelated.id()),
        "observer fired for an unrelated entity"
    );
}

/// Iterating the children of the `Wildcard` or `Any` builtin entity visits
/// nothing, even when the world contains a real hierarchy.
#[test]
fn children_of_wildcard_is_empty() {
    let world = World::new();

    let parent = world.entity();
    world.entity().child_of(parent);

    let mut wildcard_count = 0;
    world.entity_from_id(*flecs::Wildcard).each_child(|_| {
        wildcard_count += 1;
    });
    assert_eq!(wildcard_count, 0);

    let mut any_count = 0;
    world.entity_from_id(*flecs::Any).each_child(|_| {
        any_count += 1;
    });
    assert_eq!(any_count, 0);
}

/// An `OnAdd` observer for `(ChildOf, Wildcard)` fires for an entity created
/// with the Parent-hierarchy constructor (`ecs_new_w_parent`), which forwards
/// an `OnAdd` event for the `(ChildOf, parent)` pair.
#[test]
fn child_created_with_parent_emits_childof_event() {
    let world = World::new();

    let last_child = alloc::rc::Rc::new(core::cell::Cell::new(0u64));
    let last_child_clone = last_child.clone();

    world
        .observer::<flecs::OnAdd, ()>()
        .with((flecs::ChildOf, flecs::Wildcard))
        .each_iter(move |it, i, ()| {
            last_child_clone.set(*it.entity_id(i));
        });

    let parent = world.entity();
    let child = world.entity_with_parent(parent);

    assert_eq!(
        last_child.get(),
        *child.id(),
        "OnAdd observer for (ChildOf, Wildcard) did not fire for a Parent-hierarchy child"
    );
}

/// A query with a variable target finds the pairs of an entity whose id was
/// recycled. The component record of `(R, target)` is freed when the target is
/// deleted, and the next entity with that id makes the same pair id again, with
/// a record elsewhere: Flecs 4.2.0 kept the freed record in the query and went on
/// reading it, so the query found nothing. This fork carries Flecs' later fix (the
/// iterator holds the records).
#[test]
fn query_finds_the_pairs_of_a_recycled_target() {
    #[derive(Component)]
    struct R;
    #[derive(Component)]
    struct Value(i32);

    let world = World::new();
    for cached in [false, true] {
        let mut builder = world.query::<&Value>();
        builder.with(R).second().set_var("$target");
        if cached {
            builder.set_cached();
        }
        let query = builder.build();
        let target_var = query.find_var("target").unwrap();
        let found = |target: Entity| {
            let mut values = Vec::new();
            query
                .iterable()
                .set_var(target_var, target)
                .each(|value| values.push(value.0));
            values
        };

        let first = world.entity().id();
        let other = world.entity().id();
        let in_first = world.entity().set(Value(1)).add((R, first)).id();
        let in_other = world.entity().set(Value(2)).add((R, other)).id();
        assert_eq!(found(first), [1], "cached: {cached}");

        // The record of `(R, other)` is freed last, so the next pair takes its memory and
        // the one of `(R, first)` stays free, with its old contents.
        world.entity_from_id(in_first).destruct();
        world.entity_from_id(first).destruct();
        world.entity_from_id(in_other).destruct();
        world.entity_from_id(other).destruct();
        let recycled = loop {
            let entity = world.entity().id();
            if *entity as u32 == *first as u32 {
                break entity;
            }
        };
        assert_ne!(recycled, first, "a new generation of the same id");
        world.entity().set(Value(3)).add((R, recycled));
        assert_eq!(found(recycled), [3], "cached: {cached}");
    }
}
