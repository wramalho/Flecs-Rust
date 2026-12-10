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

mod script_builder;
mod script_entity_view;
mod unmanaged_script;
mod world;

pub use script_builder::*;
pub use script_entity_view::*;
pub use unmanaged_script::*;

#[cfg(feature = "std")]
extern crate std;

extern crate alloc;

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
        SCRIPT_CALL_DEPTH.with(|d| d.set(d.get() - 1));
    }
}
