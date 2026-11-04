//! Native plugins.
//!
//! ```ignore
//! use rspack_native_sdk::{Compilation, Error, Hook, Plugin, PluginSetup, register_plugin, stage};
//!
//! struct Banner;
//!
//! impl Plugin for Banner {
//!   fn new(_options: &[u8], setup: &mut PluginSetup<'_>) -> Result<Self, Error> {
//!     setup.tap(Hook::ProcessAssets);
//!     setup.set_process_assets_stage(stage::ADDITIONS);
//!     Ok(Banner)
//!   }
//!
//!   fn process_assets(&self, compilation: &mut Compilation<'_>) -> Result<(), Error> {
//!     for name in compilation.assets() {
//!       if let Some(code) = compilation.asset_source_str(name) {
//!         compilation.update_asset(name, format!("/* hi */\n{code}"), None);
//!       }
//!     }
//!     Ok(())
//!   }
//! }
//!
//! register_plugin!(Banner);
//! ```

use std::marker::PhantomData;

use crate::{Error, abi, borrowed, borrowed_str};

/// `processAssets` stages, as in webpack.
pub mod stage {
  pub const ADDITIONAL: i32 = -2000;
  pub const PRE_PROCESS: i32 = -1000;
  pub const DERIVED: i32 = -200;
  pub const ADDITIONS: i32 = -100;
  pub const OPTIMIZE: i32 = 100;
  pub const OPTIMIZE_COUNT: i32 = 200;
  pub const OPTIMIZE_COMPATIBILITY: i32 = 300;
  pub const OPTIMIZE_SIZE: i32 = 400;
  pub const DEV_TOOLING: i32 = 500;
  pub const OPTIMIZE_INLINE: i32 = 700;
  pub const SUMMARIZE: i32 = 1000;
  pub const OPTIMIZE_HASH: i32 = 2500;
  pub const OPTIMIZE_TRANSFER: i32 = 3000;
  pub const ANALYSE: i32 = 4000;
  pub const REPORT: i32 = 5000;
}

/// Hooks a plugin can tap from [`Plugin::new`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hook {
  /// [`Plugin::before_resolve`], for every dependency. Runs on many threads.
  BeforeResolve,
  /// [`Plugin::build_start`], when a compilation starts.
  BuildStart,
  /// [`Plugin::process_assets`], at the stage from
  /// [`PluginSetup::set_process_assets_stage`].
  ProcessAssets,
  /// [`Plugin::done`], when a compilation finished, with or without errors.
  Done,
}

/// What Rspack does with a dependency after [`Plugin::before_resolve`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolveAction {
  Continue,
  /// Drop the dependency, like webpack's `IgnorePlugin`.
  Ignore,
}

macro_rules! api_handle {
  ($name:ident) => {
    pub struct $name<'a> {
      api: &'static abi::RspackPluginApi,
      call: abi::RspackPluginCall,
      _call: PhantomData<&'a mut ()>,
    }

    impl $name<'_> {
      fn emit(&self, severity: u32, message: &str) {
        // SAFETY: Rspack copies the message before returning.
        unsafe { (self.api.emit_diagnostic)(self.call, severity, message.as_ptr(), message.len()) }
      }

      pub fn emit_warning(&mut self, message: &str) {
        self.emit(abi::SEVERITY_WARNING, message);
      }

      pub fn emit_error(&mut self, message: &str) {
        self.emit(abi::SEVERITY_ERROR, message);
      }
    }
  };
}

api_handle!(PluginSetup);
api_handle!(ResolveContext);
api_handle!(Compilation);

impl PluginSetup<'_> {
  pub fn tap(&mut self, hook: Hook) {
    let hook = match hook {
      Hook::BeforeResolve => abi::HOOK_BEFORE_RESOLVE,
      Hook::BuildStart => abi::HOOK_BUILD_START,
      Hook::ProcessAssets => abi::HOOK_PROCESS_ASSETS,
      Hook::Done => abi::HOOK_DONE,
    };
    // SAFETY: valid during init.
    unsafe { (self.api.tap)(self.call, hook) }
  }

  pub fn set_process_assets_stage(&mut self, stage: i32) {
    // SAFETY: valid during init.
    unsafe { (self.api.set_process_assets_stage)(self.call, stage) }
  }
}

impl<'a> ResolveContext<'a> {
  /// The request as written, e.g. `./foo` or `custom:greeting`.
  pub fn request(&self) -> &'a str {
    // SAFETY: Rspack keeps the value alive until the call returns.
    unsafe { borrowed_str((self.api.resolve_get_request)(self.call)) }.unwrap_or_default()
  }

  /// Directory the request is resolved from.
  pub fn context(&self) -> &'a str {
    // SAFETY: see `request`.
    unsafe { borrowed_str((self.api.resolve_get_context)(self.call)) }.unwrap_or_default()
  }

  /// Resource of the module containing the request.
  pub fn issuer(&self) -> Option<&'a str> {
    // SAFETY: see `request`.
    unsafe { borrowed_str((self.api.resolve_get_issuer)(self.call)) }
  }

  /// e.g. `esm import`, `cjs require`, `dynamic import`.
  pub fn dependency_type(&self) -> &'a str {
    // SAFETY: see `request`.
    unsafe { borrowed_str((self.api.resolve_get_dependency_type)(self.call)) }.unwrap_or_default()
  }

  /// Replace the request before Rspack resolves it.
  pub fn set_request(&mut self, request: &str) {
    // SAFETY: Rspack copies the request before returning.
    unsafe { (self.api.resolve_set_request)(self.call, request.as_ptr(), request.len()) }
  }
}

fn index(value: isize) -> Option<usize> {
  usize::try_from(value).ok()
}

impl<'a> Compilation<'a> {
  fn s(&self, value: abi::RspackStr) -> Option<&'a str> {
    // SAFETY: Rspack keeps every value it returns alive until the call returns.
    unsafe { borrowed_str(value) }
  }

  /// Asset names, sorted.
  pub fn assets(&self) -> Vec<&'a str> {
    // SAFETY: valid during a compilation hook.
    let count = unsafe { (self.api.asset_count)(self.call) };
    (0..count)
      .filter_map(|i| self.s(unsafe { (self.api.asset_name)(self.call, i) }))
      .collect()
  }

  pub fn asset_source(&self, name: &str) -> Option<&'a [u8]> {
    // SAFETY: Rspack keeps the bytes alive until the call returns.
    unsafe {
      borrowed((self.api.asset_source)(
        self.call,
        name.as_ptr(),
        name.len(),
      ))
    }
  }

  pub fn asset_source_str(&self, name: &str) -> Option<&'a str> {
    self
      .asset_source(name)
      .and_then(|bytes| std::str::from_utf8(bytes).ok())
  }

  /// Source map JSON of an asset, if it has one.
  pub fn asset_source_map(&self, name: &str) -> Option<&'a str> {
    // SAFETY: see `asset_source`.
    self.s(unsafe { (self.api.asset_source_map)(self.call, name.as_ptr(), name.len()) })
  }

  /// Replace an asset's content (process_assets only). Returns false if the
  /// asset does not exist or the hook cannot change assets.
  pub fn update_asset(
    &mut self,
    name: &str,
    content: impl AsRef<[u8]>,
    source_map: Option<&str>,
  ) -> bool {
    let content = content.as_ref();
    let (map, map_len) = source_map.map_or((std::ptr::null(), 0), |m| (m.as_ptr(), m.len()));
    // SAFETY: Rspack copies every buffer before returning.
    unsafe {
      (self.api.asset_update)(
        self.call,
        name.as_ptr(),
        name.len(),
        content.as_ptr(),
        content.len(),
        map,
        map_len,
      )
    }
  }

  pub fn emit_asset(&mut self, name: &str, content: impl AsRef<[u8]>) -> bool {
    let content = content.as_ref();
    // SAFETY: Rspack copies every buffer before returning.
    unsafe {
      (self.api.asset_emit)(
        self.call,
        name.as_ptr(),
        name.len(),
        content.as_ptr(),
        content.len(),
      )
    }
  }

  pub fn rename_asset(&mut self, name: &str, new_name: &str) -> bool {
    // SAFETY: Rspack copies every buffer before returning.
    unsafe {
      (self.api.asset_rename)(
        self.call,
        name.as_ptr(),
        name.len(),
        new_name.as_ptr(),
        new_name.len(),
      )
    }
  }

  pub fn delete_asset(&mut self, name: &str) -> bool {
    // SAFETY: Rspack copies the name before returning.
    unsafe { (self.api.asset_delete)(self.call, name.as_ptr(), name.len()) }
  }

  pub fn module_count(&self) -> usize {
    // SAFETY: valid during a compilation hook.
    unsafe { (self.api.module_count)(self.call) }
  }

  pub fn module(&self, index: usize) -> Module<'a> {
    Module {
      api: self.api,
      call: self.call,
      index,
      _call: PhantomData,
    }
  }

  pub fn modules(&self) -> impl Iterator<Item = Module<'a>> + '_ {
    (0..self.module_count()).map(|i| self.module(i))
  }

  pub fn chunk_count(&self) -> usize {
    // SAFETY: valid during a compilation hook.
    unsafe { (self.api.chunk_count)(self.call) }
  }

  pub fn chunk(&self, index: usize) -> Chunk<'a> {
    Chunk {
      api: self.api,
      call: self.call,
      index,
      _call: PhantomData,
    }
  }

  pub fn chunks(&self) -> impl Iterator<Item = Chunk<'a>> + '_ {
    (0..self.chunk_count()).map(|i| self.chunk(i))
  }

  /// Messages of the errors collected so far.
  pub fn errors(&self) -> Vec<&'a str> {
    // SAFETY: valid during a compilation hook.
    let count = unsafe { (self.api.error_count)(self.call) };
    (0..count)
      .filter_map(|i| self.s(unsafe { (self.api.error_message)(self.call, i) }))
      .collect()
  }

  pub fn warning_count(&self) -> usize {
    // SAFETY: valid during a compilation hook.
    unsafe { (self.api.warning_count)(self.call) }
  }
}

/// A module of the module graph. Read only.
#[derive(Clone, Copy)]
pub struct Module<'a> {
  api: &'static abi::RspackPluginApi,
  call: abi::RspackPluginCall,
  index: usize,
  _call: PhantomData<&'a ()>,
}

impl<'a> Module<'a> {
  fn with(&self, index: usize) -> Module<'a> {
    Module { index, ..*self }
  }

  pub fn index(&self) -> usize {
    self.index
  }

  pub fn identifier(&self) -> &'a str {
    // SAFETY: Rspack keeps the value alive until the call returns.
    unsafe { borrowed_str((self.api.module_identifier)(self.call, self.index)) }.unwrap_or_default()
  }

  /// Resource path of a normal module.
  pub fn resource(&self) -> Option<&'a str> {
    // SAFETY: see `identifier`.
    unsafe { borrowed_str((self.api.module_resource)(self.call, self.index)) }
  }

  pub fn size(&self) -> f64 {
    // SAFETY: valid during a compilation hook.
    unsafe { (self.api.module_size)(self.call, self.index) }
  }

  /// Modules this module depends on.
  pub fn dependencies(&self) -> Vec<Module<'a>> {
    // SAFETY: valid during a compilation hook.
    let count = unsafe { (self.api.module_dependency_count)(self.call, self.index) };
    (0..count)
      .filter_map(|i| index(unsafe { (self.api.module_dependency)(self.call, self.index, i) }))
      .map(|i| self.with(i))
      .collect()
  }
}

/// A chunk of the chunk graph. Read only.
#[derive(Clone, Copy)]
pub struct Chunk<'a> {
  api: &'static abi::RspackPluginApi,
  call: abi::RspackPluginCall,
  index: usize,
  _call: PhantomData<&'a ()>,
}

impl<'a> Chunk<'a> {
  fn module(&self, index: usize) -> Module<'a> {
    Module {
      api: self.api,
      call: self.call,
      index,
      _call: PhantomData,
    }
  }

  pub fn index(&self) -> usize {
    self.index
  }

  pub fn name(&self) -> Option<&'a str> {
    // SAFETY: Rspack keeps the value alive until the call returns.
    unsafe { borrowed_str((self.api.chunk_name)(self.call, self.index)) }
  }

  pub fn id(&self) -> Option<&'a str> {
    // SAFETY: see `name`.
    unsafe { borrowed_str((self.api.chunk_id)(self.call, self.index)) }
  }

  /// Whether the chunk is loaded with the page (an entry chunk) rather than on demand.
  pub fn is_initial(&self) -> bool {
    // SAFETY: valid during a compilation hook.
    unsafe { (self.api.chunk_is_initial)(self.call, self.index) }
  }

  pub fn files(&self) -> Vec<&'a str> {
    // SAFETY: valid during a compilation hook.
    let count = unsafe { (self.api.chunk_file_count)(self.call, self.index) };
    (0..count)
      .filter_map(|i| unsafe { borrowed_str((self.api.chunk_file)(self.call, self.index, i)) })
      .collect()
  }

  pub fn modules(&self) -> Vec<Module<'a>> {
    // SAFETY: valid during a compilation hook.
    let count = unsafe { (self.api.chunk_module_count)(self.call, self.index) };
    (0..count)
      .filter_map(|i| index(unsafe { (self.api.chunk_module)(self.call, self.index, i) }))
      .map(|i| self.module(i))
      .collect()
  }

  pub fn entry_modules(&self) -> Vec<Module<'a>> {
    // SAFETY: valid during a compilation hook.
    let count = unsafe { (self.api.chunk_entry_module_count)(self.call, self.index) };
    (0..count)
      .filter_map(|i| index(unsafe { (self.api.chunk_entry_module)(self.call, self.index, i) }))
      .map(|i| self.module(i))
      .collect()
  }
}

/// A native plugin. One instance is created per `NativePlugin` in the config.
pub trait Plugin: Sized + Send + Sync + 'static {
  /// `options` is the plugin's `options` as UTF-8 JSON, or empty. Tap the
  /// hooks the plugin implements with `setup`.
  fn new(options: &[u8], setup: &mut PluginSetup<'_>) -> Result<Self, Error>;

  fn before_resolve(&self, _ctx: &mut ResolveContext<'_>) -> Result<ResolveAction, Error> {
    Ok(ResolveAction::Continue)
  }

  fn build_start(&self, _compilation: &mut Compilation<'_>) -> Result<(), Error> {
    Ok(())
  }

  fn process_assets(&self, _compilation: &mut Compilation<'_>) -> Result<(), Error> {
    Ok(())
  }

  fn done(&self, _compilation: &mut Compilation<'_>) -> Result<(), Error> {
    Ok(())
  }
}

pub mod entry {
  use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
  };

  use super::*;
  use crate::panic_message;

  struct State<T> {
    api: &'static abi::RspackPluginApi,
    plugin: T,
  }

  fn report(api: &abi::RspackPluginApi, call: abi::RspackPluginCall, message: &str) -> i32 {
    // SAFETY: Rspack copies the message before returning.
    unsafe { (api.set_error)(call, message.as_ptr(), message.len()) };
    abi::PLUGIN_ERROR
  }

  fn guard(
    api: &'static abi::RspackPluginApi,
    call: abi::RspackPluginCall,
    hook: &str,
    f: impl FnOnce() -> Result<i32, Error>,
  ) -> i32 {
    match catch_unwind(AssertUnwindSafe(f)) {
      Ok(Ok(code)) => code,
      Ok(Err(error)) => report(api, call, error.message()),
      Err(payload) => report(
        api,
        call,
        &format!(
          "native plugin panicked in {hook}: {}",
          panic_message(&*payload)
        ),
      ),
    }
  }

  /// # Safety
  /// Only called as `rspack_native_plugin_init`, with the arguments Rspack passed.
  pub unsafe fn init<T: Plugin>(
    api: *const abi::RspackPluginApi,
    call: abi::RspackPluginCall,
    options: *const u8,
    options_len: usize,
    out_state: *mut *mut c_void,
  ) -> i32 {
    // SAFETY: Rspack passes a table that lives for the whole process.
    let Some(api) = (unsafe { api.as_ref() }) else {
      return abi::PLUGIN_ERROR;
    };
    if api.abi_version != abi::PLUGIN_ABI_VERSION {
      return report(
        api,
        call,
        &format!(
          "native plugin was built for ABI v{}, Rspack provides v{}",
          abi::PLUGIN_ABI_VERSION,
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
    guard(api, call, "init", || {
      let mut setup = PluginSetup {
        api,
        call,
        _call: PhantomData,
      };
      let plugin = T::new(options, &mut setup)?;
      let state = Box::new(State { api, plugin });
      // SAFETY: Rspack passes a valid out-pointer.
      unsafe { *out_state = Box::into_raw(state).cast() };
      Ok(abi::PLUGIN_OK)
    })
  }

  /// # Safety
  /// `state` must come from `init::<T>`.
  unsafe fn state<'a, T: Plugin>(state: *mut c_void) -> &'a State<T> {
    unsafe { &*state.cast::<State<T>>() }
  }

  /// # Safety
  /// Only called by Rspack, with a state `init` returned.
  pub unsafe fn before_resolve<T: Plugin>(state: *mut c_void, call: abi::RspackPluginCall) -> i32 {
    let state = unsafe { self::state::<T>(state) };
    guard(state.api, call, "before_resolve", || {
      let mut ctx = ResolveContext {
        api: state.api,
        call,
        _call: PhantomData,
      };
      Ok(match state.plugin.before_resolve(&mut ctx)? {
        ResolveAction::Continue => abi::PLUGIN_OK,
        ResolveAction::Ignore => abi::PLUGIN_IGNORE,
      })
    })
  }

  /// # Safety
  /// Only called by Rspack, with a state `init` returned.
  pub unsafe fn compilation_hook<T: Plugin>(
    state: *mut c_void,
    call: abi::RspackPluginCall,
    hook: &str,
    f: fn(&T, &mut Compilation<'_>) -> Result<(), Error>,
  ) -> i32 {
    let state = unsafe { self::state::<T>(state) };
    guard(state.api, call, hook, || {
      let mut compilation = Compilation {
        api: state.api,
        call,
        _call: PhantomData,
      };
      f(&state.plugin, &mut compilation)?;
      Ok(abi::PLUGIN_OK)
    })
  }

  /// # Safety
  /// Only called as `rspack_native_plugin_deinit`, once per state.
  pub unsafe fn deinit<T: Plugin>(state: *mut c_void) {
    if !state.is_null() {
      // SAFETY: `state` came from `Box::into_raw` in `init::<T>`.
      drop(unsafe { Box::from_raw(state.cast::<State<T>>()) });
    }
  }
}

/// Exports the C entry points for a [`Plugin`] implementation.
#[macro_export]
macro_rules! register_plugin {
  ($ty:ty) => {
    #[unsafe(no_mangle)]
    pub extern "C" fn rspack_native_plugin_abi_version() -> u32 {
      $crate::abi::PLUGIN_ABI_VERSION
    }

    /// # Safety
    /// Called by Rspack only.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rspack_native_plugin_init(
      api: *const $crate::abi::RspackPluginApi,
      call: $crate::abi::RspackPluginCall,
      options: *const u8,
      options_len: usize,
      out_state: *mut *mut ::std::ffi::c_void,
    ) -> i32 {
      unsafe { $crate::__private::plugin::init::<$ty>(api, call, options, options_len, out_state) }
    }

    /// # Safety
    /// Called by Rspack only.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rspack_native_plugin_before_resolve(
      state: *mut ::std::ffi::c_void,
      call: $crate::abi::RspackPluginCall,
    ) -> i32 {
      unsafe { $crate::__private::plugin::before_resolve::<$ty>(state, call) }
    }

    /// # Safety
    /// Called by Rspack only.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rspack_native_plugin_build_start(
      state: *mut ::std::ffi::c_void,
      call: $crate::abi::RspackPluginCall,
    ) -> i32 {
      unsafe {
        $crate::__private::plugin::compilation_hook::<$ty>(state, call, "build_start", |p, c| {
          <$ty as $crate::Plugin>::build_start(p, c)
        })
      }
    }

    /// # Safety
    /// Called by Rspack only.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rspack_native_plugin_process_assets(
      state: *mut ::std::ffi::c_void,
      call: $crate::abi::RspackPluginCall,
    ) -> i32 {
      unsafe {
        $crate::__private::plugin::compilation_hook::<$ty>(state, call, "process_assets", |p, c| {
          <$ty as $crate::Plugin>::process_assets(p, c)
        })
      }
    }

    /// # Safety
    /// Called by Rspack only.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rspack_native_plugin_done(
      state: *mut ::std::ffi::c_void,
      call: $crate::abi::RspackPluginCall,
    ) -> i32 {
      unsafe {
        $crate::__private::plugin::compilation_hook::<$ty>(state, call, "done", |p, c| {
          <$ty as $crate::Plugin>::done(p, c)
        })
      }
    }

    /// # Safety
    /// Called by Rspack only.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rspack_native_plugin_deinit(state: *mut ::std::ffi::c_void) {
      unsafe { $crate::__private::plugin::deinit::<$ty>(state) }
    }
  };
}
