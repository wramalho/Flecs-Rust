#![allow(dead_code)]
#![allow(unused_imports)]
#![allow(unexpected_cfgs)]

use core::ops::{Deref, DerefMut};
use std::collections::HashMap;

pub use flecs_ecs::prelude::*;

#[cfg(test)]
#[ctor::ctor]
fn init() {
    // Install the abort dispatcher through ecs_os_set_api(), once, before any test
    // thread exists. Writing ecs_os_api.abort_ directly does not last: with
    // FLECS_OS_API_IMPL, ecs_os_set_api_defaults() leaves the API "uninitialized",
    // so every ecs_os_init() (every World::new()) re-runs it and resets abort_ to
    // libc abort(). ecs_os_set_api() marks the API initialized for good.
    unsafe {
        flecs_ecs::sys::ecs_os_set_api_defaults();
        let mut api = flecs_ecs::sys::ecs_os_get_api();
        ORIGINAL_ABORT = api.abort_;
        api.abort_ = Some(abort_dispatch);
        flecs_ecs::sys::ecs_os_set_api(&mut api);
        flecs_ecs::sys::ecs_os_init();
    }

    // Use the crash handler for integration tests
    #[cfg(feature = "test-with-crash-handler")]
    test_crash_handler::register();
}

/// The OS API abort callback in place before `abort_dispatch` (written once, in `init`).
static mut ORIGINAL_ABORT: flecs_ecs::sys::ecs_os_api_abort_t = None;

std::thread_local! {
    /// Whether this thread holds a `FlecsPanicAbortGuard`.
    static GUARDED: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    /// Set by `abort_dispatch` on this thread: the libc `abort()` that Flecs calls right
    /// after `ecs_os_abort()` must be suppressed so the panic can unwind.
    static SUPPRESS_ABORT: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// Flecs `abort_` callback for the whole test binary. On a thread that holds a
/// `FlecsPanicAbortGuard` it turns `ecs_abort()` into a Rust panic; on every other
/// thread it calls the original callback, so unrelated tests still abort for real.
/// All state is thread-local: tests running in parallel cannot affect each other.
unsafe extern "C-unwind" fn abort_dispatch() {
    if !GUARDED.with(core::cell::Cell::get) {
        // SAFETY: ORIGINAL_ABORT is written once in `init`, before any test thread runs.
        if let Some(original) = unsafe { ORIGINAL_ABORT } {
            unsafe { original() };
        }
        return;
    }
    SUPPRESS_ABORT.with(|s| s.set(true));
    // Already unwinding (e.g. a Query drop fires another ecs_abort while the first
    // panic unwinds): a second panic would abort the process, so return instead; the
    // trailing abort() is suppressed by SUPPRESS_ABORT.
    if std::thread::panicking() {
        return;
    }
    panic!("flecs abort (ecs_assert / ecs_abort fired)");
}

/// Whether the C `abort()` (or macOS `__assert_rtn`) that follows `ecs_os_abort()`
/// on this thread is the one to suppress.
fn suppress_abort_on_this_thread() -> bool {
    SUPPRESS_ABORT.with(core::cell::Cell::get)
}

/// RAII guard: while it lives, a Flecs `ecs_abort()` / failed `ecs_assert()` on
/// *this thread* panics instead of aborting the process, so tests can use
/// `#[should_panic]` or `catch_unwind` for those paths. Other threads are unaffected.
///
/// # Example
/// ```ignore
/// let _guard = FlecsPanicAbortGuard::install();
/// let result = std::panic::catch_unwind(|| { /* code that calls ecs_abort */ });
/// assert!(result.is_err());
/// ```
pub struct FlecsPanicAbortGuard {
    _not_send: core::marker::PhantomData<*const ()>,
}

impl FlecsPanicAbortGuard {
    pub fn install() -> Self {
        GUARDED.with(|g| g.set(true));
        FlecsPanicAbortGuard {
            _not_send: core::marker::PhantomData,
        }
    }
}

impl Drop for FlecsPanicAbortGuard {
    fn drop(&mut self) {
        GUARDED.with(|g| g.set(false));
        SUPPRESS_ABORT.with(|s| s.set(false));
    }
}

// Override libc abort() for the test binary only. With a guard held, ecs_abort
// expands to ecs_os_abort() [-> abort_dispatch -> panic!()] followed by abort(); this
// override returns from that abort() on the same thread only, so the panic can
// unwind. Every other abort() (other threads, heap corruption, panics that cannot
// unwind) still kills the process.
//
// On Windows MSVC, #[no_mangle] abort conflicts with ucrt.lib (LNK2005). This
// override is not needed there: abort_dispatch is extern "C-unwind", so the Rust
// unwind propagates through C frames and the abort() line in ecs_abort is never
// reached.
#[cfg(not(target_os = "windows"))]
#[unsafe(no_mangle)]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe extern "C" fn abort() {
    if suppress_abort_on_this_thread() {
        return;
    }
    libc::raise(libc::SIGABRT);
}

// macOS: C assert(e) calls __assert_rtn, not abort() directly.
#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe extern "C" fn __assert_rtn(
    _func: *const core::ffi::c_char,
    _file: *const core::ffi::c_char,
    _line: core::ffi::c_int,
    _expr: *const core::ffi::c_char,
) {
    if suppress_abort_on_this_thread() {
        return;
    }
    libc::raise(libc::SIGABRT);
}
#[derive(Debug, Component, Clone, Copy)]
pub struct Count(pub i32);

impl Deref for Count {
    type Target = i32;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl PartialEq<i32> for &mut Count {
    fn eq(&self, other: &i32) -> bool {
        self.0 == *other
    }
}

#[derive(Component)]
pub struct QueryWrapper {
    pub query_entity: Entity,
}

#[derive(Component)]
pub struct Likes;

#[derive(Component)]
pub struct Apples;

#[derive(Component)]
pub struct Pears;

#[derive(Component)]
pub struct Eats;

#[derive(Component)]
pub struct SelfRef {
    pub value: Entity,
}

#[derive(Component)]
pub struct EntityRef {
    pub value: Entity,
}

#[derive(Component)]
pub struct SelfRef2 {
    pub value: Entity,
}

#[derive(Component, Clone, Debug)]
pub struct Value {
    pub value: i32,
}

#[derive(Component, Clone, Debug)]
pub struct Value2 {
    pub value: i32,
}

#[derive(Component, Clone)]
pub struct Value3 {
    pub value: i32,
}

#[derive(Component, Clone)]
pub struct Value4 {
    pub value: i32,
}
#[derive(Debug, Component, Default, Clone, Copy)]
pub struct Position {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Component, Default)]
#[flecs(meta)]
pub struct Point {
    x: f32,
    pub y: f32,
}

impl Point {
    pub fn new(x: f32, y: f32) -> Self {
        Point { x, y }
    }
}

#[derive(Debug, Component, Default, Clone)]
pub struct Velocity {
    pub x: i32,
    pub y: i32,
}

#[derive(Component)]
pub struct MyStruct {
    pub x: i32,
    pub y: i32,
}

#[derive(Component)]
pub struct Other {
    pub value: i32,
}

#[derive(Component, Default)]
pub struct Mass {
    pub value: i32,
}

#[derive(Component)]
pub struct TypeA {
    pub value: i32,
}

#[derive(Component)]
pub struct Prefab {}

#[derive(Component)]
pub struct Obj {}

#[derive(Component)]
pub struct Obj2 {}

#[derive(Component)]
pub struct Rel {}

#[derive(Component, Default)]
pub struct RelFoo {
    pub foo: u32,
}

#[derive(Component)]
pub struct Alice {}

#[derive(Component)]
pub struct Bob {}

#[derive(Component, Debug)]
pub struct Tag;

#[derive(Component)]
pub struct TagA {}

#[derive(Component)]
pub struct TagB {}

#[derive(Component)]
pub struct TagC {}

#[derive(Component)]
pub struct TagD {}

#[derive(Component)]
pub struct TagE {}

#[derive(Component)]
pub struct TagF {}

#[derive(Component)]
pub struct TagG {}

#[derive(Component)]
pub struct TagH {}

#[derive(Component)]
pub struct TagI {}

#[derive(Component)]
pub struct TagJ {}

#[derive(Component)]
pub struct TagK {}

#[derive(Component)]
pub struct TagL {}

#[derive(Component)]
pub struct TagM {}

#[derive(Component)]
pub struct TagN {}

#[derive(Component)]
pub struct TagO {}

#[derive(Component)]
pub struct TagP {}

#[derive(Component)]
pub struct TagQ {}

#[derive(Component)]
pub struct TagR {}

#[derive(Component)]
pub struct TagS {}

#[derive(Component)]
pub struct TagT {}

#[derive(Component)]
pub struct TagV {}

#[derive(Component)]
pub struct TagX {}

#[derive(Component)]
pub struct Parent;

#[derive(Component)]
pub struct EntityType;

#[derive(Component)]
pub struct Base;
#[derive(Component)]
pub struct Head;

#[derive(Component)]
pub struct Turret;

#[derive(Component)]
pub struct Beam;
#[derive(Component)]
pub struct Railgun;

#[derive(Component)]
pub struct Foo;

#[derive(Component)]
pub struct Bar;

#[derive(Component)]
pub struct First;

#[derive(Component, Clone, Copy)]
pub struct Count2 {
    pub a: i32,
    pub b: i32,
}

#[derive(Component)]
pub struct Pod {
    pub value: i32,
    pub clone_count: u32,
    pub drop_count: u32,
    pub ctor_count: u32,
}

impl Default for Pod {
    fn default() -> Self {
        Pod {
            value: 0,
            clone_count: 0,
            drop_count: 0,
            ctor_count: 1,
        }
    }
}

impl Pod {
    #[allow(dead_code)]
    pub fn new(value: i32) -> Self {
        Pod {
            value,
            clone_count: 0,
            drop_count: 0,
            ctor_count: 1,
        }
    }
}

impl Clone for Pod {
    fn clone(&self) -> Self {
        Pod {
            value: self.value,
            clone_count: self.clone_count + 1,
            drop_count: 0,
            ctor_count: 0,
        }
    }
}

impl Drop for Pod {
    fn drop(&mut self) {
        self.drop_count += 1;
    }
}

#[derive(Component)]
pub struct Template<T: Send + Sync + 'static> {
    pub value: T,
}

#[derive(Component, Default)]
pub struct Templatex {
    pub value: String,
}

#[derive(Component)]
pub struct CompA {}

pub mod a {
    use flecs_ecs::prelude::*;

    #[derive(Component)]
    pub struct Comp {}
}

pub mod ns {
    use flecs_ecs::prelude::*;

    #[derive(Component)]
    pub struct FooComp;

    thread_local! {
        pub static SYSTEM_INVOKE_COUNT: core::cell::RefCell<u32> = const { core::cell::RefCell::new(0) };
    }

    pub fn increment_invoke_count() {
        SYSTEM_INVOKE_COUNT.with(|c| *c.borrow_mut() += 1);
    }

    pub fn get_invoke_count() -> u32 {
        SYSTEM_INVOKE_COUNT.with(|c| *c.borrow())
    }

    pub fn reset_invoke_count() {
        SYSTEM_INVOKE_COUNT.with(|c| *c.borrow_mut() = 0);
    }

    thread_local! {
        pub static IMPORT_COUNT: core::cell::RefCell<i32> = const { core::cell::RefCell::new(0) };
    }

    pub fn get_import_count() -> i32 {
        IMPORT_COUNT.with(|c| *c.borrow())
    }

    pub fn reset_import_count() {
        IMPORT_COUNT.with(|c| *c.borrow_mut() = 0);
    }

    #[derive(Component)]
    pub struct NamespaceModule;

    impl Module for NamespaceModule {
        fn module(world: &World) {
            IMPORT_COUNT.with(|c| *c.borrow_mut() += 1);
            world.module::<NamespaceModule>("NamespaceModule");
            world.component::<FooComp>();

            world.system::<&FooComp>().run(|mut it| {
                while it.next() {
                    increment_invoke_count();
                }
            });
        }
    }
}

pub fn create_world_with_flags<T: ComponentId + Default + DataComponent + ComponentType<Struct>>()
-> World {
    let world = World::new();

    internal_register_component::<false, false, T>(&world, core::ptr::null());
    world.set(T::default());

    world
}
