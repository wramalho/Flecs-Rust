use core::ops::Deref;
use core::ops::DerefMut;

use flecs_ecs::core::*;
use flecs_ecs::sys;

#[cfg(feature = "std")]
extern crate std;

extern crate alloc;
use alloc::{borrow::ToOwned, string::String};

/// [`ScriptEntityView`] is a wrapper around an entity that is associated with a script.
#[derive(Clone, Copy)]
pub struct ScriptEntityView<'a> {
    entity: EntityView<'a>,
}

impl<'a> Deref for ScriptEntityView<'a> {
    type Target = EntityView<'a>;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.entity
    }
}

impl DerefMut for ScriptEntityView<'_> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.entity
    }
}

impl<'a> ScriptEntityView<'a> {
    /// Create a new script entity view.
    pub fn new_from(world: impl WorldProvider<'a>, entity: impl IntoEntity) -> Self {
        let entity = EntityView::new_from(world, entity);
        ecs_assert!(
            entity.has(id::<flecs::Script>()),
            FlecsErrorCode::InvalidParameter,
            "Entity does not have a script component"
        );
        ScriptEntityView { entity }
    }

    /// Update script with new code.
    ///
    /// # Arguments
    ///
    /// * code - The script code.
    ///
    /// * script - The script entity.
    ///
    /// * instance - An template instance (optional).
    ///
    /// # Returns
    ///
    /// True if success, false if failed.
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_update`
    pub fn update(
        &self,
        world: impl WorldProvider<'a>,
        instance: Option<impl Into<Entity>>,
        code: &str,
    ) -> bool {
        let _script_call = super::script_call_guard();
        let code = compact_str::format_compact!("{}\0", code);
        unsafe {
            sys::ecs_script_update(
                world.world_ptr_mut(),
                *self.id,
                instance.map(|e| *e.into()).unwrap_or(0),
                code.as_ptr() as *const _,
            ) == 0
        }
    }

    /// Reload the script from new code, or from the file it was loaded from.
    ///
    /// The new code is parsed before the entities of the old version are deleted, so
    /// when parsing fails the world is left untouched.
    ///
    /// # Arguments
    ///
    /// * code - The new script code, or `None` to reload from the file the script was
    ///   created from.
    ///
    /// # Returns
    ///
    /// True if success, false if failed.
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_reload`
    pub fn reload(&mut self, code: Option<&str>) -> bool {
        let _script_call = super::script_call_guard();
        let code = code.map(|code| compact_str::format_compact!("{}\0", code));
        let code_ptr = match &code {
            Some(code) => code.as_ptr() as *const core::ffi::c_char,
            None => core::ptr::null(),
        };

        // SAFETY: self.world_ptr_mut() returns the valid world the script belongs to,
        // *self.id is the script entity, and code_ptr is either null or points to a
        // null-terminated string that outlives this call.
        unsafe { sys::ecs_script_reload(self.world_ptr_mut(), *self.id, code_ptr) == 0 }
    }

    /// Save the code of the script to the file it was loaded from.
    ///
    /// When the script was not loaded from a file this operation does nothing and
    /// succeeds.
    ///
    /// # Returns
    ///
    /// True if success, false if failed.
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_save`
    pub fn save(&mut self) -> bool {
        // SAFETY: self.world_ptr_mut() returns the valid world the script belongs to
        // and *self.id is the script entity.
        unsafe { sys::ecs_script_save(self.world_ptr_mut(), *self.id) == 0 }
    }

    /// Update the code of the script with the current values of the entities it created.
    ///
    /// Only statements with a constant value are compared: statements whose value
    /// depends on a variable or function call, and components that changed entity or
    /// were added or removed after evaluation, are left untouched.
    ///
    /// # Returns
    ///
    /// `Some(true)` if the script was updated, `Some(false)` if there were no changes,
    /// `None` if the operation failed.
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_from_scene`
    pub fn from_scene(&mut self) -> Option<bool> {
        let _script_call = super::script_call_guard();
        // SAFETY: self.world_ptr_mut() returns the valid world the script belongs to
        // and *self.id is the script entity.
        let result = unsafe { sys::ecs_script_from_scene(self.world_ptr_mut(), *self.id) };

        match result {
            1 => Some(true),
            0 => Some(false),
            _ => None,
        }
    }

    /// Convert script AST to string.
    /// This operation converts the script abstract syntax tree to a string, which can be used to debug a script.
    ///
    /// # Returns
    ///
    /// Some String if success, None if failed.
    ///
    /// # See also
    ///
    /// * C API: `script_ast_to_buf`
    pub fn ast(&mut self) -> Option<String> {
        let script = self.get::<&flecs::Script>(|script| script.script);

        let ast = unsafe { sys::ecs_script_ast_to_str(script, false) };

        if ast.is_null() {
            ecs_assert!(
                false,
                FlecsErrorCode::InvalidOperation,
                "Script AST already exists"
            );
            return None;
        }

        let c_str = unsafe { core::ffi::CStr::from_ptr(ast) };
        let str = c_str.to_str().unwrap().to_owned();
        unsafe { sys::ecs_os_api.free_.expect("os api is missing")(ast as *mut core::ffi::c_void) };
        Some(str)
    }
}
