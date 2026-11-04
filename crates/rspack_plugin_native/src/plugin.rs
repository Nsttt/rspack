//! Runs plugins shipped as native dynamic libraries (proof of concept).
//!
//! `new rspack.experiments.NativePlugin({ path, options })` opens the library,
//! calls `rspack_native_plugin_init` and taps the hooks it asked for:
//!
//! - `before_resolve` (normalModuleFactory.hooks.beforeResolve): rewrite or
//!   ignore requests.
//! - `build_start` (compiler.hooks.thisCompilation).
//! - `process_assets` (compilation.hooks.processAssets): read, update, emit,
//!   rename and delete assets; read the module and chunk graphs.
//! - `done` (compiler.hooks.done): read the finished compilation.

use std::{any::Any, ffi::c_void, sync::Arc};

use rspack_core::{
  Compilation, CompilationAsset, CompilationParams, CompilationProcessAssets, CompilerDone,
  CompilerThisCompilation, ModuleFactoryCreateData, ModuleIdentifier,
  NormalModuleFactoryBeforeResolve, Plugin,
  rspack_sources::{
    BoxSource, MapOptions, RawBufferSource, RawStringSource, SourceExt, SourceMap, SourceMapSource,
    WithoutOriginalOptions,
  },
};
use rspack_error::{Diagnostic, Result, error};
use rspack_hook::{plugin, plugin_hook};
use rspack_native_sdk::abi::{self, RspackPluginApi, RspackPluginCall, RspackStr};
use rustc_hash::FxHashMap;

use crate::library::{self, copy_bytes, copy_string};

// ---------------------------------------------------------------------------
// Per-call state, addressed by the opaque `RspackPluginCall` handle.
// ---------------------------------------------------------------------------

struct ResolveInputs {
  request: String,
  context: String,
  issuer: Option<String>,
  dependency_type: String,
  new_request: Option<String>,
}

struct ModuleInfo {
  identifier: String,
  resource: Option<String>,
  size: f64,
  dependencies: Vec<usize>,
}

struct ChunkInfo {
  name: Option<String>,
  id: Option<String>,
  initial: bool,
  files: Vec<String>,
  modules: Vec<usize>,
  entry_modules: Vec<usize>,
}

struct GraphSnapshot {
  modules: Vec<ModuleInfo>,
  chunks: Vec<ChunkInfo>,
}

impl GraphSnapshot {
  fn new(compilation: &Compilation) -> Self {
    let module_graph = compilation.get_module_graph();
    let mut ids: Vec<ModuleIdentifier> = module_graph.modules().map(|(id, _)| *id).collect();
    ids.sort_unstable();
    let index: FxHashMap<ModuleIdentifier, usize> =
      ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let indices = |ids: &mut dyn Iterator<Item = &ModuleIdentifier>| {
      let mut out: Vec<usize> = ids.filter_map(|id| index.get(id).copied()).collect();
      out.sort_unstable();
      out.dedup();
      out
    };

    let modules = ids
      .iter()
      .map(|id| {
        let module = module_graph.module_by_identifier(id);
        ModuleInfo {
          identifier: id.to_string(),
          resource: module
            .and_then(|m| m.as_normal_module())
            .map(|m| m.resource_resolved_data().resource().to_owned()),
          size: module.map_or(0.0, |m| m.size(None, Some(compilation))),
          dependencies: indices(
            &mut module_graph
              .get_outgoing_connections(id)
              .map(|c| c.module_identifier()),
          ),
        }
      })
      .collect();

    let artifact = &compilation.build_chunk_graph_artifact;
    let mut chunks: Vec<ChunkInfo> = artifact
      .chunk_by_ukey
      .values()
      .map(|chunk| {
        let ukey = chunk.ukey();
        let mut files: Vec<String> = chunk.files().iter().cloned().collect();
        files.sort_unstable();
        let entry_modules = artifact.chunk_graph.get_chunk_entry_modules(&ukey);
        ChunkInfo {
          name: chunk.name().map(ToOwned::to_owned),
          id: chunk.id().map(|id| id.as_str().to_owned()),
          initial: chunk.can_be_initial(&artifact.chunk_group_by_ukey),
          files,
          modules: indices(
            &mut artifact
              .chunk_graph
              .get_chunk_modules_identifier(&ukey)
              .iter(),
          ),
          entry_modules: indices(&mut entry_modules.iter()),
        }
      })
      .collect();
    chunks.sort_by(|a, b| (&a.id, &a.name).cmp(&(&b.id, &b.name)));
    Self { modules, chunks }
  }
}

struct PluginCall {
  // init
  taps: u32,
  stage: Option<i32>,
  // every hook
  error: Option<String>,
  diagnostics: Vec<(u32, String)>,
  // before_resolve
  resolve: Option<ResolveInputs>,
  // compilation hooks; `mutable` only in process_assets / build_start
  compilation: *mut Compilation,
  mutable: bool,
  assets: Option<Vec<String>>,
  graph: Option<Box<GraphSnapshot>>,
  errors: Option<Vec<String>>,
  /// Keeps every value handed to the plugin alive until the call returns,
  /// including snapshots replaced after a mutation.
  arena: Vec<Box<dyn Any>>,
}

impl PluginCall {
  fn new() -> Self {
    Self {
      taps: 0,
      stage: None,
      error: None,
      diagnostics: Vec::new(),
      resolve: None,
      compilation: std::ptr::null_mut(),
      mutable: false,
      assets: None,
      graph: None,
      errors: None,
      arena: Vec::new(),
    }
  }

  fn handle(&mut self) -> RspackPluginCall {
    std::ptr::from_mut(self) as RspackPluginCall
  }

  fn compilation(&self) -> Option<&Compilation> {
    // SAFETY: set only while the hook that owns the compilation is running.
    unsafe { self.compilation.as_ref() }
  }

  fn compilation_mut(&mut self) -> Option<&mut Compilation> {
    if !self.mutable {
      return None;
    }
    // SAFETY: `mutable` is only set when the hook got `&mut Compilation`,
    // which is not used while the plugin runs.
    unsafe { self.compilation.as_mut() }
  }

  fn keep(&mut self, bytes: Vec<u8>) -> RspackStr {
    let bytes = Box::new(bytes);
    let value = RspackStr::from_bytes(&bytes);
    self.arena.push(bytes);
    value
  }

  /// Assets or chunk files changed: rebuild snapshots on next access.
  fn invalidate(&mut self) {
    if let Some(assets) = self.assets.take() {
      self.arena.push(Box::new(assets));
    }
    if let Some(graph) = self.graph.take() {
      self.arena.push(graph);
    }
  }

  fn assets(&mut self) -> &[String] {
    if self.assets.is_none() {
      let mut names: Vec<String> = self
        .compilation()
        .map(|c| c.assets().keys().cloned().collect())
        .unwrap_or_default();
      names.sort_unstable();
      self.assets = Some(names);
    }
    self.assets.as_deref().unwrap_or_default()
  }

  fn graph(&mut self) -> Option<&GraphSnapshot> {
    if self.graph.is_none() {
      let graph = GraphSnapshot::new(self.compilation()?);
      self.graph = Some(Box::new(graph));
    }
    self.graph.as_deref()
  }

  fn module(&mut self, index: usize) -> Option<&ModuleInfo> {
    self.graph()?.modules.get(index)
  }

  fn chunk(&mut self, index: usize) -> Option<&ChunkInfo> {
    self.graph()?.chunks.get(index)
  }

  fn errors(&mut self) -> &[String] {
    if self.errors.is_none() {
      let errors = self
        .compilation()
        .map(|c| c.get_errors().map(|d| d.error.message.clone()).collect())
        .unwrap_or_default();
      self.errors = Some(errors);
    }
    self.errors.as_deref().unwrap_or_default()
  }
}

/// # Safety
/// `call` must be a handle from `PluginCall::handle` whose call is running.
unsafe fn state<'a>(call: RspackPluginCall) -> &'a mut PluginCall {
  unsafe { &mut *(call as *mut PluginCall) }
}

fn str_of(value: Option<&String>) -> RspackStr {
  RspackStr::from_opt(value.map(|s| s.as_bytes()))
}

fn index_of(value: Option<&usize>) -> isize {
  value
    .and_then(|i| isize::try_from(*i).ok())
    .unwrap_or(abi::NO_INDEX)
}

fn make_source(
  name: &str,
  content: Vec<u8>,
  map: Option<Vec<u8>>,
) -> std::result::Result<BoxSource, String> {
  match String::from_utf8(content) {
    Ok(code) => match map {
      Some(map) => {
        let source_map = SourceMap::from_json(String::from_utf8_lossy(&map).into_owned())
          .map_err(|e| format!("invalid source map for `{name}`: {e}"))?;
        Ok(
          SourceMapSource::new(WithoutOriginalOptions {
            value: code,
            name: name.to_owned(),
            source_map,
          })
          .boxed(),
        )
      }
      None => Ok(RawStringSource::from(code).boxed()),
    },
    Err(e) => Ok(RawBufferSource::from(e.into_bytes()).boxed()),
  }
}

// ---- callbacks --------------------------------------------------------------

unsafe extern "C" fn tap(call: RspackPluginCall, hook: u32) {
  if hook < 32 {
    unsafe { state(call) }.taps |= 1 << hook;
  }
}
unsafe extern "C" fn set_process_assets_stage(call: RspackPluginCall, stage: i32) {
  unsafe { state(call) }.stage = Some(stage);
}
unsafe extern "C" fn set_error(call: RspackPluginCall, message: *const u8, len: usize) {
  unsafe { state(call) }.error = Some(unsafe { copy_string(message, len) });
}
unsafe extern "C" fn emit_diagnostic(
  call: RspackPluginCall,
  severity: u32,
  message: *const u8,
  len: usize,
) {
  let message = unsafe { copy_string(message, len) };
  unsafe { state(call) }.diagnostics.push((severity, message));
}

unsafe extern "C" fn resolve_get_request(call: RspackPluginCall) -> RspackStr {
  str_of(unsafe { state(call) }.resolve.as_ref().map(|r| &r.request))
}
unsafe extern "C" fn resolve_get_context(call: RspackPluginCall) -> RspackStr {
  str_of(unsafe { state(call) }.resolve.as_ref().map(|r| &r.context))
}
unsafe extern "C" fn resolve_get_issuer(call: RspackPluginCall) -> RspackStr {
  str_of(
    unsafe { state(call) }
      .resolve
      .as_ref()
      .and_then(|r| r.issuer.as_ref()),
  )
}
unsafe extern "C" fn resolve_get_dependency_type(call: RspackPluginCall) -> RspackStr {
  str_of(
    unsafe { state(call) }
      .resolve
      .as_ref()
      .map(|r| &r.dependency_type),
  )
}
unsafe extern "C" fn resolve_set_request(call: RspackPluginCall, request: *const u8, len: usize) {
  let request = unsafe { copy_string(request, len) };
  if let Some(resolve) = unsafe { state(call) }.resolve.as_mut() {
    resolve.new_request = Some(request);
  }
}

unsafe extern "C" fn asset_count(call: RspackPluginCall) -> usize {
  unsafe { state(call) }.assets().len()
}
unsafe extern "C" fn asset_name(call: RspackPluginCall, index: usize) -> RspackStr {
  str_of(unsafe { state(call) }.assets().get(index))
}
unsafe extern "C" fn asset_source(
  call: RspackPluginCall,
  name: *const u8,
  len: usize,
) -> RspackStr {
  let name = unsafe { copy_string(name, len) };
  let state = unsafe { state(call) };
  let bytes = state
    .compilation()
    .and_then(|c| c.assets().get(&name))
    .and_then(|asset| asset.get_source())
    .map(|source| source.buffer().into_owned());
  bytes.map_or(RspackStr::NONE, |bytes| state.keep(bytes))
}
unsafe extern "C" fn asset_source_map(
  call: RspackPluginCall,
  name: *const u8,
  len: usize,
) -> RspackStr {
  let name = unsafe { copy_string(name, len) };
  let state = unsafe { state(call) };
  let json = state
    .compilation()
    .and_then(|c| c.assets().get(&name))
    .and_then(|asset| asset.get_source())
    .and_then(|source| source.map(&MapOptions::default()))
    .map(|map| map.to_json().into_bytes());
  json.map_or(RspackStr::NONE, |json| state.keep(json))
}
unsafe extern "C" fn asset_update(
  call: RspackPluginCall,
  name: *const u8,
  name_len: usize,
  data: *const u8,
  len: usize,
  map: *const u8,
  map_len: usize,
) -> bool {
  let name = unsafe { copy_string(name, name_len) };
  let content = unsafe { copy_bytes(data, len) };
  let map = (map_len > 0).then(|| unsafe { copy_bytes(map, map_len) });
  let state = unsafe { state(call) };
  let source = match make_source(&name, content, map) {
    Ok(source) => source,
    Err(message) => {
      state.diagnostics.push((abi::SEVERITY_ERROR, message));
      return false;
    }
  };
  let Some(compilation) = state.compilation_mut() else {
    return false;
  };
  let updated = compilation
    .update_asset(&name, |_, info| Ok((source, info)))
    .is_ok();
  state.invalidate();
  updated
}
unsafe extern "C" fn asset_emit(
  call: RspackPluginCall,
  name: *const u8,
  name_len: usize,
  data: *const u8,
  len: usize,
) -> bool {
  let name = unsafe { copy_string(name, name_len) };
  let content = unsafe { copy_bytes(data, len) };
  let state = unsafe { state(call) };
  let Ok(source) = make_source(&name, content, None) else {
    return false;
  };
  let Some(compilation) = state.compilation_mut() else {
    return false;
  };
  compilation.emit_asset(name, CompilationAsset::from(source));
  state.invalidate();
  true
}
unsafe extern "C" fn asset_rename(
  call: RspackPluginCall,
  name: *const u8,
  name_len: usize,
  new_name: *const u8,
  new_name_len: usize,
) -> bool {
  let name = unsafe { copy_string(name, name_len) };
  let new_name = unsafe { copy_string(new_name, new_name_len) };
  let state = unsafe { state(call) };
  let Some(compilation) = state.compilation_mut() else {
    return false;
  };
  if !compilation.assets().contains_key(&name) {
    return false;
  }
  compilation.rename_asset(&name, new_name);
  state.invalidate();
  true
}
unsafe extern "C" fn asset_delete(call: RspackPluginCall, name: *const u8, len: usize) -> bool {
  let name = unsafe { copy_string(name, len) };
  let state = unsafe { state(call) };
  let Some(compilation) = state.compilation_mut() else {
    return false;
  };
  if !compilation.assets().contains_key(&name) {
    return false;
  }
  compilation.delete_asset(&name);
  state.invalidate();
  true
}

unsafe extern "C" fn module_count(call: RspackPluginCall) -> usize {
  unsafe { state(call) }
    .graph()
    .map_or(0, |g| g.modules.len())
}
unsafe extern "C" fn module_identifier(call: RspackPluginCall, module: usize) -> RspackStr {
  str_of(unsafe { state(call) }.module(module).map(|m| &m.identifier))
}
unsafe extern "C" fn module_resource(call: RspackPluginCall, module: usize) -> RspackStr {
  str_of(
    unsafe { state(call) }
      .module(module)
      .and_then(|m| m.resource.as_ref()),
  )
}
unsafe extern "C" fn module_size(call: RspackPluginCall, module: usize) -> f64 {
  unsafe { state(call) }
    .module(module)
    .map_or(0.0, |m| m.size)
}
unsafe extern "C" fn module_dependency_count(call: RspackPluginCall, module: usize) -> usize {
  unsafe { state(call) }
    .module(module)
    .map_or(0, |m| m.dependencies.len())
}
unsafe extern "C" fn module_dependency(call: RspackPluginCall, module: usize, i: usize) -> isize {
  index_of(
    unsafe { state(call) }
      .module(module)
      .and_then(|m| m.dependencies.get(i)),
  )
}

unsafe extern "C" fn chunk_count(call: RspackPluginCall) -> usize {
  unsafe { state(call) }.graph().map_or(0, |g| g.chunks.len())
}
unsafe extern "C" fn chunk_name(call: RspackPluginCall, chunk: usize) -> RspackStr {
  str_of(
    unsafe { state(call) }
      .chunk(chunk)
      .and_then(|c| c.name.as_ref()),
  )
}
unsafe extern "C" fn chunk_id(call: RspackPluginCall, chunk: usize) -> RspackStr {
  str_of(
    unsafe { state(call) }
      .chunk(chunk)
      .and_then(|c| c.id.as_ref()),
  )
}
unsafe extern "C" fn chunk_is_initial(call: RspackPluginCall, chunk: usize) -> bool {
  unsafe { state(call) }
    .chunk(chunk)
    .is_some_and(|c| c.initial)
}
unsafe extern "C" fn chunk_file_count(call: RspackPluginCall, chunk: usize) -> usize {
  unsafe { state(call) }
    .chunk(chunk)
    .map_or(0, |c| c.files.len())
}
unsafe extern "C" fn chunk_file(call: RspackPluginCall, chunk: usize, i: usize) -> RspackStr {
  str_of(
    unsafe { state(call) }
      .chunk(chunk)
      .and_then(|c| c.files.get(i)),
  )
}
unsafe extern "C" fn chunk_module_count(call: RspackPluginCall, chunk: usize) -> usize {
  unsafe { state(call) }
    .chunk(chunk)
    .map_or(0, |c| c.modules.len())
}
unsafe extern "C" fn chunk_module(call: RspackPluginCall, chunk: usize, i: usize) -> isize {
  index_of(
    unsafe { state(call) }
      .chunk(chunk)
      .and_then(|c| c.modules.get(i)),
  )
}
unsafe extern "C" fn chunk_entry_module_count(call: RspackPluginCall, chunk: usize) -> usize {
  unsafe { state(call) }
    .chunk(chunk)
    .map_or(0, |c| c.entry_modules.len())
}
unsafe extern "C" fn chunk_entry_module(call: RspackPluginCall, chunk: usize, i: usize) -> isize {
  index_of(
    unsafe { state(call) }
      .chunk(chunk)
      .and_then(|c| c.entry_modules.get(i)),
  )
}

unsafe extern "C" fn error_count(call: RspackPluginCall) -> usize {
  unsafe { state(call) }.errors().len()
}
unsafe extern "C" fn error_message(call: RspackPluginCall, index: usize) -> RspackStr {
  str_of(unsafe { state(call) }.errors().get(index))
}
unsafe extern "C" fn warning_count(call: RspackPluginCall) -> usize {
  unsafe { state(call) }
    .compilation()
    .map_or(0, |c| c.get_warnings().count())
}

static PLUGIN_API: RspackPluginApi = RspackPluginApi {
  size: std::mem::size_of::<RspackPluginApi>(),
  abi_version: abi::PLUGIN_ABI_VERSION,
  reserved: 0,
  tap,
  set_process_assets_stage,
  set_error,
  emit_diagnostic,
  resolve_get_request,
  resolve_get_context,
  resolve_get_issuer,
  resolve_get_dependency_type,
  resolve_set_request,
  asset_count,
  asset_name,
  asset_source,
  asset_source_map,
  asset_update,
  asset_emit,
  asset_rename,
  asset_delete,
  module_count,
  module_identifier,
  module_resource,
  module_size,
  module_dependency_count,
  module_dependency,
  chunk_count,
  chunk_name,
  chunk_id,
  chunk_is_initial,
  chunk_file_count,
  chunk_file,
  chunk_module_count,
  chunk_module,
  chunk_entry_module_count,
  chunk_entry_module,
  error_count,
  error_message,
  warning_count,
};

// ---------------------------------------------------------------------------
// Libraries and instances.
// ---------------------------------------------------------------------------

struct PluginLibrary {
  init: abi::PluginInitFn,
  hooks: [Option<abi::PluginHookFn>; 4],
  deinit: Option<abi::DeinitFn>,
}

const HOOK_SYMBOLS: [&[u8]; 4] = [
  abi::SYMBOL_PLUGIN_BEFORE_RESOLVE,
  abi::SYMBOL_PLUGIN_BUILD_START,
  abi::SYMBOL_PLUGIN_PROCESS_ASSETS,
  abi::SYMBOL_PLUGIN_DONE,
];

fn load_plugin_library(path: &str) -> std::result::Result<PluginLibrary, String> {
  let library = library::open(path, "native plugin")?;
  // SAFETY: the symbol types match `rspack_native.h`; libraries are never
  // unloaded, so the function pointers stay valid.
  unsafe {
    let missing = |symbol: &[u8]| {
      format!(
        "`{path}` is not an Rspack native plugin: missing `{}`",
        library::symbol_name(symbol)
      )
    };
    let abi_version = library::symbol::<abi::AbiVersionFn>(library, abi::SYMBOL_PLUGIN_ABI_VERSION)
      .ok_or_else(|| missing(abi::SYMBOL_PLUGIN_ABI_VERSION))?;
    let version = abi_version();
    if version != abi::PLUGIN_ABI_VERSION {
      return Err(format!(
        "native plugin `{path}` was built for ABI v{version}, but this Rspack implements v{}. Rebuild it against a matching rspack_native_sdk.",
        abi::PLUGIN_ABI_VERSION
      ));
    }
    Ok(PluginLibrary {
      init: library::symbol(library, abi::SYMBOL_PLUGIN_INIT)
        .ok_or_else(|| missing(abi::SYMBOL_PLUGIN_INIT))?,
      hooks: HOOK_SYMBOLS.map(|symbol| library::symbol(library, symbol)),
      deinit: library::symbol(library, abi::SYMBOL_PLUGIN_DEINIT),
    })
  }
}

pub struct PluginInstance {
  path: String,
  library: PluginLibrary,
  state: *mut c_void,
  taps: u32,
  stage: i32,
}

// SAFETY: the ABI requires before_resolve to be thread safe; other hooks are
// never called concurrently.
unsafe impl Send for PluginInstance {}
unsafe impl Sync for PluginInstance {}

impl Drop for PluginInstance {
  fn drop(&mut self) {
    if let Some(deinit) = self.library.deinit {
      // SAFETY: `state` came from this library's `init` and is freed once.
      unsafe { deinit(self.state) };
    }
  }
}

impl std::fmt::Debug for PluginInstance {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("PluginInstance")
      .field("path", &self.path)
      .field("taps", &self.taps)
      .field("stage", &self.stage)
      .finish_non_exhaustive()
  }
}

impl PluginInstance {
  fn new(path: &str, options: &str) -> std::result::Result<Self, String> {
    let library = load_plugin_library(path)?;
    let mut call = PluginCall::new();
    let mut state: *mut c_void = std::ptr::null_mut();
    // SAFETY: arguments follow the contract in `rspack_native.h`.
    let status = unsafe {
      (library.init)(
        &raw const PLUGIN_API,
        call.handle(),
        options.as_ptr(),
        options.len(),
        &raw mut state,
      )
    };
    if status != abi::PLUGIN_OK {
      return Err(format!(
        "native plugin `{path}` failed to initialize: {}",
        call.error.unwrap_or_else(|| "unknown error".into())
      ));
    }
    let instance = Self {
      path: path.to_owned(),
      library,
      state,
      taps: call.taps,
      stage: call.stage.unwrap_or(100 /* RSPACK_STAGE_OPTIMIZE */),
    };
    for (hook, symbol) in HOOK_SYMBOLS.iter().enumerate() {
      if instance.taps(hook as u32) && instance.library.hooks[hook].is_none() {
        return Err(format!(
          "native plugin `{path}` taps a hook but does not export `{}`",
          library::symbol_name(symbol)
        ));
      }
    }
    Ok(instance)
  }

  fn taps(&self, hook: u32) -> bool {
    self.taps & (1 << hook) != 0
  }

  /// Calls a hook entry point. Returns its status, or an error carrying the
  /// plugin's message.
  fn call(&self, hook: u32, name: &str, call: &mut PluginCall) -> Result<i32> {
    let Some(entry) = self.library.hooks[hook as usize] else {
      return Ok(abi::PLUGIN_OK);
    };
    // SAFETY: `state` came from `init`; `call` outlives the call.
    let status = unsafe { entry(self.state, call.handle()) };
    if status == abi::PLUGIN_ERROR {
      return Err(error!(
        "native plugin `{}` failed in {name}: {}",
        self.path,
        call.error.take().unwrap_or_else(|| "unknown error".into())
      ));
    }
    Ok(status)
  }

  fn call_compilation(
    &self,
    hook: u32,
    name: &str,
    compilation: *mut Compilation,
    mutable: bool,
  ) -> Result<Vec<Diagnostic>> {
    let mut call = PluginCall::new();
    call.compilation = compilation;
    call.mutable = mutable;
    self.call(hook, name, &mut call)?;
    Ok(diagnostics(&self.path, call.diagnostics))
  }
}

fn diagnostics(path: &str, diagnostics: Vec<(u32, String)>) -> Vec<Diagnostic> {
  diagnostics
    .into_iter()
    .map(|(severity, message)| {
      let title = format!("NativePlugin({})", file_name(path));
      if severity == abi::SEVERITY_WARNING {
        Diagnostic::warn(title, message)
      } else {
        Diagnostic::error(title, message)
      }
    })
    .collect()
}

fn file_name(path: &str) -> &str {
  path.rsplit(['/', '\\']).next().unwrap_or(path)
}

// ---------------------------------------------------------------------------
// The Rspack plugin.
// ---------------------------------------------------------------------------

#[plugin]
#[derive(Debug)]
pub struct NativePlugin {
  instance: Arc<PluginInstance>,
}

impl NativePlugin {
  /// `options` is JSON passed to the plugin's init, or empty.
  pub fn create(path: &str, options: &str) -> Result<Self> {
    let instance = PluginInstance::new(path, options).map_err(|e| error!("{e}"))?;
    Ok(Self::new_inner(Arc::new(instance)))
  }
}

impl Plugin for NativePlugin {
  fn name(&self) -> &'static str {
    "NativePlugin"
  }

  fn apply(&self, ctx: &mut rspack_core::ApplyContext<'_>) -> Result<()> {
    let instance = &self.instance;
    if instance.taps(abi::HOOK_BEFORE_RESOLVE) {
      ctx
        .normal_module_factory_hooks
        .before_resolve
        .tap(before_resolve::new(self));
    }
    if instance.taps(abi::HOOK_BUILD_START) {
      ctx
        .compiler_hooks
        .this_compilation
        .tap(this_compilation::new(self));
    }
    if instance.taps(abi::HOOK_PROCESS_ASSETS) {
      ctx
        .compilation_hooks
        .process_assets
        .tap(process_assets::new(self));
    }
    if instance.taps(abi::HOOK_DONE) {
      ctx.compiler_hooks.done.tap(done::new(self));
    }
    Ok(())
  }
}

#[plugin_hook(NormalModuleFactoryBeforeResolve for NativePlugin, tracing = false)]
async fn before_resolve(&self, data: &mut ModuleFactoryCreateData) -> Result<Option<bool>> {
  let mut call = PluginCall::new();
  call.resolve = Some(ResolveInputs {
    request: data.request.clone(),
    context: data.context.as_path().as_str().to_owned(),
    issuer: data.issuer.as_deref().map(ToOwned::to_owned),
    dependency_type: data
      .dependencies
      .first()
      .map(|d| d.dependency_type().as_str().to_owned())
      .unwrap_or_default(),
    new_request: None,
  });
  let status = self
    .instance
    .call(abi::HOOK_BEFORE_RESOLVE, "before_resolve", &mut call)?;
  data.diagnostics.extend(diagnostics(
    &self.instance.path,
    std::mem::take(&mut call.diagnostics),
  ));
  if let Some(request) = call.resolve.and_then(|r| r.new_request) {
    data.request = request;
  }
  Ok((status == abi::PLUGIN_IGNORE).then_some(false))
}

#[plugin_hook(CompilerThisCompilation for NativePlugin)]
async fn this_compilation(
  &self,
  compilation: &mut Compilation,
  _params: &mut CompilationParams,
) -> Result<()> {
  let diagnostics = self.instance.call_compilation(
    abi::HOOK_BUILD_START,
    "build_start",
    std::ptr::from_mut(compilation),
    true,
  )?;
  compilation.extend_diagnostics(diagnostics);
  Ok(())
}

#[plugin_hook(CompilationProcessAssets for NativePlugin, stage = self.instance.stage)]
async fn process_assets(&self, compilation: &mut Compilation) -> Result<()> {
  let diagnostics = self.instance.call_compilation(
    abi::HOOK_PROCESS_ASSETS,
    "process_assets",
    std::ptr::from_mut(compilation),
    true,
  )?;
  compilation.extend_diagnostics(diagnostics);
  Ok(())
}

#[plugin_hook(CompilerDone for NativePlugin)]
async fn done(&self, compilation: &Compilation) -> Result<()> {
  // Read only: `mutable` is false, so the pointer is never written through.
  let diagnostics = self.instance.call_compilation(
    abi::HOOK_DONE,
    "done",
    std::ptr::from_ref(compilation).cast_mut(),
    false,
  )?;
  for diagnostic in diagnostics {
    tracing::warn!("{}", diagnostic.error.message);
  }
  Ok(())
}
