//! Command line interface for interacting with a world (the `flecs_script_shell` addon).

use core::ffi::{CStr, c_char};

use flecs_ecs::core::*;
use flecs_ecs::sys;

extern crate alloc;
use alloc::string::String;
use alloc::vec::Vec;

/// Results of a command line, see [`World::run_script_shell`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptShellResult {
    /// One entry per command that ran: its value as a Flecs script expression, or
    /// `None` if it has no return value or failed.
    pub results: Vec<Option<String>>,
    /// Errors logged while the commands ran. Commands after a failed one don't run.
    pub errors: Vec<String>,
}

impl World {
    fn assert_script_shell(&self) {
        super::assert_main_world(self, "the script shell");
        super::assert_module(self, c"flecs.script.shell");
    }

    /// Creates a shell session, which stores the current scope and the history of the
    /// commands that run in it. Delete the entity to end the session.
    ///
    /// # See also
    ///
    /// * C API: `ecs_shell_session_init`
    pub fn script_shell_session(&self) -> EntityView<'_> {
        self.assert_script_shell();
        // SAFETY: the world is valid and the module is imported; the desc is optional.
        let id = unsafe { sys::ecs_shell_session_init(self.ptr_mut(), core::ptr::null()) };
        self.entity_from_id(id)
    }

    /// Runs a command line in a session created with [`World::script_shell_session`].
    /// Commands are separated by `;`; the `help` command lists them.
    ///
    /// # Example
    ///
    /// ```
    /// # use flecs_ecs::prelude::*;
    /// let world = World::new();
    /// world.entity_named("Earth");
    /// let session = world.script_shell_session();
    /// let result = world.run_script_shell(session, "ls");
    /// assert!(result.errors.is_empty());
    /// assert!(result.results[0].as_ref().unwrap().contains("Earth"));
    /// ```
    ///
    /// # Panics
    ///
    /// When called on a stage or while the world is readonly (in a system), and with
    /// the panic of a script function that panicked.
    ///
    /// # See also
    ///
    /// * C API: `ecs_shell_run`
    pub fn run_script_shell(&self, session: impl IntoEntity, command: &str) -> ScriptShellResult {
        self.assert_script_shell();
        let session = *session.into_entity(self);
        let _script_call = super::script_call_guard();
        let command = compact_str::format_compact!("{}\0", command);
        let world = self.ptr_mut();
        // SAFETY: the world is valid, the module is imported and `command` is
        // null-terminated. Flecs reports an invalid session as an error.
        let mut raw = unsafe { sys::ecs_shell_run(world, session, command.as_ptr().cast()) };
        // SAFETY: Flecs documents `results` as vec<ecs_value_t> and `errors` as
        // vec<char*>. They are freed once, after their contents were copied.
        unsafe {
            let results = vec_slice::<sys::ecs_value_t>(&raw.results)
                .iter()
                .map(|value| {
                    if value.ptr.is_null() {
                        return None;
                    }
                    let expr = sys::ecs_ptr_to_expr(world, value.type_, value.ptr);
                    (!expr.is_null()).then(|| {
                        let result = CStr::from_ptr(expr).to_string_lossy().into_owned();
                        sys::ecs_os_api.free_.expect("os api is missing")(expr.cast());
                        result
                    })
                })
                .collect();
            let errors = vec_slice::<*const c_char>(&raw.errors)
                .iter()
                .map(|error| CStr::from_ptr(*error).to_string_lossy().into_owned())
                .collect();
            sys::ecs_shell_result_fini(world, &mut raw);
            ScriptShellResult { results, errors }
        }
    }
}

/// # Safety
///
/// `vec` must hold initialized elements of type `T`.
unsafe fn vec_slice<T>(vec: &sys::ecs_vec_t) -> &[T] {
    if vec.count == 0 {
        return &[];
    }
    // SAFETY: a non-empty `ecs_vec_t` points to `count` elements.
    unsafe { core::slice::from_raw_parts(vec.array.cast(), vec.count as usize) }
}
