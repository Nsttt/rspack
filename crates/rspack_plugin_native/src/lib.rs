//! Native loaders and plugins over a C ABI (proof of concept).
//!
//! The ABI is defined in `rspack_native_sdk/include/rspack_native.h`.

#![allow(unsafe_code)]

mod library;
mod loader;
mod plugin;

pub use loader::{NATIVE_LOADER_PREFIX, NativeLoader, NativeLoaderPlugin};
pub use plugin::NativePlugin;
