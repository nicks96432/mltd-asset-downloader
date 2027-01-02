//! WebAssembly component of the MLTD tools, made with [`wit_bindgen`].
//!
//! `wit/mltd.wit` has the documentation of the interfaces. Each module implements one of them.

// the code made by `wit_bindgen::generate!` and `export!` is unsafe
#![allow(unsafe_code)]

mod audio;
mod manifest;
mod text;
mod unity;

/// Code made by [`wit_bindgen`] from `wit/mltd.wit`.
#[allow(clippy::all, clippy::pedantic)]
mod bindings {
    wit_bindgen::generate!({ world: "tools", path: "wit", pub_export_macro: true });
}

struct Component;

bindings::export!(Component with_types_in bindings);
