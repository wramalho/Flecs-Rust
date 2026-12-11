//! What `OnAdd` hooks and observers see when `set()` adds a component.
//!
//! `set()` skips the constructor of a new component, as there is nothing to
//! construct it with but the value it is about to write. Hooks and observers that
//! run while the component is added must still never see uninitialized memory:
//!
//! - a type that implements `Default` is default constructed first, as `set()` does
//!   in the C++ API, and then assigned the value;
//! - a type without `Default` gets the value itself before any hook or observer runs.
//!
//! Every value is counted, so the tests also catch a value that is dropped twice
//! or never.
#![allow(dead_code)]

use crate::common_test::*;
use core::cell::{Cell, RefCell};
use rstest::rstest;
use rstest_reuse::*;

thread_local! {
    static LIVE: Cell<i64> = const { Cell::new(0) };
    static MADE: Cell<i64> = const { Cell::new(0) };
    static SEEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn live() -> i64 {
    LIVE.with(Cell::get)
}

fn made() -> i64 {
    MADE.with(Cell::get)
}

fn seen() -> Vec<String> {
    SEEN.with(|s| s.borrow().clone())
}

fn see(s: &str) {
    SEEN.with(|v| v.borrow_mut().push(s.to_string()));
}

fn reset() {
    LIVE.with(|l| l.set(0));
    MADE.with(|l| l.set(0));
    SEEN.with(|v| v.borrow_mut().clear());
}

#[derive(Component, Debug)]
struct WithDefault {
    s: String,
}

impl WithDefault {
    fn new(s: &str) -> Self {
        LIVE.with(|l| l.set(l.get() + 1));
        MADE.with(|l| l.set(l.get() + 1));
        Self { s: s.to_string() }
    }
}

impl Default for WithDefault {
    fn default() -> Self {
        Self::new("default")
    }
}

impl Drop for WithDefault {
    fn drop(&mut self) {
        LIVE.with(|l| l.set(l.get() - 1));
    }
}

#[derive(Component, Debug)]
struct NoDefault {
    s: String,
}

impl NoDefault {
    fn new(s: &str) -> Self {
        LIVE.with(|l| l.set(l.get() + 1));
        MADE.with(|l| l.set(l.get() + 1));
        Self { s: s.to_string() }
    }
}

impl Drop for NoDefault {
    fn drop(&mut self) {
        LIVE.with(|l| l.set(l.get() - 1));
    }
}

/// A plain-old-data type without `Default`: no hooks, so its tables take the
/// fast path that copies columns without constructing anything.
#[derive(Component, Debug, Clone, Copy)]
struct PodNoDefault {
    v: u32,
}

trait Named: ComponentId<UnderlyingType = Self> + DataComponent + core::fmt::Debug {
    fn make(s: &str) -> Self;
    fn text(&self) -> &str;
    fn text_mut(&mut self) -> &mut String;
}

impl Named for WithDefault {
    fn make(s: &str) -> Self {
        Self::new(s)
    }
    fn text(&self) -> &str {
        &self.s
    }
    fn text_mut(&mut self) -> &mut String {
        &mut self.s
    }
}

impl Named for NoDefault {
    fn make(s: &str) -> Self {
        Self::new(s)
    }
    fn text(&self) -> &str {
        &self.s
    }
    fn text_mut(&mut self) -> &mut String {
        &mut self.s
    }
}

#[derive(Clone, Copy, Debug)]
enum Storage {
    Table,
    Sparse,
    DontFragment,
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    Now,
    Deferred,
}

fn storage<T: ComponentId>(world: &World, storage: Storage) {
    match storage {
        Storage::Table => {
            world.component::<T>();
        }
        Storage::Sparse => {
            world.component::<T>().add_trait::<flecs::Sparse>();
        }
        Storage::DontFragment => {
            world.component::<T>().add_trait::<flecs::DontFragment>();
        }
    }
}

fn set_with<T: Named>(world: &World, e: Entity, mode: Mode, s: &str) {
    match mode {
        Mode::Now => {
            world.entity_from_id(e).set(T::make(s));
        }
        Mode::Deferred => {
            world.defer(|stage| {
                world
                    .entity_from_id(e)
                    .mut_current_stage(stage)
                    .set(T::make(s));
            });
        }
    }
}

fn final_text<T: Named>(world: &World, e: Entity) -> String {
    world.entity_from_id(e).get::<&T>(|v| v.text().to_string())
}

#[template]
#[rstest(
    case::table_now(Storage::Table, Mode::Now),
    case::table_deferred(Storage::Table, Mode::Deferred),
    case::sparse_now(Storage::Sparse, Mode::Now),
    case::sparse_deferred(Storage::Sparse, Mode::Deferred),
    case::dont_fragment_now(Storage::DontFragment, Mode::Now),
    case::dont_fragment_deferred(Storage::DontFragment, Mode::Deferred)
)]
fn cases(#[case] st: Storage, #[case] mode: Mode) {}

/// The hook runs, sees `expected`, and appends to the value it got.
fn hook_case<T: Named>(st: Storage, mode: Mode, expected: &str, expected_final: &str) {
    reset();
    {
        let world = World::new();
        storage::<T>(&world, st);
        world.component::<T>().on_add(|_, v: &mut T| {
            see(v.text());
            v.text_mut().push_str("+hook");
        });

        let e = world.entity().id();
        set_with::<T>(&world, e, mode, "final");
        assert_eq!(seen(), vec![expected.to_string()]);
        assert_eq!(final_text::<T>(&world, e), expected_final);
        assert_eq!(live(), 1, "exactly one value is alive");

        // A second set replaces the value: no hook, nothing leaked.
        set_with::<T>(&world, e, mode, "second");
        assert_eq!(seen().len(), 1);
        assert_eq!(final_text::<T>(&world, e), "second");
        assert_eq!(live(), 1, "exactly one value is alive");
    }
    assert_eq!(live(), 0, "every value is dropped once");
}

fn observer_case<T: Named>(st: Storage, mode: Mode, expected: &[&str]) {
    reset();
    {
        let world = World::new();
        storage::<T>(&world, st);
        world
            .observer::<flecs::OnAdd, ()>()
            .with(T::id())
            .each_entity(|e, _| {
                e.get::<&T>(|v| see(v.text()));
            });

        let e = world.entity().id();
        set_with::<T>(&world, e, mode, "final");
        let expected: Vec<String> = expected.iter().map(ToString::to_string).collect();
        assert_eq!(seen(), expected);
        assert_eq!(final_text::<T>(&world, e), "final");
        assert_eq!(live(), 1, "exactly one value is alive");

        set_with::<T>(&world, e, mode, "second");
        assert_eq!(seen().len(), expected.len());
        assert_eq!(live(), 1, "exactly one value is alive");
    }
    assert_eq!(live(), 0, "every value is dropped once");
}

mod hook {
    use super::*;

    /// As in C++: the hook sees the default value, and `set()` then assigns the value.
    #[apply(cases)]
    fn with_default(st: Storage, mode: Mode) {
        hook_case::<WithDefault>(st, mode, "default", "final");
    }

    /// No default to construct: the hook gets the value itself, and keeps what it changed.
    #[apply(cases)]
    fn no_default(st: Storage, mode: Mode) {
        hook_case::<NoDefault>(st, mode, "final", "final+hook");
    }
}

mod observer {
    use super::*;

    /// Like the hook: the observer sees the default value, also when the set is
    /// deferred (the flush adds the component before it assigns the value).
    #[apply(cases)]
    fn with_default(st: Storage, mode: Mode) {
        observer_case::<WithDefault>(st, mode, &["default"]);
    }

    #[apply(cases)]
    fn no_default(st: Storage, mode: Mode) {
        observer_case::<NoDefault>(st, mode, &["final"]);
    }
}

/// Plain data without `Default` takes the fast table move, which constructs nothing.
#[rstest]
#[case::now(Mode::Now)]
#[case::deferred(Mode::Deferred)]
fn pod_no_default_observer(#[case] mode: Mode) {
    let world = World::new();
    let got = alloc::rc::Rc::new(Cell::new(0u32));
    let got2 = got.clone();
    world
        .observer::<flecs::OnAdd, ()>()
        .with(PodNoDefault::id())
        .each_entity(move |e, _| {
            e.get::<&PodNoDefault>(|v| got2.set(v.v));
        });

    let e = world.entity().id();
    match mode {
        Mode::Now => {
            world.entity_from_id(e).set(PodNoDefault { v: 0xC0FFEE });
        }
        Mode::Deferred => world.defer(|stage| {
            world
                .entity_from_id(e)
                .mut_current_stage(stage)
                .set(PodNoDefault { v: 0xC0FFEE });
        }),
    }
    assert_eq!(got.get(), 0xC0FFEE);
}

/// Without anyone watching the add, `set()` still constructs nothing it would
/// throw away.
#[rstest]
#[case::now(Mode::Now)]
#[case::deferred(Mode::Deferred)]
fn unobserved_set_constructs_no_default(#[case] mode: Mode) {
    reset();
    {
        let world = World::new();
        world.component::<WithDefault>();
        let e = world.entity().id();
        set_with::<WithDefault>(&world, e, mode, "final");
        assert_eq!(made(), 1, "no default value was made");
        assert_eq!(live(), 1);
        assert_eq!(final_text::<WithDefault>(&world, e), "final");
    }
    assert_eq!(live(), 0);
}
