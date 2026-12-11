//! Global script variables, shared between Rust and scripts.

use core::ffi::{CStr, c_char, c_void};

use flecs_ecs::core::*;
use flecs_ecs::sys;

use crate::core::c_types::{
    ECS_BOOL_T, ECS_F32_T, ECS_F64_T, ECS_I8_T, ECS_I16_T, ECS_I32_T, ECS_I64_T, ECS_STRING_T,
    ECS_U8_T, ECS_U16_T, ECS_U32_T, ECS_U64_T,
};

extern crate alloc;
use alloc::string::String;

mod private {
    use super::*;

    /// Seals [`ScriptVar`]: its values are passed to Flecs by type id, so the id must
    /// be that of a type with the same layout.
    pub trait Sealed: Sized {
        /// The Flecs type to create variables with.
        const TYPE_ID: sys::ecs_entity_t;

        /// Whether variables of the type can be converted to and from `Self`.
        fn converts(type_id: sys::ecs_entity_t) -> bool;

        /// Calls `f` with a pointer to a live value of type `TYPE_ID`.
        fn with_ptr<R>(&self, f: impl FnOnce(*mut c_void) -> R) -> R;

        /// Reads `value`, of a type for which `converts` is true.
        ///
        /// # Safety
        ///
        /// `world` must be valid and `value` must point to a live value of its type.
        unsafe fn read(world: *mut sys::ecs_world_t, value: &sys::ecs_value_t) -> Option<Self>;
    }
}
use private::Sealed;

/// A type that global script variables can be created from and read as: a primitive
/// number, `bool` or `String`. Flecs converts between numbers and `bool`.
///
/// The trait is sealed. Scripts can also declare variables of component types, with
/// `export const v: Position = {…}`; those can't be accessed with this API.
pub trait ScriptVar: Sealed {}
impl<T: Sealed> ScriptVar for T {}

const PRIMITIVES: [sys::ecs_entity_t; 11] = [
    ECS_BOOL_T, ECS_I8_T, ECS_I16_T, ECS_I32_T, ECS_I64_T, ECS_U8_T, ECS_U16_T, ECS_U32_T,
    ECS_U64_T, ECS_F32_T, ECS_F64_T,
];

macro_rules! impl_primitive {
    ($($ty:ty => $id:ident),+ $(,)?) => {$(
        impl Sealed for $ty {
            const TYPE_ID: sys::ecs_entity_t = $id;

            fn converts(type_id: sys::ecs_entity_t) -> bool {
                PRIMITIVES.contains(&type_id)
            }

            fn with_ptr<R>(&self, f: impl FnOnce(*mut c_void) -> R) -> R {
                f(core::ptr::from_ref(self).cast_mut().cast())
            }

            unsafe fn read(
                world: *mut sys::ecs_world_t,
                value: &sys::ecs_value_t,
            ) -> Option<Self> {
                let mut out = <$ty>::default();
                // SAFETY: `out` is storage for a value of type `$id`, and both types
                // are primitives, which Flecs converts.
                unsafe {
                    let mut cursor =
                        sys::ecs_meta_cursor(world, $id, (&raw mut out).cast::<c_void>());
                    (sys::ecs_meta_set_value(&mut cursor, value) == 0).then_some(out)
                }
            }
        }
    )+};
}

impl_primitive!(
    bool => ECS_BOOL_T, i8 => ECS_I8_T, i16 => ECS_I16_T, i32 => ECS_I32_T, i64 => ECS_I64_T,
    u8 => ECS_U8_T, u16 => ECS_U16_T, u32 => ECS_U32_T, u64 => ECS_U64_T,
    f32 => ECS_F32_T, f64 => ECS_F64_T,
);

impl Sealed for String {
    const TYPE_ID: sys::ecs_entity_t = ECS_STRING_T;

    fn converts(type_id: sys::ecs_entity_t) -> bool {
        type_id == ECS_STRING_T
    }

    fn with_ptr<R>(&self, f: impl FnOnce(*mut c_void) -> R) -> R {
        let string = compact_str::format_compact!("{}\0", self);
        let ptr: *const c_char = string.as_ptr().cast();
        f((&raw const ptr).cast_mut().cast())
    }

    unsafe fn read(_world: *mut sys::ecs_world_t, value: &sys::ecs_value_t) -> Option<Self> {
        // SAFETY: the caller guarantees a live Flecs string: a pointer to a
        // null-terminated string, or null.
        unsafe {
            let ptr = *value.ptr.cast::<*const c_char>();
            Some(if ptr.is_null() {
                String::new()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            })
        }
    }
}

/// The path of a new variable, in the form Flecs expects, unless it is in use.
fn new_var_path(world: &World, name: &str) -> Option<String> {
    let mut path = name.replace("::", ".");
    path.push('\0');
    // SAFETY: the world is valid and the strings are null-terminated.
    let existing = unsafe {
        let world = world.ptr_mut();
        sys::ecs_lookup_path_w_sep(
            world,
            sys::ecs_get_scope(world),
            path.as_ptr().cast(),
            c".".as_ptr(),
            core::ptr::null(),
            false,
        )
    };
    (existing == 0).then_some(path)
}

impl World {
    /// Creates a constant that scripts can use by name, like `export const` in a script.
    ///
    /// # Returns
    ///
    /// The entity of the variable, or `None` if `name` is already in use.
    ///
    /// # Example
    ///
    /// ```
    /// # use flecs_ecs::prelude::*;
    /// let world = World::new();
    /// world.script_const_var("speed", 2.5f64);
    /// assert!(world.run_code("example", "export const double_speed = $speed * 2"));
    /// assert_eq!(world.get_script_const_var::<f64>("double_speed"), Some(5.0));
    /// ```
    ///
    /// # See also
    ///
    /// * C API: `ecs_const_var_init`
    pub fn script_const_var<T: ScriptVar>(&self, name: &str, value: T) -> Option<EntityView<'_>> {
        super::assert_main_world(self, "script_const_var");
        let _script_call = super::script_call_guard();
        let path = new_var_path(self, name)?;
        let id = value.with_ptr(|value| {
            let mut desc = sys::ecs_const_var_desc_t {
                name: path.as_ptr().cast(),
                parent: 0,
                type_: T::TYPE_ID,
                value,
            };
            // SAFETY: the world is valid, `path` is null-terminated and `value` points
            // to a live value of type `T::TYPE_ID`, which Flecs copies.
            unsafe { sys::ecs_const_var_init(self.ptr_mut(), &mut desc) }
        });
        (id != 0).then(|| self.entity_from_id(id))
    }

    /// Creates a variable that scripts can use by name, like `export mut` in a script.
    /// Managed scripts that use it are reevaluated when its value changes.
    ///
    /// # Returns
    ///
    /// The entity of the variable, or `None` if `name` is already in use.
    ///
    /// # See also
    ///
    /// * [`World::set_script_mut_var`]
    /// * C API: `ecs_mut_var_init`
    pub fn script_mut_var<T: ScriptVar>(&self, name: &str, value: T) -> Option<EntityView<'_>> {
        super::assert_main_world(self, "script_mut_var");
        let _script_call = super::script_call_guard();
        let path = new_var_path(self, name)?;
        let id = value.with_ptr(|value| {
            let mut desc = sys::ecs_mut_var_desc_t {
                name: path.as_ptr().cast(),
                parent: 0,
                type_: T::TYPE_ID,
                value,
            };
            // SAFETY: see `script_const_var`.
            unsafe { sys::ecs_mut_var_init(self.ptr_mut(), &mut desc) }
        });
        (id != 0).then(|| self.entity_from_id(id))
    }

    /// Sets the value of a mutable script variable, created with
    /// [`World::script_mut_var`] or with `export mut` in a script.
    ///
    /// # Returns
    ///
    /// `false` if there is no such variable, or if `value` can't be converted to its type.
    ///
    /// # See also
    ///
    /// * C API: `ecs_mut_var_set_w_type`
    pub fn set_script_mut_var<T: ScriptVar>(&self, name: &str, value: T) -> bool {
        super::assert_main_world(self, "set_script_mut_var");
        let _script_call = super::script_call_guard();
        let Some(var) = self.try_lookup(name) else {
            return false;
        };
        // SAFETY: `var` is an alive entity of this world.
        let current = unsafe { sys::ecs_mut_var_get(self.ptr_mut(), *var.id()) };
        if current.ptr.is_null() || !T::converts(current.type_) {
            return false;
        }
        value.with_ptr(|ptr| {
            let value = sys::ecs_value_t {
                type_: T::TYPE_ID,
                ptr,
            };
            // SAFETY: the cursor points to the variable's own storage, and `value` is a
            // live value of a type that converts to its type. No user code runs before
            // `ecs_mut_var_modified`, which notifies the scripts that use the variable.
            unsafe {
                let mut cursor = sys::ecs_meta_cursor(self.ptr_mut(), current.type_, current.ptr);
                if sys::ecs_meta_set_value(&mut cursor, &value) != 0 {
                    return false;
                }
                sys::ecs_mut_var_modified(self.ptr_mut(), *var.id());
            }
            true
        })
    }

    /// Returns the value of a script constant, created with
    /// [`World::script_const_var`] or with `export const` in a script.
    ///
    /// # Returns
    ///
    /// `None` if there is no such constant, or if its type can't be converted to `T`.
    ///
    /// # See also
    ///
    /// * C API: `ecs_const_var_get`
    pub fn get_script_const_var<T: ScriptVar>(&self, name: &str) -> Option<T> {
        let var = self.try_lookup(name)?;
        // SAFETY: `var` is an alive entity of this world, and the value is read before
        // anything can modify it.
        unsafe {
            let value = sys::ecs_const_var_get(self.ptr_mut(), *var.id());
            self.read_script_var(&value)
        }
    }

    /// Returns the value of a mutable script variable.
    ///
    /// # Returns
    ///
    /// `None` if there is no such variable, or if its type can't be converted to `T`.
    ///
    /// # See also
    ///
    /// * C API: `ecs_mut_var_get`
    pub fn get_script_mut_var<T: ScriptVar>(&self, name: &str) -> Option<T> {
        let var = self.try_lookup(name)?;
        // SAFETY: see `get_script_const_var`.
        unsafe {
            let value = sys::ecs_mut_var_get(self.ptr_mut(), *var.id());
            self.read_script_var(&value)
        }
    }

    /// # Safety
    ///
    /// `value` must be empty or point to a live value of its type.
    unsafe fn read_script_var<T: ScriptVar>(&self, value: &sys::ecs_value_t) -> Option<T> {
        if value.ptr.is_null() || !T::converts(value.type_) {
            return None;
        }
        // SAFETY: `ecs_get_world` returns the valid world of `self`, which may be a
        // stage; the rest is guaranteed by the caller.
        unsafe {
            let world = sys::ecs_get_world(self.ptr_mut().cast()).cast_mut();
            T::read(world, value)
        }
    }
}
