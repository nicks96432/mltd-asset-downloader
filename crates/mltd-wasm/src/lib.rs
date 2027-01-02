//! WebAssembly component of the MLTD tools, made with [`wit_bindgen`].
//!
//! `wit/mltd.wit` has the documentation of the interfaces. Each module implements one of them.

mod audio;
mod manifest;
mod text;
mod unity;

/// Code made by [`wit_bindgen`] from `wit/mltd.wit`.
#[allow(unsafe_code, clippy::all, clippy::pedantic)]
mod bindings {
    wit_bindgen::generate!({ world: "tools", path: "wit" });

    export!(Component with_types_in self);

    use super::Component;
}

struct Component;
