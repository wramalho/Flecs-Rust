//! The script addon enables loading and executing Flecs scripts.
//!
//! Flecs script is a declarative language for defining entities, components, systems,
//! and other ECS constructs. Scripts provide a convenient way to initialize worlds,
//! configure entities, and set up game data without recompiling.
//!
//! # Features
//!
//! - **Declarative Syntax**: Define entities and components using a simple text format
//! - **Runtime Loading**: Load and execute scripts at runtime
//! - **Template Support**: Use templates and prefabs in scripts
//! - **Expression Evaluation**: Evaluate expressions within scripts
//!
//! # Example
//!
//! ```no_run
//! use flecs_ecs::prelude::*;
//!
//! let world = World::new();
//!
//! // Load a Flecs script
//! world.script()
//!     .build_from_code(
//!         r#"
//!         Position {
//!             x: f32,
//!             y: f32
//!         }
//!
//!         entity {
//!             Position: {10, 20}
//!         }
//!         "#
//!     );
//! ```
//!
//! For more comprehensive script examples, see the [`examples/flecs/script/`] directory
//! in the repository, which includes:
//! - `hello_world.flecs` - Basic script example
//! - `prefabs.flecs` - Using prefabs in scripts
//! - `reflection.flecs` - Component reflection examples
//! - `expressions.flecs` - Expression evaluation examples
//!
//! [`examples/flecs/script/`]: https://github.com/Indra-db/Flecs-Rust/tree/main/flecs_ecs/examples/flecs/flecs/script
//!
//! # See also
//!
//! - [`World::script()`](crate::core::World::script) - Execute a Flecs script
//! - [Flecs Script Manual](https://www.flecs.dev/flecs/md_docs_2FlecsScript.html)
//! - [Flecs Script Tutorial](https://www.flecs.dev/flecs/flecsscripttutorial.html)

mod edits;
mod function;
mod method;
#[cfg(any(feature = "flecs_script_math", feature = "flecs_script_platform"))]
mod modules;
mod script_builder;
mod script_entity_view;
mod template;
mod unmanaged_script;
mod variables;
mod world;

#[cfg(feature = "flecs_script_async")]
mod async_fn;
#[cfg(feature = "flecs_script_async")]
mod async_method;
#[cfg(feature = "flecs_script_input")]
mod input;
#[cfg(feature = "flecs_script_shell")]
mod shell;

pub use edits::*;
pub use function::*;
#[cfg(any(feature = "flecs_script_math", feature = "flecs_script_platform"))]
pub use modules::*;
pub use script_builder::*;
pub use script_entity_view::*;
pub use unmanaged_script::*;

#[cfg(all(feature = "flecs_script_async", feature = "flecs_pipeline"))]
pub(crate) use async_fn::install_progress_tasks_system;
#[cfg(feature = "flecs_script_async")]
pub use async_fn::*;
#[cfg(feature = "flecs_script_async")]
pub use async_method::*;
#[cfg(feature = "flecs_script_input")]
pub use input::*;
#[cfg(feature = "flecs_script_shell")]
pub use shell::*;

#[cfg(feature = "std")]
extern crate std;

extern crate alloc;

/// Panics unless `world` is the world itself and can be modified: `operation`
/// runs scripts or changes state that is not staged.
pub(crate) fn assert_main_world(world: &crate::core::World, operation: &str) {
    assert!(
        !world.is_stage() && !world.is_readonly(),
        "{operation} can't be called on a stage or in a system"
    );
}

/// Imports the script modules that are enabled, when a world is created.
///
/// The ids of their components are process-global variables in C, so they must be the
/// same in every world. That only holds when they are created before any component of
/// the application.
pub(crate) fn import_default_modules(world: *mut crate::sys::ecs_world_t) {
    let _ = world;
    // SAFETY: the caller passes a valid world.
    #[cfg(feature = "flecs_script_input")]
    unsafe {
        crate::sys::ecs_import_c(
            world,
            Some(crate::sys::FlecsScriptInputImport),
            c"FlecsScriptInput".as_ptr(),
        );
    }
    // SAFETY: see above.
    #[cfg(feature = "flecs_script_shell")]
    unsafe {
        crate::sys::ecs_import_c(
            world,
            Some(crate::sys::FlecsScriptShellImport),
            c"FlecsScriptShell".as_ptr(),
        );
    }
}

/// Panics if `module` is not imported, which is the case in a [`World::new_mini`] world.
///
/// [`World::new_mini`]: crate::core::World::new_mini
#[cfg(any(feature = "flecs_script_input", feature = "flecs_script_shell"))]
pub(crate) fn assert_module(world: &crate::core::World, module: &core::ffi::CStr) {
    // SAFETY: the world is valid and the path is null-terminated.
    let id = unsafe {
        crate::sys::ecs_lookup_path_w_sep(
            world.ptr_mut(),
            0,
            module.as_ptr(),
            c".".as_ptr(),
            core::ptr::null(),
            false,
        )
    };
    assert!(id != 0, "module {module:?} is not imported in this world");
}

/// Held around every call that parses or evaluates a script.
///
/// Flecs reports script errors through log capture, which is process-global
/// state (capture frames, the captured error buffer and a temporary swap of the
/// OS API log callback). Two threads parsing or evaluating scripts at the same
/// time, even on different worlds, corrupt that state (crashes, heap corruption).
/// This lock serializes those calls process-wide. It is reentrant per thread, so a
/// script that triggers Rust code which runs another script does not deadlock.
///
/// Remaining gap (needs a Flecs C fix): a Flecs warning or error logged on another
/// thread while a script call is capturing still goes to the shared capture buffer.
pub(crate) struct ScriptCallGuard {
    #[cfg(feature = "std")]
    _lock: Option<std::sync::MutexGuard<'static, ()>>,
}

#[cfg(feature = "std")]
std::thread_local! {
    static SCRIPT_CALL_DEPTH: core::cell::Cell<u32> = const { core::cell::Cell::new(0) };
    /// A panic caught by a script-function trampoline, re-raised once the
    /// outermost script call has unwound past Flecs' process-global log capture.
    /// Keeps the first payload; later ones are dropped.
    static SCRIPT_PANIC: core::cell::RefCell<Option<alloc::boxed::Box<dyn core::any::Any + Send>>> =
        const { core::cell::RefCell::new(None) };
}

/// Stores a panic payload caught by a script-function trampoline, so it can be
/// re-raised once the outermost script call returns (see [`ScriptCallGuard`]).
///
/// Only the first payload is kept; a panic in a later trampoline call is dropped.
#[cfg(feature = "std")]
pub(crate) fn store_script_panic(payload: alloc::boxed::Box<dyn core::any::Any + Send>) {
    SCRIPT_PANIC.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = Some(payload);
        }
    });
}

/// Enters a script call; see [`ScriptCallGuard`].
pub(crate) fn script_call_guard() -> ScriptCallGuard {
    #[cfg(feature = "std")]
    {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let depth = SCRIPT_CALL_DEPTH.with(|d| {
            let depth = d.get();
            d.set(depth + 1);
            depth
        });
        let lock = (depth == 0).then(|| {
            LOCK.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        });
        ScriptCallGuard { _lock: lock }
    }
    #[cfg(not(feature = "std"))]
    ScriptCallGuard {}
}

impl Drop for ScriptCallGuard {
    fn drop(&mut self) {
        #[cfg(feature = "std")]
        {
            // Decrement the depth; when it reaches zero the outermost script call
            // has returned (Flecs' log capture has already been popped), so a panic
            // payload captured by a trampoline can be re-raised to the caller.
            let remaining = SCRIPT_CALL_DEPTH.with(|d| {
                let remaining = d.get() - 1;
                d.set(remaining);
                remaining
            });
            if remaining == 0 {
                let payload = SCRIPT_PANIC.with(|slot| slot.borrow_mut().take());
                if let Some(payload) = payload {
                    // Don't resume during an already-unwinding thread: that would
                    // abort. In that case the payload is simply dropped.
                    if !std::thread::panicking() {
                        std::panic::resume_unwind(payload);
                    }
                }
            }
        }
    }
}
