//! The memory that the Rust game and the minds in Lua share. Each struct is declared once:
//! the macro makes the Rust type and the text of its `ffi.cdef`.

use std::ffi::c_char;

/// A type that both sides know.
pub(super) trait Shared: Copy {
    /// The declaration of a value called `name`, as C writes it.
    fn declare(name: &str) -> String;
}

macro_rules! c_type {
    ($($rust:ty => $c:literal,)*) => {$(
        impl Shared for $rust {
            fn declare(name: &str) -> String {
                format!(concat!($c, " {}"), name)
            }
        }
    )*};
}

c_type! {
    c_char => "char",
    f32 => "float",
    f64 => "double",
    i32 => "int32_t",
    bool => "bool",
}

impl<T: Shared> Shared for *const T {
    fn declare(name: &str) -> String {
        format!("const {}", T::declare(&format!("*{name}")))
    }
}

impl<T: Shared, const N: usize> Shared for [T; N] {
    fn declare(name: &str) -> String {
        T::declare(&format!("{name}[{N}]"))
    }
}

/// A struct with the same layout in Rust and in Lua.
macro_rules! shared {
    (
        $(#[$meta:meta])*
        struct $name:ident {
            $($(#[$field_meta:meta])* $field:ident: $type:ty,)*
        }
    ) => {
        $(#[$meta])*
        #[repr(C)]
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub(crate) struct $name {
            $($(#[$field_meta])* pub $field: $type,)*
        }

        impl $name {
            /// The struct for `ffi.cdef`.
            pub fn cdef() -> String {
                let fields = [$(<$type as $crate::bots::layout::Shared>::declare(
                    stringify!($field)
                )),*];
                format!(
                    "typedef struct {{\n  {};\n}} {};\n",
                    fields.join(";\n  "),
                    stringify!($name)
                )
            }

            /// Where Rust puts each field.
            #[cfg(test)]
            pub fn offsets() -> Vec<(&'static str, usize)> {
                vec![$((stringify!($field), std::mem::offset_of!($name, $field))),*]
            }
        }

        impl $crate::bots::layout::Shared for $name {
            fn declare(name: &str) -> String {
                format!(concat!(stringify!($name), " {}"), name)
            }
        }
    };
}
pub(super) use shared;

/// The functions that the minds call. Each one gets the `Context` first. The macro makes the
/// functions, the table of their addresses and its `ffi.cdef`.
macro_rules! host {
    (
        $(#[$meta:meta])*
        struct $table:ident for $context:ident;
        $(
            $(#[$fn_meta:meta])*
            fn $name:ident($cx:ident $(, $arg:ident: $type:ty)* $(,)?) $(-> $ret:ty)? $body:block
        )*
    ) => {
        $(#[$meta])*
        #[repr(C)]
        pub(super) struct $table {
            $($name: unsafe extern "C" fn(*mut $context $(, $type)*) $(-> $ret)?,)*
        }

        pub(super) static HOST: $table = $table {
            $($name,)*
        };

        impl $table {
            /// The names of the functions, in the order of the table.
            pub const NAMES: &'static [&'static str] = &[$(stringify!($name)),*];

            /// The table for `ffi.cdef`.
            pub fn cdef() -> String {
                use $crate::bots::layout::Shared;
                let functions = [$({
                    let arguments: Vec<String> =
                        vec![$(<$type as Shared>::declare(stringify!($arg))),*];
                    let mut text = concat!("(*", stringify!($name), ")(void *cx").to_string();
                    for argument in &arguments {
                        text.push_str(", ");
                        text.push_str(argument);
                    }
                    text.push(')');
                    let returns: &[fn(&str) -> String] = &[$(<$ret as Shared>::declare)?];
                    match returns.first() {
                        Some(declare) => declare(&text),
                        None => format!("void {text}"),
                    }
                }),*];
                format!(
                    "typedef struct {{\n  {};\n}} {};\n",
                    functions.join(";\n  "),
                    stringify!($table)
                )
            }
        }

        $(
            $(#[$fn_meta])*
            unsafe extern "C" fn $name(cx: *mut $context $(, $arg: $type)*) $(-> $ret)? {
                // SAFETY: the minds pass the pointer they were given. The context outlives
                // the Lua state and nothing else borrows it while a mind runs.
                unsafe { &mut *cx }.guard(|$cx| $body)
            }
        )*
    };
}
pub(super) use host;
