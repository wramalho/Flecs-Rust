//! Optional modules with functions and constants for scripts.

use flecs_ecs::{core::World, sys};
use flecs_ecs_derive::Component;

use crate::addons::module::Module;

/// Module with math functions for scripts, in `flecs.script.math` (the
/// `flecs_script_math` addon).
///
/// ```
/// # use flecs_ecs::prelude::*;
/// # use flecs_ecs::addons::script::ScriptMath;
/// let world = World::new();
/// world.import::<ScriptMath>();
/// assert!(world.run_code("example", "using flecs.script\nexport const x = math.max(1.0, 2.0)"));
/// assert_eq!(world.get_script_const_var::<f64>("x"), Some(2.0));
/// ```
#[cfg(feature = "flecs_script_math")]
#[derive(Clone, Copy, Component, Default)]
pub struct ScriptMath;

#[cfg(feature = "flecs_script_math")]
impl Module for ScriptMath {
    fn module(world: &World) {
        // SAFETY: the world is valid; importing a module again does nothing.
        unsafe { sys::FlecsScriptMathImport(world.ptr_mut()) };
    }
}

/// Module with constants that describe the platform, for scripts (the
/// `flecs_script_platform` addon).
#[cfg(feature = "flecs_script_platform")]
#[derive(Clone, Copy, Component, Default)]
pub struct ScriptPlatform;

#[cfg(feature = "flecs_script_platform")]
impl Module for ScriptPlatform {
    fn module(world: &World) {
        // SAFETY: the world is valid; importing a module again does nothing.
        unsafe { sys::FlecsScriptPlatformImport(world.ptr_mut()) };
    }
}
