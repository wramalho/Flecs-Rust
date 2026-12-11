//! Script methods ([`sys::ecs_method_init`]) and calling script functions and
//! methods from Rust ([`sys::ecs_function_call`], [`sys::ecs_method_call`]).

use core::ffi::c_void;
use core::mem::MaybeUninit;

use flecs_ecs::core::*;
use flecs_ecs::sys;

use super::function::{PARAM_NAMES, ScriptArgs, ScriptValue, error_message, null_param};

extern crate alloc;
use alloc::boxed::Box;

/// What a method's callback needs: the closure and the type it is a method of.
pub(super) struct MethodCtx<F> {
    /// Component id of the instance type.
    pub(super) instance_type: sys::ecs_entity_t,
    pub(super) func: F,
}

/// The `extern "C-unwind"` callback of a method registered with
/// [`World::script_method`].
///
/// Flecs passes the instance as `argv[0]`, followed by `argc` arguments.
unsafe extern "C-unwind" fn method_trampoline<T, Args, Ret, F>(
    ctx: *const sys::ecs_function_ctx_t,
    argc: i32,
    argv: *const sys::ecs_value_t,
    result: *mut sys::ecs_value_t,
) where
    T: 'static,
    Args: ScriptArgs,
    Ret: ScriptValue,
    F: Fn(&T, Args) -> Ret + 'static,
{
    // SAFETY: Flecs always passes a valid, non-null context pointer.
    let ctx = unsafe { &*ctx };
    // SAFETY: `ctx.ctx` is the `MethodCtx<F>` stored when the method was
    // registered, kept alive by the world for as long as the method exists.
    let method = unsafe { &*(ctx.ctx as *const MethodCtx<F>) };

    if argv.is_null() {
        log_error("script method called without an instance");
        return;
    }
    // SAFETY: methods always receive the instance as `argv[0]`.
    let instance = unsafe { &*argv };
    if instance.type_ != method.instance_type || instance.ptr.is_null() {
        log_error("script method called on an instance of another type");
        return;
    }

    // SAFETY: `argv` holds the instance followed by `argc` arguments.
    let args = match unsafe { Args::decode(argv.add(1), argc) } {
        Ok(args) => args,
        Err(err) => {
            log_error(&error_message(err));
            return;
        }
    };

    // SAFETY: the type of the instance was checked to be `T`'s component id,
    // so `ptr` points to a valid `T`, owned by the caller for the call.
    let this = unsafe { &*(instance.ptr as *const T) };

    let Some(value) = invoke(|| (method.func)(this, args)) else {
        return;
    };

    if result.is_null() {
        return;
    }
    // SAFETY: `result` is the non-null output value Flecs passed.
    let result = unsafe { &mut *result };
    if result.ptr.is_null() {
        return;
    }
    // SAFETY: `result.ptr` points to storage of the declared return type.
    unsafe { Ret::write(result.ptr, value) };
}

/// Runs `f`, catching a panic as the function trampoline does.
#[cfg(feature = "std")]
fn invoke<R>(f: impl FnOnce() -> R) -> Option<R> {
    match std::panic::catch_unwind(core::panic::AssertUnwindSafe(f)) {
        Ok(value) => Some(value),
        Err(payload) => {
            log_error("script method panicked");
            super::store_script_panic(payload);
            None
        }
    }
}

#[cfg(not(feature = "std"))]
fn invoke<R>(f: impl FnOnce() -> R) -> Option<R> {
    Some(f())
}

/// Logs a message through the Flecs log at error level.
pub(super) fn log_error(msg: &str) {
    let msg = compact_str::format_compact!("{}\0", msg);
    // SAFETY: `msg` is a valid, null-terminated C string without format
    // specifiers for the duration of the call.
    unsafe {
        sys::ecs_log_(
            -3,
            c"script/method.rs".as_ptr(),
            0,
            msg.as_ptr() as *const core::ffi::c_char,
        );
    }
}

/// Whether `f` is an async function. `async_callback` exists in the C struct
/// only when Flecs is built with `FLECS_SCRIPT_ASYNC`, so without the
/// `flecs_script_async` feature no function is async and the field isn't read.
#[cfg(feature = "flecs_script_async")]
fn is_async(f: &sys::ecs_script_function_t) -> bool {
    f.async_callback.is_some()
}

/// Whether `f` is an async function: never, without `flecs_script_async`.
#[cfg(not(feature = "flecs_script_async"))]
fn is_async(_f: &sys::ecs_script_function_t) -> bool {
    false
}

/// Checks that `function` is a script function (or method, per `component`),
/// async or not per `asynchronous`, whose parameters are exactly `Args` and
/// whose return type is `Ret`, so that calling it can't trip a Flecs assertion.
pub(super) fn check_signature<Args: ScriptArgs, Ret: ScriptValue>(
    world: &World,
    function: sys::ecs_entity_t,
    component: sys::ecs_id_t,
    asynchronous: bool,
) -> bool {
    if function == 0 || !world.is_alive(function) {
        return false;
    }
    // SAFETY: the world is valid; a non-null result points to the component.
    let f = unsafe { sys::ecs_get_id(world.ptr_mut(), function, component) }
        as *const sys::ecs_script_function_t;
    if f.is_null() {
        return false;
    }
    // SAFETY: checked non-null above; the component lives while we read it.
    let f = unsafe { &*f };
    let callable = if asynchronous {
        is_async(f)
    } else {
        f.callback.is_some() && !is_async(f)
    };
    if !callable || f.return_type != Ret::TYPE_ID {
        return false;
    }
    let count = f.params.count;
    if count < 0 || count as usize != Args::LEN {
        return false;
    }
    let mut expected = [null_param(); 16];
    Args::fill_types(&mut expected);
    let params = f.params.array as *const sys::ecs_script_parameter_t;
    (0..Args::LEN).all(|i| {
        // SAFETY: `i < count`, the number of parameters in the vector.
        unsafe { (*params.add(i)).type_ == expected[i].type_ }
    })
}

impl World {
    /// Registers a script method named `name` on the component type `T`.
    ///
    /// Scripts and expressions call it on a value of type `T`, for example
    /// `p.length()` or `$this[Position].scaled(2.0)`. The closure gets the
    /// instance and a tuple of zero to four [`ScriptValue`] arguments, and
    /// returns a [`ScriptValue`]. Values of `T` that scripts build use the
    /// component's reflection data, so register it with `#[flecs(meta)]`, and
    /// scripts copy them (a `const` of type `T`), so `T` implements `Clone`.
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
    /// #[derive(Component, Clone)]
    /// #[flecs(meta)]
    /// struct Position {
    ///     x: f64,
    ///     y: f64,
    /// }
    ///
    /// let world = World::new();
    /// world.script_method::<Position, (), f64, _>("length", |p, ()| p.x.hypot(p.y));
    /// world.script_method::<Position, (f64,), f64, _>("dot_x", |p, (x,)| p.x * x);
    /// ```
    ///
    /// # See also
    ///
    /// * [`World::call_script_method`]
    /// * C API: `ecs_method_init`
    pub fn script_method<T, Args, Ret, F>(&self, name: &str, func: F) -> EntityView<'_>
    where
        T: ComponentId + DataComponent,
        Args: ScriptArgs,
        Ret: ScriptValue,
        F: Fn(&T, Args) -> Ret + 'static,
    {
        let instance_type = *self.component_id::<T>();
        let name = compact_str::format_compact!("{}\0", name);

        let mut params = [null_param(); 16];
        Args::fill_types(&mut params);
        for (i, param) in params.iter_mut().enumerate().take(Args::LEN) {
            param.name = PARAM_NAMES[i].as_ptr();
        }

        // `ecs_function_desc_t` has no `ctx_free`: the world keeps the box.
        let boxed: Box<MethodCtx<F>> = Box::new(MethodCtx {
            instance_type,
            func,
        });
        let ctx_ptr: *mut c_void = (&*boxed as *const MethodCtx<F>) as *mut c_void;

        let desc = sys::ecs_function_desc_t {
            name: name.as_ptr() as *const _,
            parent: instance_type,
            params,
            return_type: Ret::TYPE_ID,
            callback: Some(method_trampoline::<T, Args, Ret, F>),
            vector_callbacks: [None; 18],
            ctx: ctx_ptr,
        };

        // SAFETY: the strings are null-terminated for the call, and `desc` is
        // fully initialized with a callback and a context to a live `MethodCtx`.
        let id = unsafe { sys::ecs_method_init(self.raw_world.as_ptr(), &desc) };

        self.world_ctx().script_functions.borrow_mut().push(boxed);

        self.entity_from_id(Entity::new(id))
    }

    /// Calls a script function from Rust: one registered with
    /// [`World::script_function`], defined in C, or built into Flecs.
    ///
    /// # Returns
    ///
    /// The result, or `None` when `function` is not a function that takes
    /// exactly `Args` and returns `Ret` (async functions included), or when it
    /// reports an error.
    ///
    /// # Panics
    ///
    /// Re-raises a panic of a Rust function it calls.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use flecs_ecs::prelude::*;
    /// let world = World::new();
    /// let add = world.script_function::<(f64, f64), f64, _>("add", |(a, b)| a + b);
    /// assert_eq!(world.call_script_function::<_, f64>(add, (1.0, 2.0)), Some(3.0));
    /// ```
    ///
    /// # See also
    ///
    /// * C API: `ecs_function_call`
    pub fn call_script_function<Args, Ret>(
        &self,
        function: impl Into<Entity>,
        args: Args,
    ) -> Option<Ret>
    where
        Args: ScriptArgs,
        Ret: ScriptValue,
    {
        let function = *function.into();
        // SAFETY: reads a C global set when the script addon is imported.
        let component = unsafe { sys::FLECS_IDEcsScriptFunctionID_ };
        if !check_signature::<Args, Ret>(self, function, component, false) {
            return None;
        }

        let _script_call = super::script_call_guard();
        let mut argv = [sys::ecs_value_t {
            type_: 0,
            ptr: core::ptr::null_mut(),
        }; 4];
        args.values(&mut argv);
        // Zero is a valid value of every `ScriptValue` type.
        let mut out = MaybeUninit::<Ret>::zeroed();
        let mut result = sys::ecs_value_t {
            type_: Ret::TYPE_ID,
            ptr: out.as_mut_ptr().cast(),
        };
        // SAFETY: the signature was checked above, `argv` points to `Args::LEN`
        // values that live in `args`, and `result` to storage of type `Ret`.
        let rc = unsafe {
            sys::ecs_function_call(
                self.raw_world.as_ptr(),
                function,
                Args::LEN as i32,
                argv.as_ptr(),
                &mut result,
            )
        };
        // SAFETY: zero-initialized, and only written as a `Ret` since.
        (rc == 0).then(|| unsafe { out.assume_init() })
    }

    /// Calls a script method on `instance` from Rust: one registered with
    /// [`World::script_method`] on `T`, or defined in C on `T`'s component.
    /// It takes `&mut T` because a method defined in C may change the instance.
    ///
    /// # Returns
    ///
    /// The result, or `None` when `method` is not a method of `T` that takes
    /// exactly `Args` and returns `Ret`, or when it reports an error.
    ///
    /// # Panics
    ///
    /// Re-raises a panic of a Rust method it calls.
    ///
    /// # See also
    ///
    /// * C API: `ecs_method_call`
    pub fn call_script_method<T, Args, Ret>(
        &self,
        method: impl Into<Entity>,
        instance: &mut T,
        args: Args,
    ) -> Option<Ret>
    where
        T: ComponentId + DataComponent,
        Args: ScriptArgs,
        Ret: ScriptValue,
    {
        let method = *method.into();
        let instance_type = *self.component_id::<T>();
        // SAFETY: reads a C global set when the script addon is imported.
        let component = unsafe { sys::FLECS_IDEcsScriptMethodID_ };
        if !check_signature::<Args, Ret>(self, method, component, false) {
            return None;
        }
        // SAFETY: the world is valid and `method` is alive (checked above).
        let parent = unsafe { sys::ecs_get_parent(self.raw_world.as_ptr(), method) };
        if parent != instance_type {
            return None;
        }

        let _script_call = super::script_call_guard();
        let this = sys::ecs_value_t {
            type_: instance_type,
            ptr: (instance as *mut T).cast(),
        };
        let mut argv = [sys::ecs_value_t {
            type_: 0,
            ptr: core::ptr::null_mut(),
        }; 4];
        args.values(&mut argv);
        let mut out = MaybeUninit::<Ret>::zeroed();
        let mut result = sys::ecs_value_t {
            type_: Ret::TYPE_ID,
            ptr: out.as_mut_ptr().cast(),
        };
        // SAFETY: as in `call_script_function`; `this` points to a live `T` of
        // the method's type, which a method defined in C may modify.
        let rc = unsafe {
            sys::ecs_method_call(
                self.raw_world.as_ptr(),
                method,
                &this,
                Args::LEN as i32,
                argv.as_ptr(),
                &mut result,
            )
        };
        // SAFETY: zero-initialized, and only written as a `Ret` since.
        (rc == 0).then(|| unsafe { out.assume_init() })
    }
}
