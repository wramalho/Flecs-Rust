//! Keeps borrowed component storage in place while user code runs.
//!
//! Flecs executes operations on the world immediately; only operations on a
//! stage are queued. While a closure holds references into a table (`get`,
//! column guards, entity slices), a structural change to that table through a
//! captured world handle would move or free the referenced data. Locking the
//! table turns such a change into a Flecs `LOCKED_STORAGE` error (checked in
//! all builds by this fork) instead of a dangling reference. Operations through
//! a stage are queued and unaffected.

use crate::core::*;
use crate::sys;

const INLINE_TABLES: usize = 8;

/// Locks a set of tables for as long as the guard lives, also when the user
/// closure unwinds. Implementation detail of the borrow guards.
#[doc(hidden)]
pub struct StorageLock {
    world: *mut sys::ecs_world_t,
    inline: [*mut sys::ecs_table_t; INLINE_TABLES],
    len: usize,
    spill: alloc::vec::Vec<*mut sys::ecs_table_t>,
}

impl StorageLock {
    /// Creates an empty lock set for the (actual) world of `world`, which may
    /// be a stage.
    pub(crate) fn new<'a>(world: impl WorldProvider<'a>) -> Self {
        Self {
            world: world.world().real_world().world_ptr_mut(),
            inline: [core::ptr::null_mut(); INLINE_TABLES],
            len: 0,
            spill: alloc::vec::Vec::new(),
        }
    }

    fn contains(&self, table: *mut sys::ecs_table_t) -> bool {
        self.inline[..self.len].contains(&table) || self.spill.contains(&table)
    }

    /// Locks `table` (once, however often it is passed).
    pub(crate) fn lock_table(&mut self, table: *mut sys::ecs_table_t) {
        if table.is_null() || self.contains(table) {
            return;
        }
        // SAFETY: `world` is the live actual world and `table` one of its tables.
        unsafe { sys::ecs_table_lock(self.world, table) };
        if self.len < INLINE_TABLES {
            self.inline[self.len] = table;
            self.len += 1;
        } else {
            self.spill.push(table);
        }
    }

    /// Locks the table of `entity` and, for inherited components, the tables
    /// of its `IsA` bases.
    pub(crate) fn lock_entity(&mut self, entity: sys::ecs_entity_t) {
        self.lock_entity_depth(entity, 0);
    }

    fn lock_entity_depth(&mut self, entity: sys::ecs_entity_t, depth: u32) {
        // Same bound as flecs' own IsA traversal (ECS_MAX_RECURSION).
        if depth > 512 {
            return;
        }
        // SAFETY: `world` is a live world; a dead entity yields a null record.
        let record = unsafe { sys::ecs_record_find(self.world, entity) };
        if record.is_null() {
            return;
        }
        let table = unsafe { (*record).table };
        if table.is_null() || self.contains(table) {
            return;
        }
        self.lock_table(table);
        if unsafe { sys::flecs_table_flags(table) } & sys::EcsTableHasIsA == 0 {
            return;
        }
        let mut index = 0;
        loop {
            // SAFETY: `world` is live; out-of-range indices return 0.
            let base = unsafe { sys::ecs_get_target(self.world, entity, ECS_IS_A, index) };
            if base == 0 {
                break;
            }
            self.lock_entity_depth(base, depth + 1);
            index += 1;
        }
    }
}

impl Drop for StorageLock {
    fn drop(&mut self) {
        for &table in self.inline[..self.len].iter().chain(self.spill.iter()) {
            // SAFETY: every table was locked on this world by `lock_table`.
            unsafe { sys::ecs_table_unlock(self.world, table) };
        }
    }
}
