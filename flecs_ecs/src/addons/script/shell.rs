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

/// A file a shell session stores for its clients, see
/// [`World::create_script_shell_resource`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptShellResource {
    /// Name of the resource, unique within the session. Clients fetch it with
    /// `GET /shell/session/<session>/resource/<name>` from the REST API.
    pub name: String,
    /// Content type, for example `image/png`.
    pub content_type: Option<String>,
}

impl World {
    /// Stores `data` as a resource of a shell session, in a new file in
    /// `.flecs/shell/<session>/` under the current directory. The directory is
    /// deleted with the session.
    ///
    /// # Returns
    ///
    /// The resource, or `None` when `session` is not a session or the file
    /// could not be written.
    ///
    /// # Panics
    ///
    /// When called on a stage or while the world is readonly (in a system).
    ///
    /// # See also
    ///
    /// * C API: `ecs_shell_resource_create`
    pub fn create_script_shell_resource(
        &self,
        session: impl IntoEntity,
        content_type: Option<&str>,
        data: &[u8],
    ) -> Option<ScriptShellResource> {
        self.assert_script_shell();
        let session = *session.into_entity(self);
        if !self.is_script_shell_session(session) {
            return None;
        }
        let size = i32::try_from(data.len()).ok()?;
        let content_type = content_type.map(|c| compact_str::format_compact!("{}\0", c));
        let content_type_ptr = content_type
            .as_ref()
            .map_or(core::ptr::null(), |c| c.as_ptr().cast::<c_char>());
        // SAFETY: zero is a valid value of this plain C struct.
        let mut resource: sys::ecs_shell_resource_t = unsafe { core::mem::zeroed() };
        // SAFETY: the world is valid, the module imported, `session` is a
        // session, the strings are null-terminated and `data` has `size` bytes.
        let rc = unsafe {
            sys::ecs_shell_resource_create(
                self.ptr_mut(),
                session,
                content_type_ptr,
                data.as_ptr().cast(),
                size,
                &mut resource,
            )
        };
        // SAFETY: on success the members are strings that we own and free
        // here; on failure they are left null.
        unsafe {
            let result = ScriptShellResource {
                name: c_string(resource.name).unwrap_or_default(),
                content_type: c_string(resource.content_type),
            };
            let free = sys::ecs_os_api.free_.expect("os api is missing");
            free(resource.name.cast());
            free(resource.content_type.cast());
            (rc == 0).then_some(result)
        }
    }

    /// Reads a resource of a shell session.
    ///
    /// # Returns
    ///
    /// The data and the content type, or `None` when the session has no
    /// resource with this name or it could not be read.
    ///
    /// # See also
    ///
    /// * C API: `ecs_shell_resource_read`
    pub fn read_script_shell_resource(
        &self,
        session: impl IntoEntity,
        name: &str,
    ) -> Option<(Vec<u8>, Option<String>)> {
        self.assert_script_shell();
        let session = *session.into_entity(self);
        if !self.is_script_shell_session(session) {
            return None;
        }
        let name = compact_str::format_compact!("{}\0", name);
        let mut size = 0;
        let mut content_type: *const c_char = core::ptr::null();
        // SAFETY: the world is valid, `session` is a session, `name` is
        // null-terminated and the out pointers are valid.
        let data = unsafe {
            sys::ecs_shell_resource_read(
                self.ptr_mut(),
                session,
                name.as_ptr().cast(),
                &mut size,
                &mut content_type,
            )
        };
        if data.is_null() {
            return None;
        }
        // SAFETY: Flecs returned `size` bytes it allocated for us, and a
        // content type owned by the session.
        unsafe {
            let bytes =
                core::slice::from_raw_parts(data.cast::<u8>(), size.max(0) as usize).to_vec();
            sys::ecs_os_api.free_.expect("os api is missing")(data);
            Some((bytes, c_string(content_type)))
        }
    }

    /// The session of the shell command that is running, or `None` outside of
    /// [`World::run_script_shell`]. Commands use it to create resources.
    ///
    /// # See also
    ///
    /// * C API: `ecs_shell_get_session`
    pub fn running_script_shell_session(&self) -> Option<EntityView<'_>> {
        // SAFETY: the world is valid.
        let session = unsafe { sys::ecs_shell_get_session(self.ptr_mut()) };
        (session != 0).then(|| self.entity_from_id(session))
    }

    /// Whether `entity` is an alive shell session.
    fn is_script_shell_session(&self, entity: sys::ecs_entity_t) -> bool {
        // SAFETY: the world is valid and the module imported, so the session
        // component id is set.
        unsafe {
            entity != 0
                && sys::ecs_is_alive(self.ptr_mut(), entity)
                && sys::ecs_has_id(self.ptr_mut(), entity, sys::FLECS_IDEcsCommandSessionID_)
        }
    }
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
