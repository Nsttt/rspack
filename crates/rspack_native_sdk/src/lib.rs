//! SDK for writing Rspack native loaders and plugins (proof of concept).
//!
//! Native extensions are `cdylib`s that Rspack loads at runtime. They talk to
//! Rspack only through the C ABI in `include/rspack_native.h`, mirrored by
//! [`abi`], so they do not depend on Rspack's Rust version, its allocator, or
//! `rspack_core` internals.
//!
//! - Loaders: implement [`Loader`] and export it with [`register_loader!`].
//! - Plugins: implement [`Plugin`] and export it with [`register_plugin!`].

use std::fmt;

pub mod abi;
mod loader;
mod plugin;

pub use loader::{DependencyKind, Loader, LoaderContext};
pub use plugin::{
  Chunk, Compilation, Hook, Module, Plugin, PluginSetup, ResolveAction, ResolveContext, stage,
};

/// Error a loader or plugin fails with. Shown in the Rspack build output.
pub struct Error(String);

impl Error {
  pub fn new(message: impl Into<String>) -> Self {
    Self(message.into())
  }

  pub fn message(&self) -> &str {
    &self.0
  }
}

impl<E: std::error::Error> From<E> for Error {
  fn from(error: E) -> Self {
    Self(error.to_string())
  }
}

impl fmt::Debug for Error {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

/// # Safety
/// `value` must be null or point to `len` bytes that outlive `'a`.
unsafe fn borrowed<'a>(value: abi::RspackStr) -> Option<&'a [u8]> {
  if value.ptr.is_null() {
    return None;
  }
  Some(unsafe { std::slice::from_raw_parts(value.ptr, value.len) })
}

/// # Safety
/// See [`borrowed`].
unsafe fn borrowed_str<'a>(value: abi::RspackStr) -> Option<&'a str> {
  unsafe { borrowed(value) }.and_then(|bytes| std::str::from_utf8(bytes).ok())
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> &str {
  payload
    .downcast_ref::<&str>()
    .copied()
    .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
    .unwrap_or("unknown panic")
}

#[doc(hidden)]
pub mod __private {
  pub use crate::{loader::entry as loader, plugin::entry as plugin};
}
