#include "flecs.h"

typedef struct ecs_rust_set_t {
    void *ptr;
    bool call_modified;
    bool is_new;
    /* Non-NULL when not deferred: call flecs_commands_end(world, stage)
     * after writing *ptr and before ecs_modified_id. */
    ecs_world_t *world;
    ecs_stage_t *stage;
} ecs_rust_set_t;

FLECS_API
    int32_t ecs_rust_rel_count(
    const ecs_world_t *world,
    ecs_id_t id,
    ecs_table_t* table);

FLECS_API
ecs_entity_t ecs_rust_get_typeid(
    const ecs_world_t *world,
    ecs_id_t id,
    const ecs_component_record_t* idr);

FLECS_API
const ecs_type_info_t* ecs_rust_get_type_info_from_record(
    const ecs_world_t *world,
    ecs_id_t id,
    const ecs_component_record_t* idr);

FLECS_API
ecs_rust_set_t ecs_rust_set(
    ecs_world_t *world,
    ecs_entity_t entity,
    ecs_id_t id,
    const void *new_ptr,
    size_t size);

/* Fast path for compile-time-known sparse / dont_fragment components without
 * the (OnInstantiate, Inherit) trait. Mirrors ecs_get_sparse_id() but returns
 * an ecs_get_ptr_t so lock-target info is available under
 * FLECS_MUT_ALIAS_LOCKS. */
FLECS_API
ecs_get_ptr_t ecs_rust_get_sparse_id(
    const ecs_world_t *world,
    ecs_entity_t entity,
    ecs_id_t id,
    size_t size);

/* ABI guards: C-side sizeof for structs with FLECS_DEBUG-gated fields, so the
 * Rust side can assert its bindings match the compiled profile. */
FLECS_API size_t ecs_rust_sizeof_ecs_ref_t(void);
FLECS_API size_t ecs_rust_sizeof_ecs_map_t(void);
FLECS_API size_t ecs_rust_sizeof_ecs_map_iter_t(void);
FLECS_API size_t ecs_rust_sizeof_ecs_stack_t(void);
FLECS_API size_t ecs_rust_sizeof_ecs_stack_cursor_t(void);

/* [flecs-rust] World defer mode (removed from the Flecs 4.2 core). While the
 * world is deferred, operations passed the world are queued on stage 0 and
 * flushed by the outermost ecs_rust_defer_end(). Stages always queue; for them
 * begin/end are no-ops that return false. */
FLECS_API
bool ecs_rust_defer_begin(ecs_world_t *world);

FLECS_API
bool ecs_rust_defer_end(ecs_world_t *world);

FLECS_API
bool ecs_rust_is_deferred(const ecs_world_t *world);

FLECS_API
bool ecs_rust_is_defer_suspended(const ecs_world_t *world);

FLECS_API
void ecs_rust_defer_suspend(ecs_world_t *world);

FLECS_API
void ecs_rust_defer_resume(ecs_world_t *world);

/* [flecs-rust] Id that ecs_entity_init() adds to new entities (Rust
 * World::with / EntityView::with). Returns the previous id. */
FLECS_API
ecs_id_t ecs_rust_set_with(ecs_world_t *world, ecs_id_t id);

FLECS_API
ecs_id_t ecs_rust_get_with(const ecs_world_t *world);

/* [flecs-rust] World handle to expose to iterator callbacks (Flecs 4.1
 * semantics): the stage while readonly or on a non-main stage, otherwise the
 * actual world. */
FLECS_API
ecs_world_t* ecs_rust_iter_world(const ecs_iter_t *it);
