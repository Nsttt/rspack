//! Native loaders.
//!
//! ```ignore
//! use rspack_native_sdk::{Error, Loader, LoaderContext, register_loader};
//!
//! struct Upper;
//!
//! impl Loader for Upper {
//!   fn new(_options: &[u8]) -> Result<Self, Error> {
//!     Ok(Upper)
//!   }
//!
//!   fn run(&self, ctx: &mut LoaderContext<'_>) -> Result<(), Error> {
//!     let upper = ctx.content_str()?.to_uppercase();
//!     ctx.set_content(upper);
//!     Ok(())
//!   }
//! }
//!
//! register_loader!(Upper);
//! ```

use std::marker::PhantomData;

use crate::{Error, abi, borrowed, borrowed_str};

/// What a dependency added with [`LoaderContext::add_dependency`] tracks.
#[derive(Clone, Copy, Debug)]
pub enum DependencyKind {
  File,
  Context,
  Missing,
  Build,
}

/// The module being transformed. Borrowed from Rspack for one call.
pub struct LoaderContext<'a> {
  api: &'static abi::RspackLoaderApi,
  call: abi::RspackLoaderCall,
  _call: PhantomData<&'a mut ()>,
}

impl<'a> LoaderContext<'a> {
  /// Raw module content.
  pub fn content(&self) -> &'a [u8] {
    // SAFETY: Rspack keeps the bytes alive until the call returns.
    unsafe { borrowed((self.api.get_content)(self.call)) }.unwrap_or_default()
  }

  /// Module content as UTF-8.
  pub fn content_str(&self) -> Result<&'a str, Error> {
    Ok(std::str::from_utf8(self.content())?)
  }

  /// Source map JSON produced by the previous loader, if any.
  pub fn source_map(&self) -> Option<&'a str> {
    // SAFETY: see `content`.
    unsafe { borrowed_str((self.api.get_source_map)(self.call)) }
  }

  pub fn resource(&self) -> &'a str {
    // SAFETY: see `content`.
    unsafe { borrowed_str((self.api.get_resource)(self.call)) }.unwrap_or_default()
  }

  pub fn resource_path(&self) -> Option<&'a str> {
    // SAFETY: see `content`.
    unsafe { borrowed_str((self.api.get_resource_path)(self.call)) }
  }

  pub fn resource_query(&self) -> Option<&'a str> {
    // SAFETY: see `content`.
    unsafe { borrowed_str((self.api.get_resource_query)(self.call)) }
  }

  /// Replace the module content. Without a source map, Rspack treats the
  /// new content as the original source.
  pub fn set_content(&mut self, content: impl AsRef<[u8]>) {
    let content = content.as_ref();
    // SAFETY: Rspack copies the bytes before returning.
    unsafe {
      (self.api.set_content)(
        self.call,
        content.as_ptr(),
        content.len(),
        std::ptr::null(),
        0,
      )
    }
  }

  /// Replace the module content together with its source map JSON.
  pub fn set_content_with_map(&mut self, content: impl AsRef<[u8]>, source_map: &str) {
    let content = content.as_ref();
    // SAFETY: Rspack copies both buffers before returning.
    unsafe {
      (self.api.set_content)(
        self.call,
        content.as_ptr(),
        content.len(),
        source_map.as_ptr(),
        source_map.len(),
      )
    }
  }

  pub fn add_dependency(&mut self, kind: DependencyKind, path: &str) {
    let kind = match kind {
      DependencyKind::File => abi::DEPENDENCY_FILE,
      DependencyKind::Context => abi::DEPENDENCY_CONTEXT,
      DependencyKind::Missing => abi::DEPENDENCY_MISSING,
      DependencyKind::Build => abi::DEPENDENCY_BUILD,
    };
    // SAFETY: Rspack copies the path before returning.
    unsafe { (self.api.add_dependency)(self.call, kind, path.as_ptr(), path.len()) }
  }

  pub fn emit_warning(&mut self, message: &str) {
    // SAFETY: Rspack copies the message before returning.
    unsafe {
      (self.api.emit_diagnostic)(
        self.call,
        abi::SEVERITY_WARNING,
        message.as_ptr(),
        message.len(),
      )
    }
  }
}

/// A native loader. One instance is created per distinct `options` value and
/// shared across threads.
pub trait Loader: Sized + Send + Sync + 'static {
  /// `options` is the rule's `options` as UTF-8 JSON, or empty.
  fn new(options: &[u8]) -> Result<Self, Error>;

  fn run(&self, ctx: &mut LoaderContext<'_>) -> Result<(), Error>;
}

pub mod entry {
  use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
  };

  use super::*;
  use crate::panic_message;

  struct State<T> {
    api: &'static abi::RspackLoaderApi,
    loader: T,
  }

  fn report(api: &abi::RspackLoaderApi, call: abi::RspackLoaderCall, message: &str) -> i32 {
    // SAFETY: Rspack copies the message before returning.
    unsafe { (api.set_error)(call, message.as_ptr(), message.len()) };
    abi::LOADER_ERROR
  }

  /// # Safety
  /// Only called as `rspack_native_loader_init`, with the arguments Rspack passed.
  pub unsafe fn init<T: Loader>(
    api: *const abi::RspackLoaderApi,
    call: abi::RspackLoaderCall,
    options: *const u8,
    options_len: usize,
    out_state: *mut *mut c_void,
  ) -> i32 {
    // SAFETY: Rspack passes a table that lives for the whole process.
    let Some(api) = (unsafe { api.as_ref() }) else {
      return abi::LOADER_ERROR;
    };
    if api.abi_version != abi::ABI_VERSION {
      return report(
        api,
        call,
        &format!(
          "native loader was built for ABI v{}, Rspack provides v{}",
          abi::ABI_VERSION,
          api.abi_version
        ),
      );
    }
    let options = if options.is_null() {
      &[][..]
    } else {
      // SAFETY: Rspack keeps the options alive for this call.
      unsafe { std::slice::from_raw_parts(options, options_len) }
    };
    match catch_unwind(AssertUnwindSafe(|| T::new(options))) {
      Ok(Ok(loader)) => {
        let state = Box::new(State { api, loader });
        // SAFETY: Rspack passes a valid out-pointer.
        unsafe { *out_state = Box::into_raw(state).cast() };
        abi::LOADER_OK
      }
      Ok(Err(error)) => report(api, call, error.message()),
      Err(payload) => report(
        api,
        call,
        &format!(
          "native loader panicked in init: {}",
          panic_message(&*payload)
        ),
      ),
    }
  }

  /// # Safety
  /// Only called as `rspack_native_loader_run`, with a state `init` returned.
  pub unsafe fn run<T: Loader>(state: *mut c_void, call: abi::RspackLoaderCall) -> i32 {
    // SAFETY: `state` was created by `init::<T>` and is only freed by `deinit`.
    let state = unsafe { &*state.cast::<State<T>>() };
    let mut ctx = LoaderContext {
      api: state.api,
      call,
      _call: PhantomData,
    };
    match catch_unwind(AssertUnwindSafe(|| state.loader.run(&mut ctx))) {
      Ok(Ok(())) => abi::LOADER_OK,
      Ok(Err(error)) => report(state.api, call, error.message()),
      Err(payload) => report(
        state.api,
        call,
        &format!("native loader panicked: {}", panic_message(&*payload)),
      ),
    }
  }

  /// # Safety
  /// Only called as `rspack_native_loader_deinit`, once per state.
  pub unsafe fn deinit<T: Loader>(state: *mut c_void) {
    if !state.is_null() {
      // SAFETY: `state` came from `Box::into_raw` in `init::<T>`.
      drop(unsafe { Box::from_raw(state.cast::<State<T>>()) });
    }
  }
}

/// Exports the C entry points for a [`Loader`] implementation.
#[macro_export]
macro_rules! register_loader {
  ($ty:ty) => {
    #[unsafe(no_mangle)]
    pub extern "C" fn rspack_native_loader_abi_version() -> u32 {
      $crate::abi::ABI_VERSION
    }

    /// # Safety
    /// Called by Rspack only.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rspack_native_loader_init(
      api: *const $crate::abi::RspackLoaderApi,
      call: $crate::abi::RspackLoaderCall,
      options: *const u8,
      options_len: usize,
      out_state: *mut *mut ::std::ffi::c_void,
    ) -> i32 {
      unsafe { $crate::__private::loader::init::<$ty>(api, call, options, options_len, out_state) }
    }

    /// # Safety
    /// Called by Rspack only.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rspack_native_loader_run(
      state: *mut ::std::ffi::c_void,
      call: $crate::abi::RspackLoaderCall,
    ) -> i32 {
      unsafe { $crate::__private::loader::run::<$ty>(state, call) }
    }

    /// # Safety
    /// Called by Rspack only.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rspack_native_loader_deinit(state: *mut ::std::ffi::c_void) {
      unsafe { $crate::__private::loader::deinit::<$ty>(state) }
    }
  };
}
