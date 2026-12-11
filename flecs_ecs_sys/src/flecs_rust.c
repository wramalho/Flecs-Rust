// On Windows, prevent winsock.h from being included by windows.h
// This must be defined before any Windows headers are included
#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#endif

#include "flecs_rust.h"
/* This uses internals from flecs which aren't in the header. */
#include "flecs.c"

int32_t ecs_rust_rel_count(
    const ecs_world_t *world,
    ecs_id_t id,
    ecs_table_t* table)
{
    ecs_check(world != NULL, ECS_INVALID_PARAMETER, NULL);

    if (!table) return -1;

    flecs_poly_assert(world, ecs_world_t);
    ecs_assert(id != 0, ECS_INVALID_PARAMETER, NULL);

    ecs_component_record_t *cr = flecs_components_get(world, id);
    if (!cr) {
        return -1;
    }
    ecs_table_record_t *tr = ecs_table_cache_get(&cr->cache, table);
    if (!tr) {
        return -1;
    }
    return tr->count;
error:
    return -1;
}


ecs_entity_t ecs_rust_get_typeid(
    const ecs_world_t *world,
    ecs_id_t id,
    const ecs_component_record_t* idr)     
{
    ecs_check(world != NULL, ECS_INVALID_PARAMETER, NULL);
    const ecs_type_info_t *ti = ecs_rust_get_type_info_from_record(world, id, idr);
    if (ti) {
        ecs_assert(ti->component != 0, ECS_INTERNAL_ERROR, NULL);
        return ti->component;
    }
error:
    return 0;
} 

const ecs_type_info_t* ecs_rust_get_type_info_from_record(
    const ecs_world_t *world,
    ecs_id_t id,
    const ecs_component_record_t* idr)
{
    ecs_check(world != NULL, ECS_INVALID_PARAMETER, NULL);
    ecs_check(id != 0, ECS_INVALID_PARAMETER, NULL);

    if (!idr && ECS_IS_PAIR(id)) {
        world = ecs_get_world(world);
        idr = flecs_components_get(world,
            ecs_pair(ECS_PAIR_FIRST(id), EcsWildcard));
        if (!idr || !idr->type_info) {
            idr = NULL;
        }
        if (!idr) {
            ecs_entity_t first = ecs_pair_first(world, id);
            if (!first || !ecs_has_id(world, first, EcsPairIsTag)) {
                idr = flecs_components_get(world,
                    ecs_pair(EcsWildcard, ECS_PAIR_SECOND(id)));
                if (!idr || !idr->type_info) {
                    idr = NULL;
                }
            }
        }
    }

    if (idr) {
        return idr->type_info;
    } else if (!(id & ECS_ID_FLAGS_MASK)) {
        world = ecs_get_world(world);
        return flecs_type_info_get(world, id);
    }
error:
    return NULL;
}

/* Whether set() default constructs a component that it adds, before it assigns
 * the value, as set() does in the C++ API. That needs a constructor that makes a
 * value (for Rust types: the type implements Default; flecs_default_ctor only
 * zero-fills), and is only worth it when something sees the component while it
 * is added: an on_add hook or an OnAdd observer. Otherwise the value is moved
 * into the component before any hook or observer runs (world->set_value). */
/* Whether an OnAdd observer may see component while it is added. Like
 * flecs_id_flags_get, without the flags that it adds for other reasons
 * (inheritance), which would make every set() of such a component construct. */
static
bool flecs_rust_on_add_observed(
    ecs_world_t *world,
    ecs_id_t component)
{
    ecs_flags32_t f = flecs_component_get_flags(world, component);
    f |= flecs_component_get_flags(world, EcsAny);

    if (ECS_IS_PAIR(component)) {
        ecs_entity_t first = ECS_PAIR_FIRST(component);
        ecs_entity_t second = ECS_PAIR_SECOND(component);
        f |= flecs_component_get_flags(world, ecs_pair(first, EcsWildcard));
        f |= flecs_component_get_flags(world, ecs_pair(EcsWildcard, second));
        f |= flecs_component_get_flags(world,
            ecs_pair(EcsWildcard, EcsWildcard));
    } else {
        f |= flecs_component_get_flags(world, EcsWildcard);
    }

    return (f & EcsIdHasOnAdd) != 0;
}

static
bool flecs_rust_set_constructs(
    ecs_world_t *world,
    ecs_id_t component,
    const ecs_type_info_t *ti)
{
    ecs_xtor_t ctor = ti->hooks.ctor;
    if (!ctor || ctor == flecs_default_ctor) {
        return false;
    }

    if (ti->hooks.on_add) {
        return true;
    }

    return flecs_rust_on_add_observed(world, component);
}

/* Like flecs_ensure but adds new components WITHOUT constructor.
 * Mirrors flecs_ensure's fast paths (component_map for low IDs, sparse
 * handling) with the single difference: flecs_add_id_w_record(emplace_id=component).
 * We don't modify upstream flecs_ensure because "ensure" semantically implies
 * construction. We can't use ecs_emplace_id because it debug-asserts no
 * on_replace (that assert protects the emplace public API where no new_ptr
 * is available, but we DO have new_ptr so it doesn't apply).
 *
 * A new component never exposes uninitialized memory: it is either default
 * constructed (flecs_rust_set_constructs), or new_ptr is moved into it before its
 * on_add hooks and OnAdd observers run. *value_moved tells which: when it is set,
 * dst.ptr owns the value and the caller must not drop or write it; otherwise
 * dst.ptr holds a valid value that the caller replaces. The caller can't derive
 * this from the table of the entity: adding a DontFragment component doesn't
 * change it. */
static
flecs_component_ptr_t flecs_rust_ensure(
    ecs_world_t *world,
    ecs_entity_t entity,
    ecs_id_t component,
    ecs_record_t *r,
    ecs_size_t size,
    const void *new_ptr,
    bool *value_moved)
{
    flecs_component_ptr_t dst = {0};
    *value_moved = false;

    ecs_assert(r != NULL, ECS_INTERNAL_ERROR, NULL);

    ecs_component_record_t *cr = NULL;
    ecs_table_t *table = r->table;
    ecs_assert(table != NULL, ECS_INTERNAL_ERROR, NULL);

    if (component < FLECS_HI_COMPONENT_ID) {
        int16_t column_index = table->component_map[component];
        if (column_index > 0) {
            ecs_column_t *column = &table->data.columns[column_index - 1];
            ecs_assert(column->ti->size == size, ECS_INTERNAL_ERROR, NULL);
            dst.ptr = ECS_ELEM(column->data, size, ECS_RECORD_TO_ROW(r->row));
            dst.ti = column->ti;
            return dst;
        } else if (column_index < 0) {
            column_index = flecs_ito(int16_t, -column_index - 1);
            const ecs_table_record_t *tr = &table->_->records[column_index];
            cr = tr->hdr.cr;
            if (cr->flags & EcsIdSparse) {
                dst.ptr = flecs_component_sparse_get(
                    world, cr, r->table, entity);
                dst.ti = cr->type_info;
                ecs_assert(dst.ti->size == size, ECS_INTERNAL_ERROR, NULL);
                return dst;
            }
        }
    } else {
        cr = flecs_components_get(world, component);
        dst = flecs_get_component_ptr(
            world, table, ECS_RECORD_TO_ROW(r->row), cr);

        if (dst.ptr && (table->flags & EcsTableHasDerived)) {
            /* If the table only stores a component that inherits from the
             * requested component, add the requested component instead. */
            const ecs_table_record_t *tr = flecs_component_get_table(cr, table);
            if (tr && flecs_table_record_is_inherited(table, tr)) {
                dst.ptr = NULL;
            }
        }

        if (dst.ptr) {
            ecs_assert(dst.ti->size == size, ECS_INTERNAL_ERROR, NULL);
            return dst;
        }
    }

    /* Tables don't contain DontFragment components. flecs_ensure can add one again,
     * which returns the existing value; here that would lose track of the value. */
    if (!cr) {
        cr = flecs_components_get(world, component);
    }
    if (cr && (cr->flags & EcsIdDontFragment)) {
        dst.ptr = flecs_component_sparse_get(world, cr, table, entity);
        if (dst.ptr) {
            dst.ti = cr->type_info;
            ecs_assert(dst.ti->size == size, ECS_INTERNAL_ERROR, NULL);
            return dst;
        }
    }

    /* Entity doesn't have component: add it WITHOUT constructor (emplace), with
     * the value moved in before hooks and observers run, or default construct
     * it (see flecs_rust_set_constructs).
     * EcsParent is always default-constructed, because the non-fragmenting child
     * move hooks read Parent.value during the add itself. */
    if (!cr) {
        cr = flecs_components_ensure(world, component);
    }
    const ecs_type_info_t *ti = cr->type_info;
    ecs_assert(ti != NULL, ECS_INVALID_PARAMETER,
        "provided component is not a type");

    ecs_id_t emplace_id = component;
    if (component == ecs_id(EcsParent) ||
        flecs_rust_set_constructs(world, component, ti))
    {
        emplace_id = 0;
    }

    /* Nested set()s in hooks of this add save and restore it too. */
    const void *prev_value = world->set_value.value;
    ecs_entity_t prev_entity = world->set_value.entity;
    ecs_id_t prev_component = world->set_value.component;
    if (emplace_id) {
        world->set_value.entity = entity;
        world->set_value.component = component;
        world->set_value.value = new_ptr;
    }

    flecs_add_id_w_record(world, entity, r, component, emplace_id);

    bool filled = emplace_id && !world->set_value.value;
    world->set_value.entity = prev_entity;
    world->set_value.component = prev_component;
    world->set_value.value = prev_value;

    /* Flush commands so the pointer we're fetching is stable */
    flecs_commands_end(world, world->stages[0]);
    flecs_commands_begin(world, world->stages[0]);

    ecs_assert(r->table != NULL, ECS_INTERNAL_ERROR, NULL);
    dst = flecs_get_component_ptr(
        world, r->table, ECS_RECORD_TO_ROW(r->row), cr);

    if (emplace_id) {
        if (!filled && dst.ptr) {
            /* No storage path saw the value (nothing read the component). */
            ecs_os_memcpy(dst.ptr, new_ptr, size);
            filled = true;
        }
        *value_moved = filled;
    }

    return dst;
}

/* Like flecs_defer_cpp_set, but a new component is not default constructed
 * unless flecs_rust_set_constructs says so. The value is copied into the
 * command, and *value_moved tells the caller that the command owns it. The
 * value is moved into the component when the command is flushed, before its
 * on_add hooks and OnAdd observers run (EcsCmdEmplace and world->set_value).
 * For an existing component the returned pointer is its current, valid value,
 * which the caller replaces. */
static
void* flecs_defer_rust_set(
    ecs_world_t *world,
    ecs_stage_t *stage,
    ecs_entity_t entity,
    ecs_id_t id,
    ecs_size_t size,
    const void *value,
    bool *value_moved)
{
    ecs_assert(value != NULL, ECS_INTERNAL_ERROR, NULL);
    ecs_assert(size != 0, ECS_INTERNAL_ERROR, NULL);
    *value_moved = false;

    ecs_record_t *r = flecs_entities_get(world, entity);
    flecs_component_ptr_t ptr = flecs_defer_get_existing(
        world, entity, r, id, size);
    /* A component with a queued remove is treated as new. */
    flecs_defer_skip_removed(stage, entity, id, &ptr);

    ecs_cmd_t *cmd = flecs_cmd_new_batched(stage, entity, NULL);
    ecs_assert(cmd != NULL, ECS_INTERNAL_ERROR, NULL);
    cmd->entity = entity;
    cmd->id = id;

    const ecs_type_info_t *ti = ptr.ti;
    ecs_check(ti != NULL, ECS_INVALID_PARAMETER,
        "provided component is not a type");
    ecs_assert(size == ti->size, ECS_INVALID_PARAMETER,
        "mismatching size specified for component in ensure/emplace/set");

    /* Trivial: no hooks and no OnSet observers, so no OnSet to emit. */
    bool trivial = id < FLECS_HI_COMPONENT_ID && !world->non_trivial_set[id];

    if (ptr.ptr) {
        /* Existing component: the caller assigns the value in place. */
        if (trivial) {
            /* Only make sure that a preceding remove command doesn't cause
             * the entity to end up without the component. */
            cmd->kind = EcsCmdAdd;
        } else {
            cmd->kind = EcsCmdAddModified;
            if (ti->hooks.on_replace) {
                flecs_invoke_replace_hook(
                    world, r->table, entity, id, ptr.ptr, value, ti, r->table);
            }
        }

        return ptr.ptr;
    }

    ptr.ptr = flecs_stack_alloc(&stage->cmd->stack, size, ti->alignment);
    ecs_os_memcpy(ptr.ptr, value, size);
    cmd->is._1.size = size;
    cmd->is._1.value = ptr.ptr;
    *value_moved = true;

    bool sees_add = ti->hooks.on_add || flecs_rust_on_add_observed(world, id);

    if (id == ecs_id(EcsParent) || flecs_rust_set_constructs(world, id, ti)) {
        /* EcsParent: see flecs_rust_ensure.
         * Default constructed when added, then the flush moves the value in
         * (move_dtor drops the default) and emits OnSet for EcsCmdSet. */
        if (trivial) {
            cmd->kind = EcsCmdEnsure;
        } else {
            bool is_dont_fragment =
                flecs_component_get_flags(world, id) & EcsIdDontFragment;
            cmd->kind = is_dont_fragment ? EcsCmdSetDontFragment : EcsCmdSet;
        }
    } else if (trivial && !sees_add) {
        /* Nothing reads the component while it is added, nor emits OnSet:
         * batched, and the flush copies the value into the new component. */
        cmd->kind = EcsCmdEnsure;
    } else {
        /* Added without constructor, with the value moved in before on_add
         * hooks and OnAdd observers run. */
        cmd->kind = EcsCmdEmplace;

        if (!trivial) {
            /* EcsCmdEmplace doesn't emit OnSet. Uses flecs_cmd_new (not
             * batched) so it's processed after the emplace in the main flush
             * loop. */
            ecs_cmd_t *mod_cmd = flecs_cmd_new(stage);
            if (mod_cmd) {
                mod_cmd->kind = EcsCmdModified;
                mod_cmd->id = id;
                mod_cmd->entity = entity;
            }
        }
    }

    return ptr.ptr;
error:
    return NULL;
}

/* Rust-optimized set: like ecs_cpp_set, but a new component is only default
 * constructed when something sees it while it is added (an on_add hook or an
 * OnAdd observer) and its type implements Default. Otherwise the value is moved
 * into the new component before any hook or observer runs, so none of them sees
 * uninitialized memory, and result.value_moved is set: the caller must then
 * forget its value instead of writing it. */
ecs_rust_set_t ecs_rust_set(
    ecs_world_t *world,
    ecs_entity_t entity,
    ecs_id_t id,
    const void *new_ptr,
    size_t size)
{
    ecs_check(world != NULL, ECS_INVALID_PARAMETER, NULL);
    ecs_check(ecs_is_alive(world, entity), ECS_INVALID_PARAMETER, NULL);

    bool deferred = ecs_is_stage(world);
    ecs_stage_t *stage = flecs_stage_from_world(&world);
    ecs_rust_set_t result;

    if (flecs_defer_cmd(stage, deferred)) {
        result.ptr = flecs_defer_rust_set(world, stage, entity, id,
            flecs_utosize(size), new_ptr, &result.value_moved);
        result.call_modified = false;
        result.world = NULL;
        result.stage = NULL;
        return result;
    }

    ecs_record_t *r = flecs_entities_get(world, entity);
    ecs_table_t *prev_table = r->table;
    flecs_component_ptr_t dst = flecs_rust_ensure(world, entity, id, r,
        flecs_uto(int32_t, size), new_ptr, &result.value_moved);

    result.ptr = dst.ptr;
    /* The command scope opened by flecs_defer_cmd stays open until the caller
     * has written the value: it must call flecs_commands_end(world, stage)
     * before ecs_modified_id, as the C++ API does. Flushing before the write
     * could move the entity and leave ptr dangling. */
    result.world = world;
    result.stage = stage;

    if (id < FLECS_HI_COMPONENT_ID) {
        if (!world->non_trivial_set[id]) {
            result.call_modified = false;
            goto done;
        }
    }

    /* Not deferring, so need to call modified after setting the component */
    result.call_modified = true;

    /* For a new component the old value is unspecified: with a moved value it
     * is the new value. The Rust hook skips components that didn't exist. */
    if (dst.ti->hooks.on_replace) {
        flecs_invoke_replace_hook(
            world, r->table, entity, id, dst.ptr, new_ptr, dst.ti, prev_table);
    }

done:
    return result;
error:
    return (ecs_rust_set_t){0};
}
ecs_get_ptr_t ecs_rust_get_sparse_id(
    const ecs_world_t *world,
    ecs_entity_t entity,
    ecs_id_t id,
    size_t size)
{
    ecs_check(world != NULL, ECS_INVALID_PARAMETER, NULL);
    flecs_assert_entity_valid(world, entity, "get_sparse");
    ecs_check(!ecs_id_is_wildcard(id), ECS_INVALID_PARAMETER,
        "cannot call get_sparse() with wildcard component '%s'",
            flecs_errstr(ecs_id_str(world, id)));
    ecs_check(ecs_id_is_valid(world, id), ECS_INVALID_PARAMETER, NULL);

    world = ecs_get_world(world);

    ecs_component_record_t *cr = flecs_components_get(world, id);
    if (!cr) {
        return ECS_GET_PTR_NULL;
    }

    ecs_check(cr->flags & EcsIdSparse, ECS_INVALID_PARAMETER,
        "cannot call get_sparse() for non-sparse component '%s' "
        "(use get()/get_mut())",
            flecs_errstr(ecs_id_str(world, id)));
    ecs_check(!(cr->flags & EcsIdOnInstantiateInherit), ECS_INVALID_PARAMETER,
        "cannot call get_sparse() for component '%s' with the "
        "(OnInstantiate, Inherit) trait (use get())",
            flecs_errstr(ecs_id_str(world, id)));
    ecs_assert(cr->sparse != NULL, ECS_INTERNAL_ERROR, NULL);

    return ECS_GET_PTR(
        flecs_sparse_get(cr->sparse, flecs_utosize(size), entity),
        cr, NULL, -1);
error:
    return ECS_GET_PTR_NULL;
}

size_t ecs_rust_sizeof_ecs_ref_t(void) {
    return sizeof(ecs_ref_t);
}

size_t ecs_rust_sizeof_ecs_map_t(void) {
    return sizeof(ecs_map_t);
}

size_t ecs_rust_sizeof_ecs_map_iter_t(void) {
    return sizeof(ecs_map_iter_t);
}

size_t ecs_rust_sizeof_ecs_stack_t(void) {
    return sizeof(ecs_stack_t);
}

size_t ecs_rust_sizeof_ecs_stack_cursor_t(void) {
    return sizeof(ecs_stack_cursor_t);
}

#ifdef FLECS_SCRIPT_ASYNC
int32_t ecs_rust_script_async_task_count(
    const ecs_world_t *world)
{
    world = ecs_get_world(world);
    const ecs_script_runtime_t *rt = world->stages[0]->runtime;
    return rt ? ecs_vec_count(&rt->async_tasks) : 0;
}
#endif
