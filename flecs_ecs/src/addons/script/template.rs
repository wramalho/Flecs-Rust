//! Templates instantiated on demand ([`sys::ecs_script_template_update`]) and
//! serializing types to script ([`sys::ecs_type_to_script`]).

use core::ffi::CStr;

use flecs_ecs::core::*;
use flecs_ecs::sys;

extern crate alloc;
use alloc::string::String;

impl World {
    /// The tag that makes a template manual: Flecs doesn't instantiate it when
    /// an instance is created or its properties change, but adds the pair
    /// ([`World::script_template_pending`], template) to the instance, and
    /// [`World::script_template_update`] instantiates it.
    ///
    /// ```no_run
    /// # use flecs_ecs::prelude::*;
    /// # let world = World::new();
    /// world.run_code("t", "template Unit { body {} }");
    /// world.lookup("Unit").add(world.script_template_manual());
    /// ```
    ///
    /// # See also
    ///
    /// * C API: `EcsScriptTemplateManual`
    pub fn script_template_manual(&self) -> EntityView<'_> {
        // SAFETY: reads a C global set when the script addon is imported.
        self.entity_from_id(Entity::new(unsafe { sys::EcsScriptTemplateManual }))
    }

    /// The relationship whose pair (this, template) marks an instance whose
    /// manual template still has to be instantiated. See
    /// [`World::script_template_manual`].
    ///
    /// # See also
    ///
    /// * C API: `EcsScriptTemplatePending`
    pub fn script_template_pending(&self) -> EntityView<'_> {
        // SAFETY: reads a C global set when the script addon is imported.
        self.entity_from_id(Entity::new(unsafe { sys::EcsScriptTemplatePending }))
    }

    /// The relationship whose pair (this, template) is on every entity a
    /// template body creates, with the innermost template that declares it.
    /// It tells entities from a template apart from those of plain statements.
    ///
    /// # See also
    ///
    /// * C API: `EcsScriptTemplate`
    pub fn script_template_relationship(&self) -> EntityView<'_> {
        // SAFETY: reads a C global set when the script addon is imported.
        self.entity_from_id(Entity::new(unsafe { sys::EcsScriptTemplate }))
    }

    /// Instantiates `template` for `instance` now. This is how a manual
    /// template (see [`World::script_template_manual`]) is instantiated; it
    /// also removes the pending pair.
    ///
    /// # Returns
    ///
    /// False when `template` is not a template, `instance` is not alive or not
    /// an instance of it, or instantiating failed.
    ///
    /// # Panics
    ///
    /// On a stage or while the world is readonly (in a system).
    ///
    /// # See also
    ///
    /// * C API: `ecs_script_template_update`
    pub fn script_template_update(
        &self,
        instance: impl Into<Entity>,
        template: impl Into<Entity>,
    ) -> bool {
        super::assert_main_world(self, "script_template_update");
        let _script_call = super::script_call_guard();
        // SAFETY: the world is the main world and not readonly (checked above).
        unsafe {
            sys::ecs_script_template_update(
                self.raw_world.as_ptr(),
                *instance.into(),
                *template.into(),
            ) == 0
        }
    }

    /// Returns script code that declares the type `type_` (a struct, enum,
    /// bitmask, vector, array or map), after the user-defined types it uses.
    /// Running it in a world without the types recreates them.
    ///
    /// # Returns
    ///
    /// `None` when the type, or a type it uses, is primitive or opaque, or has
    /// no reflection data.
    ///
    /// # See also
    ///
    /// * [`World::to_expr`]
    /// * C API: `ecs_type_to_script`
    pub fn type_to_script(&self, type_: impl IntoEntity) -> Option<String> {
        let type_ = *type_.into_entity(self);
        let _script_call = super::script_call_guard();
        // SAFETY: the world is valid.
        let code = unsafe { sys::ecs_type_to_script(self.raw_world.as_ptr(), type_) };
        if code.is_null() {
            return None;
        }
        // SAFETY: `code` is a null-terminated string Flecs allocated for us,
        // with the Flecs OS API.
        unsafe {
            let result = CStr::from_ptr(code).to_string_lossy().into_owned();
            sys::ecs_os_api.free_.expect("os api is missing")(code.cast());
            Some(result)
        }
    }
}
