//! Typed registration of script functions callable from Flecs scripts and
//! expressions (the Rust wrapper around [`sys::ecs_function_init`]).

use core::ffi::c_void;

use flecs_ecs::core::*;
use flecs_ecs::sys;

use crate::core::c_types::{
    ECS_BOOL_T, ECS_F32_T, ECS_F64_T, ECS_I32_T, ECS_I64_T, ECS_U32_T, ECS_U64_T,
};

extern crate alloc;
use alloc::boxed::Box;
use alloc::format;

/// Parameter names assigned to the arguments of a function registered through
/// [`World::script_function`] or [`World::script_async_function`].
pub(crate) const PARAM_NAMES: [&core::ffi::CStr; 4] = [c"a0", c"a1", c"a2", c"a3"];

mod private {
    /// Seals [`ScriptValue`] so it can only be implemented for the primitive
    /// types listed here.
    pub trait Sealed {}
    impl Sealed for bool {}
    impl Sealed for i32 {}
    impl Sealed for i64 {}
    impl Sealed for u32 {}
    impl Sealed for u64 {}
    impl Sealed for f32 {}
    impl Sealed for f64 {}

    /// Seals [`ScriptArgs`](super::ScriptArgs): its `values` hands raw
    /// pointers to C, so only the crate's checked impls (`()` and tuples of
    /// [`ScriptValue`](super::ScriptValue)) may exist.
    pub trait SealedArgs {}
    impl SealedArgs for () {}
    impl<A: super::ScriptValue> SealedArgs for (A,) {}
    impl<A: super::ScriptValue, B: super::ScriptValue> SealedArgs for (A, B) {}
    impl<A: super::ScriptValue, B: super::ScriptValue, C: super::ScriptValue> SealedArgs for (A, B, C) {}
    impl<A: super::ScriptValue, B: super::ScriptValue, C: super::ScriptValue, D: super::ScriptValue>
        SealedArgs for (A, B, C, D)
    {
    }
}

/// A value type that can be passed to, and returned from, a script function
/// registered with [`World::script_function`].
///
/// Implemented for the Flecs primitive types `bool`, `i32`, `i64`, `u32`,
/// `u64`, `f32` and `f64`, each mapping to its corresponding Flecs primitive
/// type entity. The trait is sealed, so it cannot be implemented outside this
/// crate.
pub trait ScriptValue: private::Sealed {
    /// The Flecs entity id of the primitive type this value maps to.
    #[doc(hidden)]
    const TYPE_ID: sys::ecs_entity_t;

    /// Reads a value of this type from `ptr`.
    ///
    /// # Safety
    ///
    /// `ptr` must point to a valid, initialized value of type [`Self::TYPE_ID`].
    #[doc(hidden)]
    unsafe fn read(ptr: *const c_void) -> Self;

    /// Writes `value` into the storage at `ptr`.
    ///
    /// # Safety
    ///
    /// `ptr` must point to writable storage of type [`Self::TYPE_ID`].
    #[doc(hidden)]
    unsafe fn write(ptr: *mut c_void, value: Self);
}

macro_rules! impl_script_value {
    ($ty:ty, $const:ident) => {
        impl ScriptValue for $ty {
            const TYPE_ID: sys::ecs_entity_t = $const;

            unsafe fn read(ptr: *const c_void) -> Self {
                // SAFETY: the caller guarantees `ptr` points to a valid `$ty`.
                unsafe { *(ptr as *const $ty) }
            }

            unsafe fn write(ptr: *mut c_void, value: Self) {
                // SAFETY: the caller guarantees `ptr` points to writable `$ty` storage.
                unsafe { *(ptr as *mut $ty) = value };
            }
        }
    };
}

impl_script_value!(bool, ECS_BOOL_T);
impl_script_value!(i32, ECS_I32_T);
impl_script_value!(i64, ECS_I64_T);
impl_script_value!(u32, ECS_U32_T);
impl_script_value!(u64, ECS_U64_T);
impl_script_value!(f32, ECS_F32_T);
impl_script_value!(f64, ECS_F64_T);

/// An argument list for a script function registered with
/// [`World::script_function`].
///
/// Implemented for `()` and tuples of one to four [`ScriptValue`] types. The
/// trait is sealed, so it cannot be implemented outside this crate.
pub trait ScriptArgs: Sized + private::SealedArgs {
    /// The number of arguments in this list.
    #[doc(hidden)]
    const LEN: usize;

    /// Fills the first [`Self::LEN`] entries of `params` with this list's
    /// argument types. Parameter names are assigned by the caller.
    #[doc(hidden)]
    fn fill_types(params: &mut [sys::ecs_script_parameter_t]);

    /// Decodes `argv` into `Self`, validating `argc` and the type of every
    /// argument before reading any value.
    ///
    /// # Safety
    ///
    /// `argv` must point to an array of at least `argc` readable
    /// [`sys::ecs_value_t`]s, exactly as passed to the script function callback
    /// by Flecs.
    #[doc(hidden)]
    unsafe fn decode(argv: *const sys::ecs_value_t, argc: i32)
    -> Result<Self, ScriptFunctionError>;

    /// Writes one value per argument into the first [`Self::LEN`] entries of
    /// `out`, pointing into `self`, for calling a function from Rust.
    #[doc(hidden)]
    fn values(&self, out: &mut [sys::ecs_value_t]);
}

impl ScriptArgs for () {
    const LEN: usize = 0;

    fn fill_types(_params: &mut [sys::ecs_script_parameter_t]) {}

    unsafe fn decode(
        _argv: *const sys::ecs_value_t,
        argc: i32,
    ) -> Result<Self, ScriptFunctionError> {
        if argc != 0 {
            return Err(ScriptFunctionError::ArgCount);
        }
        Ok(())
    }

    fn values(&self, _out: &mut [sys::ecs_value_t]) {}
}

/// Internal error returned by [`ScriptArgs::decode`] when the arguments passed
/// by the script do not match the registered signature.
///
/// This is a crate-internal detail surfaced only through the (also hidden)
/// [`ScriptArgs::decode`] method; it is not part of the stable API.
#[doc(hidden)]
#[derive(Debug)]
pub enum ScriptFunctionError {
    /// The script called the function with the wrong number of arguments.
    ArgCount,
    /// The type of the argument at `index` does not match the registered one.
    ArgType { index: usize },
}

macro_rules! count_script_args {
    () => { 0usize };
    ($head:ident $(, $tail:ident)*) => { 1usize + count_script_args!($($tail),*) };
}

macro_rules! impl_script_args {
    ($($t:ident),+) => {
        impl<$($t: ScriptValue),+> ScriptArgs for ($($t,)+) {
            const LEN: usize = count_script_args!($($t),+);

            fn fill_types(params: &mut [sys::ecs_script_parameter_t]) {
                let mut i = -1isize;
                $(
                    i += 1;
                    params[i as usize].type_ = <$t as ScriptValue>::TYPE_ID;
                )+
            }

            unsafe fn decode(
                argv: *const sys::ecs_value_t,
                argc: i32,
            ) -> Result<Self, ScriptFunctionError> {
                if argc < 0 || argc as usize != Self::LEN {
                    return Err(ScriptFunctionError::ArgCount);
                }

                // Validate every argument type before reading any value, so a
                // mismatched argument is never read as the wrong type.
                let mut i = -1isize;
                $(
                    i += 1;
                    // SAFETY: `i < Self::LEN <= argc`, so `argv.offset(i)` is
                    // within the array Flecs passed to the callback.
                    let arg = unsafe { &*argv.offset(i) };
                    if arg.type_ != <$t as ScriptValue>::TYPE_ID {
                        return Err(ScriptFunctionError::ArgType { index: i as usize });
                    }
                )+

                let mut i = -1isize;
                Ok(($({
                    i += 1;
                    // SAFETY: the type of `argv[i]` was validated above, so
                    // `arg.ptr` points to a value of type `$t`.
                    let arg = unsafe { &*argv.offset(i) };
                    unsafe { <$t as ScriptValue>::read(arg.ptr) }
                },)+))
            }

            #[allow(non_snake_case)]
            fn values(&self, out: &mut [sys::ecs_value_t]) {
                let ($($t,)+) = self;
                let mut i = 0usize;
                $(
                    out[i] = sys::ecs_value_t {
                        type_: <$t as ScriptValue>::TYPE_ID,
                        ptr: ($t as *const $t).cast_mut().cast(),
                    };
                    i += 1;
                )+
                let _ = i;
            }
        }
    };
}

impl_script_args!(A);
impl_script_args!(A, B);
impl_script_args!(A, B, C);
impl_script_args!(A, B, C, D);

/// The `extern "C-unwind"` trampoline installed as the script function's
/// callback.
///
/// Flecs invokes it when the function is called from a script or expression.
/// It decodes and type-checks the arguments, calls the Rust closure, and writes
/// the return value into the storage Flecs provides. A panic in the closure is
/// caught (so it does not unwind through Flecs' script evaluator and skip the
/// log-capture cleanup) and re-raised once the outermost script call returns.
unsafe extern "C-unwind" fn trampoline<Args, Ret, F>(
    ctx: *const sys::ecs_function_ctx_t,
    argc: i32,
    argv: *const sys::ecs_value_t,
    result: *mut sys::ecs_value_t,
) where
    Args: ScriptArgs,
    Ret: ScriptValue,
    F: Fn(Args) -> Ret + 'static,
{
    // SAFETY: Flecs always passes a valid, non-null context pointer.
    let ctx = unsafe { &*ctx };

    // SAFETY: `ctx.ctx` is the raw pointer stored in `desc.ctx` when the
    // function was registered; it points to a `F` kept alive by the world for
    // as long as the function exists.
    let func = unsafe { &*(ctx.ctx as *const F) };

    // Decode the arguments, checking the count and each type before reading.
    let args = match unsafe { Args::decode(argv, argc) } {
        Ok(args) => args,
        Err(err) => {
            report_error(err);
            return; // leave `result` untouched
        }
    };

    // Invoke the closure. In a `std` build a panic is caught, reported and
    // stored, and `None` is returned so the output stays untouched.
    let Some(value) = invoke(func, args) else {
        return;
    };

    if result.is_null() {
        return;
    }
    // SAFETY: `result` is the non-null output value Flecs passed to the
    // callback.
    let result = unsafe { &mut *result };
    if result.ptr.is_null() {
        return;
    }
    // SAFETY: `result.ptr` points to storage of the declared return type
    // (`Ret::TYPE_ID`), provided by Flecs.
    unsafe { Ret::write(result.ptr, value) };
}

/// Invokes `func`, returning its value, or `None` if it panicked.
///
/// In a `std` build the panic is caught (so it does not unwind through Flecs'
/// process-global log capture), reported as an error and stored for re-raising
/// once the outermost script call returns (see [`super::ScriptCallGuard`]).
#[cfg(feature = "std")]
fn invoke<Args, Ret, F>(func: &F, args: Args) -> Option<Ret>
where
    Args: ScriptArgs,
    Ret: ScriptValue,
    F: Fn(Args) -> Ret,
{
    match std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| func(args))) {
        Ok(value) => Some(value),
        Err(payload) => {
            report_panic();
            super::store_script_panic(payload);
            None
        }
    }
}

#[cfg(not(feature = "std"))]
fn invoke<Args, Ret, F>(func: &F, args: Args) -> Option<Ret>
where
    Args: ScriptArgs,
    Ret: ScriptValue,
    F: Fn(Args) -> Ret,
{
    Some(func(args))
}

/// Logs a script-function error through the Flecs log at error level, matching
/// the C `ecs_err` macro.
fn report_error(err: ScriptFunctionError) {
    let msg = error_message(err);
    log_error(&msg);
}

/// Returns the human-readable message for a script-function argument error,
/// matching what [`report_error`] logs.
pub(crate) fn error_message(err: ScriptFunctionError) -> alloc::string::String {
    match err {
        ScriptFunctionError::ArgCount => {
            "script function called with the wrong number of arguments".into()
        }
        ScriptFunctionError::ArgType { index } => {
            format!("script function argument {index} has an unexpected type")
        }
    }
}

/// Logs that a script function panicked, matching the C `ecs_err` macro.
#[cfg(feature = "std")]
fn report_panic() {
    log_error("script function panicked");
}

/// Logs a message through the Flecs log at error level.
fn log_error(msg: &str) {
    // Null-terminate the message; it contains no format specifiers, so calling
    // the variadic `ecs_log_` without extra arguments is safe.
    let msg = compact_str::format_compact!("{}\0", msg);
    // SAFETY: `msg` is a valid, null-terminated C string for the duration of the call.
    unsafe {
        sys::ecs_log_(
            -3,
            c"script/function.rs".as_ptr(),
            0,
            msg.as_ptr() as *const core::ffi::c_char,
        );
    }
}

/// A zeroed script-function parameter; Flecs stops reading `desc.params` at the
/// first entry whose `name` is null.
pub(crate) const fn null_param() -> sys::ecs_script_parameter_t {
    sys::ecs_script_parameter_t {
        name: core::ptr::null(),
        type_: 0,
        optional: false,
        brief: core::ptr::null(),
    }
}

impl World {
    /// Registers a script function named `name`, callable from Flecs scripts
    /// and expressions.
    ///
    /// The function can be called from a script (or expression) with the name
    /// under which it was registered, for example `add(1.5, 2.0)`. Its
    /// arguments and return value are the Flecs primitive types implemented by
    /// [`ScriptValue`], given as a tuple of one to four arguments.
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
    /// ```no_run
    /// # use flecs_ecs::prelude::*;
    /// let world = World::new();
    /// world.script_function::<(f64, f64), f64, _>("add", |(a, b): (f64, f64)| a + b);
    /// ```
    pub fn script_function<Args, Ret, F>(&self, name: &str, func: F) -> EntityView<'_>
    where
        Args: ScriptArgs,
        Ret: ScriptValue,
        F: Fn(Args) -> Ret + 'static,
    {
        let name = compact_str::format_compact!("{}\0", name);

        let mut params = [null_param(); 16];
        Args::fill_types(&mut params);
        for i in 0..Args::LEN {
            params[i].name = PARAM_NAMES[i].as_ptr();
        }

        // Box the closure and keep it alive in the world's context:
        // `ecs_function_desc_t` has no `ctx_free`, so Flecs never frees `ctx`.
        let boxed: Box<F> = Box::new(func);
        // SAFETY: the pointer points into `boxed`'s heap allocation, which stays
        // alive (`F: 'static`) and stable while `boxed` lives in the world.
        let ctx_ptr: *mut c_void = (&*boxed as *const F) as *mut c_void;

        let desc = sys::ecs_function_desc_t {
            name: name.as_ptr() as *const _,
            parent: 0,
            params,
            return_type: Ret::TYPE_ID,
            callback: Some(trampoline::<Args, Ret, F>),
            vector_callbacks: [None; 18],
            ctx: ctx_ptr,
        };

        // SAFETY: `name` and the parameter names are valid, null-terminated C
        // strings for the duration of the call, and `desc` is fully initialized
        // with a callback and a context pointer to a live `F`.
        let id = unsafe { sys::ecs_function_init(self.raw_world.as_ptr(), &desc) };

        self.world_ctx().script_functions.borrow_mut().push(boxed);

        self.entity_from_id(Entity::new(id))
    }
}
