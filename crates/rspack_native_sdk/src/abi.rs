//! `#[repr(C)]` mirror of `include/rspack_native.h`. Shared by the SDK and the
//! host so both sides agree on the layout.

use std::ffi::c_void;

// ---------------------------------------------------------------------------
// Shared
// ---------------------------------------------------------------------------

/// Borrowed bytes; `ptr` is null when the value is absent.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RspackStr {
  pub ptr: *const u8,
  pub len: usize,
}

impl RspackStr {
  pub const NONE: Self = Self {
    ptr: std::ptr::null(),
    len: 0,
  };

  pub fn from_bytes(bytes: &[u8]) -> Self {
    Self {
      ptr: bytes.as_ptr(),
      len: bytes.len(),
    }
  }

  pub fn from_opt(bytes: Option<&[u8]>) -> Self {
    bytes.map_or(Self::NONE, Self::from_bytes)
  }
}

pub const DEPENDENCY_FILE: u32 = 0;
pub const DEPENDENCY_CONTEXT: u32 = 1;
pub const DEPENDENCY_MISSING: u32 = 2;
pub const DEPENDENCY_BUILD: u32 = 3;

pub const SEVERITY_ERROR: u32 = 0;
pub const SEVERITY_WARNING: u32 = 1;

// ---------------------------------------------------------------------------
// Loaders
// ---------------------------------------------------------------------------

pub const ABI_VERSION: u32 = 1;

pub const LOADER_OK: i32 = 0;
pub const LOADER_ERROR: i32 = 1;

pub const SYMBOL_ABI_VERSION: &[u8] = b"rspack_native_loader_abi_version\0";
pub const SYMBOL_INIT: &[u8] = b"rspack_native_loader_init\0";
pub const SYMBOL_RUN: &[u8] = b"rspack_native_loader_run\0";
pub const SYMBOL_DEINIT: &[u8] = b"rspack_native_loader_deinit\0";

/// Opaque handle to the current call, valid until the entry point returns.
pub type RspackLoaderCall = u64;

#[repr(C)]
pub struct RspackLoaderApi {
  pub size: usize,
  pub abi_version: u32,
  pub reserved: u32,
  pub get_content: unsafe extern "C" fn(RspackLoaderCall) -> RspackStr,
  pub get_source_map: unsafe extern "C" fn(RspackLoaderCall) -> RspackStr,
  pub get_resource: unsafe extern "C" fn(RspackLoaderCall) -> RspackStr,
  pub get_resource_path: unsafe extern "C" fn(RspackLoaderCall) -> RspackStr,
  pub get_resource_query: unsafe extern "C" fn(RspackLoaderCall) -> RspackStr,
  pub set_content: unsafe extern "C" fn(RspackLoaderCall, *const u8, usize, *const u8, usize),
  pub add_dependency: unsafe extern "C" fn(RspackLoaderCall, u32, *const u8, usize),
  pub emit_diagnostic: unsafe extern "C" fn(RspackLoaderCall, u32, *const u8, usize),
  pub set_error: unsafe extern "C" fn(RspackLoaderCall, *const u8, usize),
}

pub type AbiVersionFn = unsafe extern "C" fn() -> u32;
pub type InitFn = unsafe extern "C" fn(
  *const RspackLoaderApi,
  RspackLoaderCall,
  *const u8,
  usize,
  *mut *mut c_void,
) -> i32;
pub type RunFn = unsafe extern "C" fn(*mut c_void, RspackLoaderCall) -> i32;
pub type DeinitFn = unsafe extern "C" fn(*mut c_void);

// ---------------------------------------------------------------------------
// Plugins
// ---------------------------------------------------------------------------

pub const PLUGIN_ABI_VERSION: u32 = 1;

pub const PLUGIN_OK: i32 = 0;
pub const PLUGIN_ERROR: i32 = 1;
pub const PLUGIN_IGNORE: i32 = 2;

pub const HOOK_BEFORE_RESOLVE: u32 = 0;
pub const HOOK_BUILD_START: u32 = 1;
pub const HOOK_PROCESS_ASSETS: u32 = 2;
pub const HOOK_DONE: u32 = 3;

pub const NO_INDEX: isize = -1;

pub const SYMBOL_PLUGIN_ABI_VERSION: &[u8] = b"rspack_native_plugin_abi_version\0";
pub const SYMBOL_PLUGIN_INIT: &[u8] = b"rspack_native_plugin_init\0";
pub const SYMBOL_PLUGIN_BEFORE_RESOLVE: &[u8] = b"rspack_native_plugin_before_resolve\0";
pub const SYMBOL_PLUGIN_BUILD_START: &[u8] = b"rspack_native_plugin_build_start\0";
pub const SYMBOL_PLUGIN_PROCESS_ASSETS: &[u8] = b"rspack_native_plugin_process_assets\0";
pub const SYMBOL_PLUGIN_DONE: &[u8] = b"rspack_native_plugin_done\0";
pub const SYMBOL_PLUGIN_DEINIT: &[u8] = b"rspack_native_plugin_deinit\0";

pub type RspackPluginCall = u64;

type Call = RspackPluginCall;

#[repr(C)]
pub struct RspackPluginApi {
  pub size: usize,
  pub abi_version: u32,
  pub reserved: u32,

  pub tap: unsafe extern "C" fn(Call, u32),
  pub set_process_assets_stage: unsafe extern "C" fn(Call, i32),

  pub set_error: unsafe extern "C" fn(Call, *const u8, usize),
  pub emit_diagnostic: unsafe extern "C" fn(Call, u32, *const u8, usize),

  pub resolve_get_request: unsafe extern "C" fn(Call) -> RspackStr,
  pub resolve_get_context: unsafe extern "C" fn(Call) -> RspackStr,
  pub resolve_get_issuer: unsafe extern "C" fn(Call) -> RspackStr,
  pub resolve_get_dependency_type: unsafe extern "C" fn(Call) -> RspackStr,
  pub resolve_set_request: unsafe extern "C" fn(Call, *const u8, usize),

  pub asset_count: unsafe extern "C" fn(Call) -> usize,
  pub asset_name: unsafe extern "C" fn(Call, usize) -> RspackStr,
  pub asset_source: unsafe extern "C" fn(Call, *const u8, usize) -> RspackStr,
  pub asset_source_map: unsafe extern "C" fn(Call, *const u8, usize) -> RspackStr,
  pub asset_update:
    unsafe extern "C" fn(Call, *const u8, usize, *const u8, usize, *const u8, usize) -> bool,
  pub asset_emit: unsafe extern "C" fn(Call, *const u8, usize, *const u8, usize) -> bool,
  pub asset_rename: unsafe extern "C" fn(Call, *const u8, usize, *const u8, usize) -> bool,
  pub asset_delete: unsafe extern "C" fn(Call, *const u8, usize) -> bool,

  pub module_count: unsafe extern "C" fn(Call) -> usize,
  pub module_identifier: unsafe extern "C" fn(Call, usize) -> RspackStr,
  pub module_resource: unsafe extern "C" fn(Call, usize) -> RspackStr,
  pub module_size: unsafe extern "C" fn(Call, usize) -> f64,
  pub module_dependency_count: unsafe extern "C" fn(Call, usize) -> usize,
  pub module_dependency: unsafe extern "C" fn(Call, usize, usize) -> isize,

  pub chunk_count: unsafe extern "C" fn(Call) -> usize,
  pub chunk_name: unsafe extern "C" fn(Call, usize) -> RspackStr,
  pub chunk_id: unsafe extern "C" fn(Call, usize) -> RspackStr,
  pub chunk_is_initial: unsafe extern "C" fn(Call, usize) -> bool,
  pub chunk_file_count: unsafe extern "C" fn(Call, usize) -> usize,
  pub chunk_file: unsafe extern "C" fn(Call, usize, usize) -> RspackStr,
  pub chunk_module_count: unsafe extern "C" fn(Call, usize) -> usize,
  pub chunk_module: unsafe extern "C" fn(Call, usize, usize) -> isize,
  pub chunk_entry_module_count: unsafe extern "C" fn(Call, usize) -> usize,
  pub chunk_entry_module: unsafe extern "C" fn(Call, usize, usize) -> isize,

  pub error_count: unsafe extern "C" fn(Call) -> usize,
  pub error_message: unsafe extern "C" fn(Call, usize) -> RspackStr,
  pub warning_count: unsafe extern "C" fn(Call) -> usize,
}

pub type PluginInitFn = unsafe extern "C" fn(
  *const RspackPluginApi,
  RspackPluginCall,
  *const u8,
  usize,
  *mut *mut c_void,
) -> i32;
pub type PluginHookFn = unsafe extern "C" fn(*mut c_void, RspackPluginCall) -> i32;
