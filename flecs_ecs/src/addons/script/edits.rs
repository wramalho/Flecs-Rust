//! Source-preserving script edits ([`sys::ecs_script_edits_new`] and friends),
//! finding the statement that declared an entity
//! ([`sys::ecs_script_entity_source`], [`sys::ecs_script_entity_owner`]) and
//! the undo history of managed scripts ([`sys::ecs_script_undo`]).

use core::ffi::{CStr, c_char, c_void};
use core::marker::PhantomData;
use core::ptr::NonNull;

use flecs_ecs::core::*;
use flecs_ecs::sys;

use super::{Script, ScriptEntityView};

extern crate alloc;
use alloc::string::String;

/// Where a script statement is in the source code. See
/// [`Script::entity_source`] and [`ScriptEntityView::entity_source`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptSource {
    /// Byte offset of the first character of the statement in the code.
    pub offset: usize,
    /// Number of bytes the statement occupies.
    pub length: usize,
    /// Line of the first character (1 based).
    pub line: u32,
    /// Column of the first character (1 based).
    pub column: u32,
    /// Whether the statement is followed by a `{ }` scope.
    pub has_scope: bool,
    /// The template whose body holds the statement, when the entity was
    /// created by a template: editing the statement changes every instance.
    pub template: Option<Entity>,
    /// The text of the statement.
    pub text: String,
}

/// Reads the source of `entity` in `script`.
///
/// # Safety
///
/// `script` must point to a valid, parsed script.
unsafe fn entity_source(script: *const sys::ecs_script_t, entity: Entity) -> Option<ScriptSource> {
    // SAFETY: zero is a valid value of this plain C struct.
    let mut source: sys::ecs_script_source_t = unsafe { core::mem::zeroed() };
    // SAFETY: `script` is valid (caller), and `source` is a valid out pointer.
    if !unsafe { sys::ecs_script_entity_source(script, *entity, &mut source) } {
        return None;
    }
    let offset = usize::try_from(source.offset).ok()?;
    let length = usize::try_from(source.length).ok()?;
    // SAFETY: the script code is a null-terminated string, and the source
    // offsets are byte offsets into it.
    let code = unsafe { CStr::from_ptr((*script).code) }.to_bytes();
    let text = code.get(offset..offset.checked_add(length)?)?;
    Some(ScriptSource {
        offset,
        length,
        line: source.line as u32,
        column: source.column as u32,
        has_scope: source.has_scope,
        template: (source.template_ != 0).then(|| Entity::new(source.template_)),
        text: String::from_utf8_lossy(text).into_owned(),
    })
}

/// Copies a C string, `None` when it is null.
///
/// # Safety
///
/// `ptr` must be null or a valid, null-terminated string.
unsafe fn c_string(ptr: *const c_char) -> Option<String> {
    // SAFETY: as documented above.
    (!ptr.is_null()).then(|| {
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    })
}

/// Which script an edit set edits, and how to know it is still that script.
enum Target {
    /// A [`Script`], borrowed by the edit set, so it can't be freed or
    /// changed while the edit set lives.
    Unmanaged,
    /// A managed script entity. Updating or reloading it replaces its parsed
    /// script, which the recorded edits point into, so every operation first
    /// checks that the entity still has the same parsed script with the same
    /// code.
    Managed {
        entity: sys::ecs_entity_t,
        code: String,
    },
}

/// A set of pending edits to a script's source code.
///
/// Edits are keyed by entity (and component) and are turned into new source
/// code by [`ScriptEdits::apply`]. Only the edited statements change; comments,
/// whitespace and everything else are kept byte for byte. The script must have
/// been evaluated, so that Flecs knows which statement declared each entity.
///
/// Typical use: record edits while the user edits the scene, then pass the
/// result of [`ScriptEdits::apply`] to [`ScriptEntityView::reload`], which also
/// adds the old code to the undo history ([`ScriptEntityView::undo`]).
///
/// An edit set of a managed script stops working once the script is updated
/// or reloaded: every operation then fails, as the recorded edits point into
/// the old code.
///
/// # See also
///
/// * C API: `ecs_script_edits_new`
pub struct ScriptEdits<'a> {
    edits: NonNull<sys::ecs_script_edits_t>,
    script: *mut sys::ecs_script_t,
    world: WorldRef<'a>,
    target: Target,
    _marker: PhantomData<*const ()>,
}

impl Drop for ScriptEdits<'_> {
    fn drop(&mut self) {
        // SAFETY: `edits` was created by `ecs_script_edits_new` and is freed
        // once; freeing it does not read the script.
        unsafe { sys::ecs_script_edits_free(self.edits.as_ptr()) };
    }
}

impl<'a> ScriptEdits<'a> {
    /// Creates an edit set for `script`.
    ///
    /// # Safety
    ///
    /// `script` must be a valid, parsed script of `world`, which stays valid as
    /// long as `target` says it does.
    unsafe fn new(
        script: *mut sys::ecs_script_t,
        world: WorldRef<'a>,
        target: Target,
    ) -> Option<Self> {
        // SAFETY: `script` is valid (caller).
        let edits = unsafe { sys::ecs_script_edits_new(script) };
        NonNull::new(edits).map(|edits| ScriptEdits {
            edits,
            script,
            world,
            target,
            _marker: PhantomData,
        })
    }

    /// Whether the script the edits were recorded for is still there.
    fn valid(&self) -> bool {
        match &self.target {
            Target::Unmanaged => true,
            Target::Managed { entity, code } => {
                managed_script(self.world, *entity) == Some(self.script)
                    // SAFETY: the script is the live parsed script of the
                    // entity (checked above), with null-terminated code.
                    && unsafe { CStr::from_ptr((*self.script).code) }.to_bytes()
                        == code.as_bytes()
            }
        }
    }

    /// Runs `op` on the edit set if the script is still valid.
    fn run(&mut self, op: impl FnOnce(*mut sys::ecs_script_edits_t) -> i32) -> bool {
        if !self.valid() {
            return false;
        }
        let _script_call = super::script_call_guard();
        op(self.edits.as_ptr()) == 0
    }

    /// Sets the value of component `T` of `entity` in the script.
    ///
    /// When the entity's scope already has a statement for `T`, only its value
    /// is replaced, in the same style (named or positional). Otherwise a
    /// `T: {...}` statement is added to the scope. `T` needs reflection data
    /// (`#[flecs(meta)]` or members) to be written.
    ///
    /// When `entity` was created by a template, this edits the template body,
    /// which changes every instance (see [`ScriptSource::template`]).
    ///
    /// # Returns
    ///
    /// Whether the edit was recorded.
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_edits_set`
    pub fn set<T: ComponentId + DataComponent>(
        &mut self,
        entity: impl Into<Entity>,
        value: &T,
    ) -> bool {
        let entity = *entity.into();
        let component = T::entity_id(self.world);
        // SAFETY: `edits` is valid, `value` points to a live `T`, the type of
        // `component`, for the call.
        self.run(|edits| unsafe {
            sys::ecs_script_edits_set(
                edits,
                entity,
                component,
                (value as *const T).cast::<c_void>(),
            )
        })
    }

    /// Sets the value of a component (or pair) of `entity` to the expression
    /// `expr`, written to the script as is (for example `{10, 20}`). The
    /// expression is not checked.
    ///
    /// # Returns
    ///
    /// Whether the edit was recorded.
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_edits_set_expr`
    pub fn set_expr(&mut self, entity: impl Into<Entity>, id: impl IntoId, expr: &str) -> bool {
        let entity = *entity.into();
        let id = *id.into_id(self.world);
        let expr = compact_str::format_compact!("{}\0", expr);
        // SAFETY: `edits` is valid and `expr` is null-terminated for the call.
        self.run(|edits| unsafe {
            sys::ecs_script_edits_set_expr(edits, entity, id, expr.as_ptr().cast())
        })
    }

    /// Removes the statement that adds a component, tag or pair to `entity`.
    /// Succeeds when the scope has no such statement.
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_edits_remove`
    pub fn remove(&mut self, entity: impl Into<Entity>, id: impl IntoId) -> bool {
        let entity = *entity.into();
        let id = *id.into_id(self.world);
        // SAFETY: `edits` is valid.
        self.run(|edits| unsafe { sys::ecs_script_edits_remove(edits, entity, id) })
    }

    /// Removes the statement that declares `entity`, with its scope.
    ///
    /// This only records the edit: record it before deleting the entity, as
    /// the statement can't be found for an entity that is no longer alive.
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_edits_delete`
    pub fn delete(&mut self, entity: impl Into<Entity>) -> bool {
        let entity = *entity.into();
        // SAFETY: `edits` is valid.
        self.run(|edits| unsafe { sys::ecs_script_edits_delete(edits, entity) })
    }

    /// Drops the edit recorded for `entity` and `id`, or the delete of
    /// `entity` when `id` is `None`. The entity does not have to be alive.
    ///
    /// # Returns
    ///
    /// Whether an edit was dropped.
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_edits_clear`
    pub fn clear(&mut self, entity: impl Into<Entity>, id: Option<Id>) -> bool {
        let entity = *entity.into();
        let id = id.map_or(0, |id| *id);
        // SAFETY: `edits` is valid.
        self.run(|edits| unsafe { sys::ecs_script_edits_clear(edits, entity, id) })
    }

    /// The number of recorded edits. Recording a second edit for the same
    /// entity and component replaces the first.
    pub fn len(&self) -> usize {
        // SAFETY: `edits` is valid.
        unsafe { sys::ecs_script_edits_count(self.edits.as_ptr()) }.max(0) as usize
    }

    /// Whether no edits are recorded.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns the script's code with the edits applied. The script and the
    /// edit set are left as they are.
    ///
    /// # Returns
    ///
    /// The new code, or `None` when edits conflict or a managed script was
    /// updated since the edits were recorded.
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_edits_apply`
    pub fn apply(&self) -> Option<String> {
        if !self.valid() {
            return None;
        }
        let _script_call = super::script_call_guard();
        // SAFETY: `edits` is valid, and so is the script it points to.
        let code = unsafe { sys::ecs_script_edits_apply(self.edits.as_ptr()) };
        if code.is_null() {
            return None;
        }
        // SAFETY: `code` is a null-terminated string Flecs allocated for us.
        let result = unsafe { c_string(code) };
        // SAFETY: `code` was allocated with the Flecs OS API.
        unsafe { sys::ecs_os_api.free_.expect("os api is missing")(code.cast()) };
        result
    }
}

/// The parsed script of a managed script entity, if it has one.
fn managed_script(
    world: WorldRef<'_>,
    entity: sys::ecs_entity_t,
) -> Option<*mut sys::ecs_script_t> {
    let world = world.world_ptr_mut();
    // SAFETY: the world is valid.
    if entity == 0 || !unsafe { sys::ecs_is_alive(world, entity) } {
        return None;
    }
    // SAFETY: reads a C global set when the script addon is imported; the
    // world is valid and a non-null result points to the component.
    let script = unsafe { sys::ecs_get_id(world, entity, sys::FLECS_IDEcsScriptID_) }
        as *const sys::EcsScript;
    if script.is_null() {
        return None;
    }
    // SAFETY: non-null, checked above.
    let script = unsafe { (*script).script };
    (!script.is_null()).then_some(script)
}

impl<'a> Script<'a> {
    /// Returns where the statement that declared `entity` is in this script's
    /// code, or `None` when no statement of this script declared it (see the
    /// C documentation for the cases). The script must have been evaluated.
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_entity_source`
    pub fn entity_source(&self, entity: impl Into<Entity>) -> Option<ScriptSource> {
        // SAFETY: the script is valid while `self` lives.
        unsafe { entity_source(self.raw_script(), entity.into()) }
    }

    /// Creates an edit set for this script. The script must have been
    /// evaluated.
    pub fn edits(&self) -> Option<ScriptEdits<'_>> {
        let script = self.raw_script();
        // SAFETY: the script is valid and belongs to a valid world or stage.
        let world = unsafe {
            WorldRef::from_ptr(sys::ecs_get_world((*script).world.cast()).cast_mut().cast())
        };
        // SAFETY: the edit set borrows `self`, which keeps the script alive and
        // unchanged.
        unsafe { ScriptEdits::new(script, world, Target::Unmanaged) }
    }
}

impl<'a> ScriptEntityView<'a> {
    /// The script's current code.
    pub fn code(&self) -> Option<String> {
        self.get::<&flecs::Script>(|script| {
            // SAFETY: `code` is null or a null-terminated string owned by the
            // component.
            unsafe { c_string(script.code) }
        })
    }

    /// The error of the last evaluation of the script, if it failed.
    pub fn error(&self) -> Option<String> {
        self.get::<&flecs::Script>(|script| {
            // SAFETY: `error` is null or a null-terminated string owned by the
            // component.
            unsafe { c_string(script.error) }
        })
    }

    /// Returns where the statement that declared `entity` is in this script's
    /// code, or `None` when no statement of this script declared it.
    ///
    /// # See also
    ///
    /// * [`World::script_entity_owner`]
    /// * C API: `ecs_script_entity_source`
    pub fn entity_source(&self, entity: impl Into<Entity>) -> Option<ScriptSource> {
        let script = managed_script(self.world(), *self.id())?;
        // SAFETY: the parsed script of the entity, valid for the call.
        unsafe { entity_source(script, entity.into()) }
    }

    /// Creates an edit set for this script, or `None` when it has no parsed
    /// script (for example after a parse error).
    ///
    /// The edit set stops working once the script is updated or reloaded.
    pub fn edits(&self) -> Option<ScriptEdits<'a>> {
        let world = self.world();
        let script = managed_script(world, *self.id())?;
        // SAFETY: `script` is the entity's parsed script, with null-terminated
        // code.
        let code = unsafe { c_string((*script).code) }.unwrap_or_default();
        // SAFETY: every operation of the edit set checks that the entity still
        // has this parsed script, with this code.
        unsafe {
            ScriptEdits::new(
                script,
                world.real_world(),
                Target::Managed {
                    entity: *self.id(),
                    code,
                },
            )
        }
    }

    /// Reloads the script with the code it had before the last change (by
    /// [`ScriptEntityView::update`], [`ScriptEntityView::reload`] or
    /// [`ScriptEntityView::from_scene`]). Flecs keeps up to 64 versions.
    ///
    /// # Returns
    ///
    /// False when the history is empty or the reload failed.
    ///
    /// # Panics
    ///
    /// On a stage or in a system: the reload deletes and recreates entities.
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_undo`
    pub fn undo(&mut self) -> bool {
        super::assert_main_world(&self.world(), "script undo");
        let _script_call = super::script_call_guard();
        // SAFETY: the world is valid and the id is the script entity.
        unsafe { sys::ecs_script_undo(self.world_ptr_mut(), *self.id()) == 0 }
    }
}

impl World {
    /// Returns the managed script whose code declares `entity`: the one to
    /// use with [`ScriptEntityView::entity_source`] and
    /// [`ScriptEntityView::edits`]. For an entity created by a template, this
    /// is the script that declares the template.
    ///
    /// # Returns
    ///
    /// `None` when the entity is not editable: it was not created by a
    /// managed script, or its statement can't be found.
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_entity_owner`
    pub fn script_entity_owner(&self, entity: impl Into<Entity>) -> Option<ScriptEntityView<'_>> {
        // SAFETY: the world is valid.
        let owner =
            unsafe { sys::ecs_script_entity_owner(self.raw_world.as_ptr(), *entity.into()) };
        (owner != 0).then(|| ScriptEntityView::new_from(self, owner))
    }
}
