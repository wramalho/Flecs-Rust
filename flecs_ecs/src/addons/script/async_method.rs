//! Async script methods ([`sys::ecs_async_method_init`]) and calling async
//! script functions from Rust ([`sys::ecs_async_function_call`]).

use core::ffi::{CStr, c_void};
use core::marker::PhantomData;
use core::ptr::NonNull;

use flecs_ecs::core::*;
use flecs_ecs::sys;

use super::ScriptPromise;
use super::function::{PARAM_NAMES, ScriptArgs, ScriptValue, error_message, null_param};
use super::method::{MethodCtx, check_signature, log_error};

extern crate alloc;
use alloc::boxed::Box;
use alloc::string::String;

#[cfg(feature = "std")]
extern crate std;

/// The `extern "C-unwind"` callback of an async method registered with
/// [`World::script_async_method`].
///
/// Flecs passes the instance as `argv[0]`, followed by `argc` arguments, and a
/// future retained on behalf of the callback, which the promise owns from the
/// start, so it is released exactly once on every path.
unsafe extern "C-unwind" fn async_method_trampoline<T, Args, Ret, F>(
    ctx: *const sys::ecs_function_ctx_t,
    argc: i32,
    argv: *const sys::ecs_value_t,
    future: *mut sys::ecs_script_future_t,
) where
    T: 'static,
    Args: ScriptArgs,
    Ret: ScriptValue,
    F: Fn(&T, Args, ScriptPromise<Ret>) + 'static,
{
    // SAFETY: Flecs always passes a valid, non-null context pointer.
    let ctx = unsafe { &*ctx };
    // SAFETY: `ctx.ctx` is the `MethodCtx<F>` stored when the method was
    // registered, kept alive by the world for as long as the method exists.
    let method = unsafe { &*(ctx.ctx as *const MethodCtx<F>) };

    // SAFETY: `future` is the non-null future Flecs retained for this callback.
    let promise = unsafe { ScriptPromise::<Ret>::from_raw(future) };

    if argv.is_null() {
        promise.reject("script method called without an instance");
        return;
    }
    // SAFETY: methods always receive the instance as `argv[0]`.
    let instance = unsafe { &*argv };
    if instance.type_ != method.instance_type || instance.ptr.is_null() {
        promise.reject("script method called on an instance of another type");
        return;
    }

    // SAFETY: `argv` holds the instance followed by `argc` arguments.
    let args = match unsafe { Args::decode(argv.add(1), argc) } {
        Ok(args) => args,
        Err(err) => {
            promise.reject(&error_message(err));
            return;
        }
    };

    // SAFETY: the type of the instance was checked to be `T`'s component id,
    // so `ptr` points to a valid `T`, owned by the caller for the call.
    let this = unsafe { &*(instance.ptr as *const T) };

    invoke(|| (method.func)(this, args, promise));
}

/// Runs `f`, catching a panic as the async function trampoline does. The
/// promise moved into `f` rejects and releases the future when it unwinds.
#[cfg(feature = "std")]
fn invoke(f: impl FnOnce()) {
    if let Err(payload) = std::panic::catch_unwind(core::panic::AssertUnwindSafe(f)) {
        log_error("script method panicked");
        super::store_script_panic(payload);
    }
}

#[cfg(not(feature = "std"))]
fn invoke(f: impl FnOnce()) {
    f();
}

/// The state of a [`ScriptFuture`].
#[derive(Debug, PartialEq, Eq)]
pub enum ScriptFutureStatus<T> {
    /// The async function has not completed the future yet.
    Pending,
    /// The future was resolved with this value.
    Resolved(T),
    /// The future was rejected.
    Rejected {
        /// The error message.
        message: String,
        /// The error entity scripts can catch, if the future was rejected with
        /// one (see [`ScriptPromise::reject_with`]).
        error: Option<Entity>,
    },
    /// The future was cancelled.
    Cancelled,
}

/// The result of calling an async script function from Rust, with
/// [`World::call_script_async_function`].
///
/// The async function completes it now or later, possibly from another thread;
/// [`ScriptFuture::status`] reads its state without blocking. Dropping the
/// future releases it, and leaves the function free to complete it anyway.
///
/// `ScriptFuture` borrows the world, because cancelling calls back into the
/// function that may use it.
pub struct ScriptFuture<'w, T: ScriptValue> {
    future: NonNull<sys::ecs_script_future_t>,
    /// Bound to the world, and `!Send`: cancelling calls into it.
    _world: PhantomData<(&'w World, *const ())>,
    _value: PhantomData<fn() -> T>,
}

impl<T: ScriptValue> ScriptFuture<'_, T> {
    /// Returns the state of the future, with the value once it is resolved.
    pub fn status(&self) -> ScriptFutureStatus<T> {
        let future = self.future.as_ptr();
        // SAFETY: `future` is a valid future retained on behalf of this handle;
        // the getters are threadsafe, and what they return is owned by the
        // future and valid until it is released.
        unsafe {
            match sys::ecs_script_future_status(future) {
                sys::ecs_script_future_status_t_EcsScriptFutureResolved => {
                    let value = sys::ecs_script_future_get_value(future);
                    if value.is_null() || (*value).type_ != T::TYPE_ID || (*value).ptr.is_null() {
                        return ScriptFutureStatus::Rejected {
                            message: "script future resolved without a value".into(),
                            error: None,
                        };
                    }
                    ScriptFutureStatus::Resolved(T::read((*value).ptr))
                }
                sys::ecs_script_future_status_t_EcsScriptFutureRejected => {
                    let message = sys::ecs_script_future_get_error(future);
                    let message = if message.is_null() {
                        String::new()
                    } else {
                        CStr::from_ptr(message).to_string_lossy().into_owned()
                    };
                    let error = sys::ecs_script_future_get_error_id(future);
                    ScriptFutureStatus::Rejected {
                        message,
                        error: (error != 0).then(|| Entity::new(error)),
                    }
                }
                sys::ecs_script_future_status_t_EcsScriptFutureCancelled => {
                    ScriptFutureStatus::Cancelled
                }
                _ => ScriptFutureStatus::Pending,
            }
        }
    }

    /// Returns the value once the future is resolved.
    pub fn value(&self) -> Option<T> {
        match self.status() {
            ScriptFutureStatus::Resolved(value) => Some(value),
            _ => None,
        }
    }

    /// Cancels the future if it is still pending: the async function sees
    /// [`ScriptPromise::is_cancelled`], and can no longer complete it.
    pub fn cancel(&self) {
        let _script_call = super::script_call_guard();
        // SAFETY: `future` is a valid future retained on behalf of this handle,
        // and the world it calls back into is borrowed by it.
        unsafe { sys::ecs_script_future_cancel(self.future.as_ptr()) };
    }
}

impl<T: ScriptValue + core::fmt::Debug> core::fmt::Debug for ScriptFuture<'_, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("ScriptFuture").field(&self.status()).finish()
    }
}

impl<T: ScriptValue> Drop for ScriptFuture<'_, T> {
    fn drop(&mut self) {
        // SAFETY: the reference `ecs_async_function_call` retained for the
        // caller, released exactly once.
        unsafe { sys::ecs_script_future_release(self.future.as_ptr()) };
    }
}

impl World {
    /// Registers an async script method named `name` on the component type `T`.
    ///
    /// Like [`World::script_method`], but scripts `await` it, as with
    /// [`World::script_async_function`]: `const v = await p.fetch()`. The
    /// closure gets the instance, a tuple of zero to four [`ScriptValue`]
    /// arguments and a [`ScriptPromise`] to complete now or later. The instance
    /// is only valid during the call, so copy what is needed later.
    ///
    /// The closure is stored in the world and dropped with it.
    ///
    /// # Returns
    ///
    /// The method entity, a child of `T`'s component entity.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use flecs_ecs::prelude::*;
    /// # use flecs_ecs::addons::script::*;
    /// #[derive(Component, Clone)]
    /// #[flecs(meta)]
    /// struct Position {
    ///     x: f64,
    ///     y: f64,
    /// }
    ///
    /// let world = World::new();
    /// world.script_async_method::<Position, (), f64, _>("length", |p, (), promise| {
    ///     promise.resolve(p.x.hypot(p.y));
    /// });
    /// ```
    ///
    /// # See also
    ///
    /// * C API: `ecs_async_method_init`
    pub fn script_async_method<T, Args, Ret, F>(&self, name: &str, func: F) -> EntityView<'_>
    where
        T: ComponentId + DataComponent,
        Args: ScriptArgs,
        Ret: ScriptValue,
        F: Fn(&T, Args, ScriptPromise<Ret>) + 'static,
    {
        let instance_type = *self.component_id::<T>();
        let name = compact_str::format_compact!("{}\0", name);

        let mut params = [null_param(); 16];
        Args::fill_types(&mut params);
        for (i, param) in params.iter_mut().enumerate().take(Args::LEN) {
            param.name = PARAM_NAMES[i].as_ptr();
        }

        // `ecs_async_function_desc_t` has no `ctx_free`: the world keeps the box.
        let boxed: Box<MethodCtx<F>> = Box::new(MethodCtx {
            instance_type,
            func,
        });
        let ctx_ptr: *mut c_void = (&*boxed as *const MethodCtx<F>) as *mut c_void;

        let desc = sys::ecs_async_function_desc_t {
            name: name.as_ptr() as *const _,
            parent: instance_type,
            params,
            return_type: Ret::TYPE_ID,
            callback: Some(async_method_trampoline::<T, Args, Ret, F>),
            cancel: None,
            ctx: ctx_ptr,
        };

        // SAFETY: the strings are null-terminated for the call, and `desc` is
        // fully initialized with a callback and a context to a live `MethodCtx`.
        let id = unsafe { sys::ecs_async_method_init(self.raw_world.as_ptr(), &desc) };

        self.world_ctx().script_functions.borrow_mut().push(boxed);

        self.entity_from_id(Entity::new(id))
    }

    /// Calls an async script function from Rust: one registered with
    /// [`World::script_async_function`], or defined in C.
    ///
    /// The function is called right away and gets a promise for the returned
    /// [`ScriptFuture`], which it completes now or later.
    ///
    /// # Returns
    ///
    /// The future, or `None` when `function` is not an async function that
    /// takes exactly `Args` and returns `Ret`.
    ///
    /// # Panics
    ///
    /// Re-raises a panic of a Rust function it calls.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use flecs_ecs::prelude::*;
    /// # use flecs_ecs::addons::script::*;
    /// let world = World::new();
    /// let double = world.script_async_function("double", |(x,): (f64,), p: ScriptPromise<f64>| {
    ///     p.resolve(x * 2.0);
    /// });
    /// let future = world.call_script_async_function::<_, f64>(double, (1.5,)).unwrap();
    /// assert_eq!(future.value(), Some(3.0));
    /// ```
    ///
    /// # See also
    ///
    /// * C API: `ecs_async_function_call`
    pub fn call_script_async_function<Args, Ret>(
        &self,
        function: impl Into<Entity>,
        args: Args,
    ) -> Option<ScriptFuture<'_, Ret>>
    where
        Args: ScriptArgs,
        Ret: ScriptValue,
    {
        let function = *function.into();
        // SAFETY: reads a C global set when the script addon is imported.
        let component = unsafe { sys::FLECS_IDEcsScriptFunctionID_ };
        if !check_signature::<Args, Ret>(self, function, component, true) {
            return None;
        }

        let _script_call = super::script_call_guard();
        let mut argv = [sys::ecs_value_t {
            type_: 0,
            ptr: core::ptr::null_mut(),
        }; 4];
        args.values(&mut argv);
        // SAFETY: the signature was checked above, and `argv` points to
        // `Args::LEN` values that live in `args` for the call.
        let future = unsafe {
            sys::ecs_async_function_call(
                self.raw_world.as_ptr(),
                function,
                Args::LEN as i32,
                argv.as_ptr(),
            )
        };
        NonNull::new(future).map(|future| ScriptFuture {
            future,
            _world: PhantomData,
            _value: PhantomData,
        })
    }
}
