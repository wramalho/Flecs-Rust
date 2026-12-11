//! Safe Rust wrappers for Flecs' async script support: async functions,
//! futures and resumable script tasks (the `flecs_script_async` addon).

use core::ffi::{CStr, c_char, c_void};
use core::marker::PhantomData;
use core::ptr::NonNull;

use flecs_ecs::core::*;
use flecs_ecs::sys;

use super::{Script, ScriptArgs, ScriptValue};

extern crate alloc;
use alloc::boxed::Box;
use alloc::string::String;

#[cfg(feature = "std")]
extern crate std;

/// Owned handle to the pending future of an async script function.
///
/// A future is handed to an async function's closure when the function is
/// awaited by a script task. It must be completed exactly once with
/// [`ScriptPromise::resolve`] or [`ScriptPromise::reject`]. A promise that is
/// dropped without a result rejects the future with a generic message, so an
/// awaiting task reports an error instead of hanging forever.
///
/// `ScriptPromise` is `Send`: it may be moved to another thread and completed
/// there. It may also outlive the task and the world, in which case the future is
/// cancelled and completing it returns `false`.
pub struct ScriptPromise<T: ScriptValue> {
    future: NonNull<sys::ecs_script_future_t>,
    _marker: PhantomData<fn(T)>,
}

// SAFETY: the only operations performed through `future` are
// `ecs_script_future_resolve`/`reject`/`status`/`release`. They lock the future,
// and with this fork's C patch (`ecs_script_future_t::type_info`) never read the
// world, so they are threadsafe and valid after the world is gone. The promise
// does not own a `T`: `resolve` copies one into the future.
unsafe impl<T: ScriptValue> Send for ScriptPromise<T> {}

impl<T: ScriptValue> ScriptPromise<T> {
    /// Completes the future with `value`, copying it into the future so an
    /// awaiting task can be resumed.
    ///
    /// Consumes the promise and releases the future.
    ///
    /// # Returns
    ///
    /// `true` if the future was completed, `false` if it had already been
    /// completed or cancelled.
    pub fn resolve(self, value: T) -> bool {
        let value = sys::ecs_value_t {
            type_: T::TYPE_ID,
            ptr: (&value as *const T) as *mut c_void,
        };
        // SAFETY: `future` is the non-null, retained future this promise owns;
        // `value` points to a live, correctly-typed `T`.
        let ok = unsafe { sys::ecs_script_future_resolve(self.future.as_ptr(), &value) == 0 };
        // SAFETY: `future` is still retained on behalf of this promise and must
        // be released exactly once; the promise is consumed below.
        unsafe { sys::ecs_script_future_release(self.future.as_ptr()) };
        core::mem::forget(self);
        ok
    }

    /// Completes the future with an error message, so that when the awaiting
    /// task is resumed its script evaluation fails with `message`.
    ///
    /// Consumes the promise and releases the future.
    ///
    /// # Returns
    ///
    /// `true` if the future was completed, `false` if it had already been
    /// completed or cancelled.
    pub fn reject(self, message: &str) -> bool {
        let message = compact_str::format_compact!("{}\0", message);
        // SAFETY: `future` is the non-null, retained future this promise owns;
        // `message` is a valid, null-terminated C string for the duration of the
        // call.
        let ok = unsafe {
            sys::ecs_script_future_reject(self.future.as_ptr(), message.as_ptr() as *const c_char)
                == 0
        };
        // SAFETY: `future` is still retained on behalf of this promise and must
        // be released exactly once; the promise is consumed below.
        unsafe { sys::ecs_script_future_release(self.future.as_ptr()) };
        core::mem::forget(self);
        ok
    }

    /// Like [`ScriptPromise::reject`], but with an error entity that scripts can
    /// catch: `try { await f() } catch(MyError) { … }`.
    pub fn reject_with(self, error: impl Into<Entity>, message: &str) -> bool {
        let message = compact_str::format_compact!("{}\0", message);
        // SAFETY: `future` is the retained future this promise owns, `message` is
        // null-terminated, and Flecs only stores the id. The reference is released
        // once, by dropping the promise, which leaves a completed future as it is.
        unsafe {
            sys::ecs_script_future_reject_id(
                self.future.as_ptr(),
                *error.into(),
                message.as_ptr().cast(),
            ) == 0
        }
    }

    /// Returns whether the future has been cancelled (for example because the
    /// awaiting task was cancelled).
    pub fn is_cancelled(&self) -> bool {
        // SAFETY: `future` is valid for the lifetime of the promise, and the
        // status query is documented as threadsafe.
        unsafe {
            sys::ecs_script_future_status(self.future.as_ptr())
                == sys::ecs_script_future_status_t_EcsScriptFutureCancelled
        }
    }

    /// Wraps the future pointer passed to an async function callback.
    ///
    /// # Safety
    ///
    /// `future` must be a non-null pointer to a future retained on behalf of
    /// the callback, and must not be wrapped by another [`ScriptPromise`].
    pub(super) unsafe fn from_raw(future: *mut sys::ecs_script_future_t) -> Self {
        // SAFETY: the caller guarantees `future` is non-null.
        ScriptPromise {
            future: unsafe { NonNull::new_unchecked(future) },
            _marker: PhantomData,
        }
    }
}

impl<T: ScriptValue> Drop for ScriptPromise<T> {
    fn drop(&mut self) {
        // If the promise is dropped without being resolved or rejected, reject
        // the future so an awaiting task errors instead of hanging forever.
        let message = c"script promise dropped without a result";
        #[cfg(feature = "std")]
        let message = if std::thread::panicking() {
            c"script function panicked"
        } else {
            message
        };
        // SAFETY: `future` is the retained future this promise owns, released
        // exactly once here (`resolve` and `reject` forget the promise), and
        // `message` is null-terminated. Rejecting a future that is no longer
        // pending (cancelled) does nothing.
        unsafe {
            sys::ecs_script_future_reject(self.future.as_ptr(), message.as_ptr());
            sys::ecs_script_future_release(self.future.as_ptr());
        }
    }
}

/// The `extern "C-unwind"` trampoline installed as the async script function's
/// callback.
///
/// Flecs invokes it when the function is awaited by a script. It decodes and
/// type-checks the arguments, calls the Rust closure with an owning
/// [`ScriptPromise`], and rejects the future (with the error message) on a
/// decode error or a panic. The future is released exactly once, never twice.
unsafe extern "C-unwind" fn trampoline<Args, Ret, F>(
    ctx: *const sys::ecs_function_ctx_t,
    argc: i32,
    argv: *const sys::ecs_value_t,
    future: *mut sys::ecs_script_future_t,
) where
    Args: ScriptArgs,
    Ret: ScriptValue,
    F: Fn(Args, ScriptPromise<Ret>) + 'static,
{
    // SAFETY: Flecs always passes a valid, non-null context pointer.
    let ctx = unsafe { &*ctx };

    // SAFETY: `ctx.ctx` is the raw pointer stored in `desc.ctx` when the async
    // function was registered; it points to an `F` kept alive by the world for
    // as long as the function exists.
    let func = unsafe { &*(ctx.ctx as *const F) };

    // SAFETY: `future` is the non-null future Flecs retained on behalf of this
    // callback. The promise owns that reference from here on, on every path.
    let promise = unsafe { ScriptPromise::<Ret>::from_raw(future) };

    // Decode the arguments, checking the count and each type before reading.
    // SAFETY: Flecs passes an array of `argc` values.
    match unsafe { Args::decode(argv, argc) } {
        Ok(args) => invoke(func, args, promise),
        Err(err) => {
            promise.reject(&super::function::error_message(err));
        }
    }
}

/// Invokes `func` with the decoded arguments and an owning promise.
///
/// In a `std` build a panic in the closure is caught (so it does not unwind
/// through Flecs' process-global log capture) and stored for re-raising once the
/// outermost script call returns (see [`super::ScriptCallGuard`]). The promise is moved into the closure, so on a
/// panic its [`Drop`] rejects and releases the future exactly once.
#[cfg(feature = "std")]
fn invoke<Args, Ret, F>(func: &F, args: Args, promise: ScriptPromise<Ret>)
where
    Args: ScriptArgs,
    Ret: ScriptValue,
    F: Fn(Args, ScriptPromise<Ret>) + 'static,
{
    if let Err(payload) =
        std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| func(args, promise)))
    {
        super::store_script_panic(payload);
    }
}

#[cfg(not(feature = "std"))]
fn invoke<Args, Ret, F>(func: &F, args: Args, promise: ScriptPromise<Ret>)
where
    Args: ScriptArgs,
    Ret: ScriptValue,
    F: Fn(Args, ScriptPromise<Ret>) + 'static,
{
    func(args, promise);
}

/// The status of a [`ScriptTask`] after resuming it.
#[derive(Debug, PartialEq, Eq)]
pub enum ScriptTaskStatus {
    /// The task is awaiting a future that hasn't completed yet.
    Pending,
    /// The task ran to completion.
    Done,
    /// The task encountered an error.
    Error(String),
    /// The task was cancelled.
    Cancelled,
}

/// A resumable run of a parsed (unmanaged) [`Script`].
///
/// A task runs a script incrementally, suspending when the script awaits an
/// async function and resuming when the awaited future is completed. See
/// [`Script::task`].
///
/// `ScriptTask` borrows its [`Script`] and is `!Send` (it is bound to the world
/// that owns the script).
pub struct ScriptTask<'s> {
    task: NonNull<sys::ecs_script_task_t>,
    script: &'s Script<'s>,
    /// Set while Flecs runs the task. Still set afterwards only when a panic (for
    /// example in an observer triggered by the script) unwound out of it.
    running: bool,
}

impl Script<'_> {
    /// Creates a resumable task that runs this script.
    ///
    /// The task does not start running until [`ScriptTask::resume`] is called.
    ///
    /// # Arguments
    ///
    /// * `this_entity` - Optional entity bound to the script's `this` variable. Deleting
    ///   the entity cancels the task.
    ///
    /// # Returns
    ///
    /// The task, or `None` if it could not be created: the script is invalid,
    /// `this_entity` is not alive, or `this_entity` is given and the script was
    /// parsed on a stage (the entity can only track its tasks in the world itself).
    pub fn task(&self, this_entity: Option<Entity>) -> Option<ScriptTask<'_>> {
        let _script_call = super::script_call_guard();
        if let Some(entity) = this_entity {
            // SAFETY: the script is valid, and so is the world or stage it belongs to.
            let usable = unsafe {
                let world = (*self.raw_ptr()).world;
                sys::ecs_get_world(world.cast()).cast_mut() == world
                    && sys::ecs_is_alive(world, *entity)
            };
            if !usable {
                return None;
            }
        }
        let desc = sys::ecs_script_task_desc_t {
            entity: this_entity.map_or(0, |e| e.0),
            ctx: core::ptr::null_mut(),
            ctx_free: None,
            loop_: sys::ecs_script_task_loop_t_EcsScriptTaskLoopOnce,
            iterations: 0,
        };
        // SAFETY: `raw_ptr` is the valid, parsed script this `Script` owns, and
        // `desc` is fully initialized. The task borrows `self`, so the script and
        // its world outlive it; a leaked task keeps the script alive through
        // `live_tasks`.
        let task = unsafe { sys::ecs_script_task_new(self.raw_ptr(), &desc) };
        NonNull::new(task).map(|task| {
            self.live_tasks().set(self.live_tasks().get() + 1);
            ScriptTask {
                task,
                script: self,
                running: false,
            }
        })
    }
}

impl ScriptTask<'_> {
    /// Resumes the task, running it until it completes, errors or awaits a
    /// future that is still pending.
    ///
    /// # Returns
    ///
    /// The task status after resuming. A task whose entity scope or variable types
    /// were deleted while it was suspended fails with an error, and so does one
    /// that was interrupted by a panic in an earlier call.
    pub fn resume(&mut self) -> ScriptTaskStatus {
        if self.running {
            return ScriptTaskStatus::Error("script task was interrupted by a panic".into());
        }
        let _script_call = super::script_call_guard();
        let mut result = sys::ecs_script_eval_result_t {
            error: core::ptr::null_mut(),
            line: 0,
            column: 0,
        };
        // SAFETY: `self.task` is a valid task and `result` is a valid output
        // struct.
        self.running = true;
        let status = unsafe { sys::ecs_script_task_resume(self.task.as_ptr(), &mut result) };
        self.running = false;
        let error = take_error(&mut result);

        match status {
            sys::ecs_script_task_status_t_EcsScriptTaskDone => ScriptTaskStatus::Done,
            sys::ecs_script_task_status_t_EcsScriptTaskError => {
                ScriptTaskStatus::Error(error.unwrap_or_default())
            }
            sys::ecs_script_task_status_t_EcsScriptTaskCancelled => ScriptTaskStatus::Cancelled,
            _ => ScriptTaskStatus::Pending,
        }
    }

    /// Returns whether resuming the task would make progress.
    ///
    /// This is `false` while the task is waiting on a future that hasn't been
    /// completed yet, and is threadsafe with respect to future completion, so it
    /// is safe to poll tasks that wait on futures resolved from other threads.
    pub fn is_ready(&self) -> bool {
        // SAFETY: `self.task` is a valid task and the readiness query is
        // documented as threadsafe.
        unsafe { sys::ecs_script_task_is_ready(self.task.as_ptr()) }
    }

    /// Cancels the task. If it is waiting on a pending future, the future is
    /// cancelled. A cancelled task can no longer be resumed.
    pub fn cancel(&mut self) {
        // SAFETY: `self.task` is a valid task.
        unsafe { sys::ecs_script_task_cancel(self.task.as_ptr()) }
    }
}

impl Drop for ScriptTask<'_> {
    fn drop(&mut self) {
        if self.running {
            // A panic unwound through the task: Flecs can't free it in this state.
            // Leak it, along with the script it points to (see `live_tasks`).
            return;
        }
        // SAFETY: `self.task` is a valid task; freeing also cancels it if it is
        // still pending.
        unsafe { sys::ecs_script_task_free(self.task.as_ptr()) }
        let live_tasks = self.script.live_tasks();
        live_tasks.set(live_tasks.get() - 1);
    }
}

/// Takes the captured error message out of `result`, freeing Flecs' copy.
fn take_error(result: &mut sys::ecs_script_eval_result_t) -> Option<String> {
    if result.error.is_null() {
        return None;
    }
    let error = result.error;
    result.error = core::ptr::null_mut();
    // SAFETY: `error` is a valid, null-terminated string owned by Flecs; we take
    // ownership and free it below.
    let message = unsafe { CStr::from_ptr(error) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: `error` was allocated by Flecs (via `ecs_os_strdup`) and is freed
    // with the OS free, matching the pattern used elsewhere in this crate.
    unsafe {
        sys::ecs_os_api.free_.expect("os api is missing")(error as *mut c_void);
    }
    Some(message)
}

impl World {
    /// Registers an async script function named `name`, callable from Flecs
    /// scripts with the `await` keyword.
    ///
    /// Unlike [`World::script_function`], the closure receives a
    /// [`ScriptPromise`] instead of returning a value, and completes it with
    /// [`ScriptPromise::resolve`] or [`ScriptPromise::reject`] (possibly from
    /// another thread, at a later point in time). Its arguments and return type
    /// are the Flecs primitive types implemented by [`ScriptValue`], given as a
    /// tuple of one to four arguments.
    ///
    /// The closure is stored in the world and dropped with it.
    ///
    /// # Arguments
    ///
    /// * `name` - The name under which the function is callable from scripts.
    /// * `func` - The closure implementing the function.
    ///
    /// # Returns
    ///
    /// The function entity.
    ///
    /// # Example
    ///
    /// ```
    /// # use flecs_ecs::prelude::*;
    /// # use flecs_ecs::addons::script::*;
    /// let world = World::new();
    /// world.script_async_function("double", |(x,): (f64,), promise: ScriptPromise<f64>| {
    ///     // Resolve here, or move `promise` to another thread and resolve it later.
    ///     promise.resolve(x * 2.0);
    /// });
    ///
    /// let script = Script::parse(&world, "example", "const v = await double(1.5)", None).unwrap();
    /// let mut task = script.task(None).unwrap();
    /// assert_eq!(task.resume(), ScriptTaskStatus::Done);
    /// ```
    pub fn script_async_function<Args, Ret, F>(&self, name: &str, func: F) -> EntityView<'_>
    where
        Args: ScriptArgs,
        Ret: ScriptValue,
        F: Fn(Args, ScriptPromise<Ret>) + 'static,
    {
        let name = compact_str::format_compact!("{}\0", name);

        let mut params = [super::function::null_param(); 16];
        Args::fill_types(&mut params);
        for (param, name) in params
            .iter_mut()
            .zip(super::function::PARAM_NAMES)
            .take(Args::LEN)
        {
            param.name = name.as_ptr();
        }

        // Box the closure and keep it alive in the world's context:
        // `ecs_async_function_desc_t` has no `ctx_free`, so Flecs never frees
        // `ctx`.
        let boxed: Box<F> = Box::new(func);
        // SAFETY: the pointer points into `boxed`'s heap allocation, which stays
        // alive (`F: 'static`) and stable while `boxed` lives in the world.
        let ctx_ptr: *mut c_void = (&*boxed as *const F) as *mut c_void;

        let desc = sys::ecs_async_function_desc_t {
            name: name.as_ptr() as *const _,
            parent: 0,
            params,
            return_type: Ret::TYPE_ID,
            callback: Some(trampoline::<Args, Ret, F>),
            cancel: None,
            ctx: ctx_ptr,
        };

        // SAFETY: `name` and the parameter names are valid, null-terminated C
        // strings for the duration of the call, and `desc` is fully initialized
        // with a callback and a context pointer to a live `F`.
        let id = unsafe { sys::ecs_async_function_init(self.raw_world.as_ptr(), &desc) };

        self.world_ctx().script_functions.borrow_mut().push(boxed);

        self.entity_from_id(Entity::new(id))
    }

    /// Progresses all async block tasks that are ready to run.
    ///
    /// Async blocks (for example `async { const v = await fetch() }`) create a
    /// task when the script is evaluated; this resumes all such tasks that are
    /// ready to make progress and frees the ones that completed.
    ///
    /// [`World::progress`] does this in the `PreUpdate` phase (when the pipeline
    /// addon is enabled), so this is only needed without a pipeline.
    ///
    /// # Panics
    ///
    /// When called on a stage or while the world is readonly (in a system): tasks
    /// modify the world directly.
    ///
    /// # Returns
    ///
    /// The number of tasks that were resumed.
    pub fn progress_script_tasks(&self) -> i32 {
        super::assert_main_world(self, "progress_script_tasks");
        let _script_call = super::script_call_guard();
        // SAFETY: `self.raw_world` is a valid world pointer.
        unsafe { sys::ecs_script_tasks_progress(self.raw_world.as_ptr()) }
    }
}

/// Replaces the callback of Flecs' `ProgressTasks` system, which resumes async
/// block tasks in [`World::progress`], with one that holds the script call guard:
/// resuming a task evaluates a script, which may use Flecs' process-global log
/// capture (see `ScriptCallGuard`), and a panic in an async function is re-raised
/// to the caller of `progress` when the guard is released.
#[cfg(feature = "flecs_pipeline")]
pub(crate) fn install_progress_tasks_system(world: &World) {
    let world = world.raw_world.as_ptr();
    // SAFETY: `world` is valid, the name is null-terminated, and a zeroed
    // `ecs_system_desc_t` is its documented empty value. `ecs_system_update` only
    // changes the fields that are set.
    unsafe {
        let system = sys::ecs_lookup(world, c"flecs.script.ProgressTasks".as_ptr());
        if system == 0 {
            return;
        }
        let mut desc: sys::ecs_system_desc_t = core::mem::zeroed();
        desc.callback = Some(progress_tasks_system);
        sys::ecs_system_update(world, system, &desc);
    }
}

#[cfg(feature = "flecs_pipeline")]
unsafe extern "C-unwind" fn progress_tasks_system(it: *mut sys::ecs_iter_t) {
    // SAFETY: Flecs passes a valid iterator, with a valid world, to system callbacks.
    let world = unsafe { sys::ecs_get_world((*it).world.cast()) as *mut sys::ecs_world_t };
    // SAFETY: `world` is the valid world of the iterator.
    if unsafe { sys::ecs_rust_script_async_task_count(world) } == 0 {
        return; // don't contend for the process-wide lock on every frame
    }
    let _script_call = super::script_call_guard();
    // SAFETY: see above; the system is immediate, as this operation requires.
    unsafe { sys::ecs_script_tasks_progress(world) };
}
