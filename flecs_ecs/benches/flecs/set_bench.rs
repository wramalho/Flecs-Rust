use crate::common_bench::*;
use core::hint::black_box;

pub fn set(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("flecs");

    bench_loop_entities!(
        group,
        "set",
        ENTITY_COUNT
        ; (register_component_range, (C, 1, 1))
        ; (add_component_range, (C, 1, 1))
        ; (set_component_range, (C, 1, 1))
    );

    group.finish();
}

pub fn set_remove(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("flecs");

    bench_loop_entities!(
        group,
        "set_remove_1",
        ENTITY_COUNT
        ; (register_component_range, (C, 1, 1))
        ; // preparation
        ; (set_component_range, (C, 1, 1)), (remove_component_range, (C, 1, 1))
    );

    bench_loop_entities!(
        group,
        "set_remove_16",
        ENTITY_COUNT
        ; (register_component_range, (C, 1, 16))
        ; // preparation
        ; (set_component_range, (C, 1, 16)), (remove_component_range, (C, 1, 16))
    );

    bench_loop_entities!(
        group,
        "set_remove_32",
        ENTITY_COUNT
        ; (register_component_range, (C, 1, 32))
        ; // preparation
        ; (set_component_range, (C, 1, 32)), (remove_component_range, (C, 1, 32))
    );

    group.finish();
}

/// Plain data without `Default`: nothing to construct.
#[derive(Component)]
pub struct SetNewPod {
    pub v: u64,
}

/// Heap data with `Default`: default constructed only when `OnAdd` is observed.
#[derive(Component, Default)]
pub struct SetNewDefault {
    pub s: String,
}

/// Heap data without `Default`: the value is moved in before `OnAdd`.
#[derive(Component)]
pub struct SetNewNoDefault {
    pub s: String,
}

macro_rules! bench_set_new {
    ($group:expr, $name:literal, $T:ty, $make:expr) => {
        for observed in [false, true] {
            for deferred in [false, true] {
                let world = World::new();
                if observed {
                    world
                        .observer::<flecs::OnAdd, ()>()
                        .with(<$T>::id())
                        .each_entity(|e, _| {
                            black_box(e);
                        });
                }
                let e = world.entity().id();
                let name = format!(
                    "set_new_{}_{}_{}",
                    $name,
                    if observed { "on_add" } else { "plain" },
                    if deferred { "deferred" } else { "now" }
                );
                $group.bench_function(name, |b| {
                    b.iter(|| {
                        if deferred {
                            world.defer(|stage| {
                                world
                                    .entity_from_id(e)
                                    .mut_current_stage(stage)
                                    .set(black_box($make));
                            });
                        } else {
                            world.entity_from_id(e).set(black_box($make));
                        }
                        world.entity_from_id(e).remove(<$T>::id());
                    });
                });
            }
        }
    };
}

/// `set()` of a component the entity doesn't have, then remove: the add path,
/// with and without an `OnAdd` observer, immediate and deferred.
pub fn set_new(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("flecs");
    bench_set_new!(group, "pod", SetNewPod, SetNewPod { v: 7 });
    bench_set_new!(
        group,
        "default",
        SetNewDefault,
        SetNewDefault {
            s: String::from("value")
        }
    );
    bench_set_new!(
        group,
        "no_default",
        SetNewNoDefault,
        SetNewNoDefault {
            s: String::from("value")
        }
    );
    group.finish();
}
