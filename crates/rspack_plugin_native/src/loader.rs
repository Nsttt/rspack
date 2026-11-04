//! Runs loaders shipped as native dynamic libraries (proof of concept).
//!
//! A rule using `loader: "native:<request>"` resolves `<request>` like any
//! loader, `dlopen`s the result and talks to it through the C ABI in
//! `rspack_native_sdk/include/rspack_native.h`.

use std::{
  ffi::c_void,
  sync::{Arc, LazyLock, Mutex, OnceLock},
};

use rspack_cacheable::{cacheable, cacheable_dyn, with::Skip};
use rspack_core::{
  BoxLoader, Context, ModuleFactoryCreateData, ModuleRuleUseLoader,
  NormalModuleFactoryResolveLoader, Plugin, ResolveResult, Resolver, RunnerContext,
};
use rspack_error::{Diagnostic, Result, error};
use rspack_hash::{HashFunction, RspackHasher};
use rspack_hook::{plugin, plugin_hook};
use rspack_loader_runner::{Content, Identifier, Loader, LoaderContext};
use rspack_native_sdk::abi::{self, RspackLoaderApi, RspackLoaderCall, RspackStr};
use rspack_util::identifier::split_at_query_mark;
use rustc_hash::FxHashMap;
use tokio::sync::RwLock;

use crate::library;

pub const NATIVE_LOADER_PREFIX: &str = "native:";

// ---------------------------------------------------------------------------
// Host side of the ABI: one `CallState` per entry-point call, addressed by the
// opaque `RspackLoaderCall` handle.
// ---------------------------------------------------------------------------

struct CallState {
  content: RspackStr,
  source_map: RspackStr,
  resource: RspackStr,
  resource_path: RspackStr,
  resource_query: RspackStr,
  output: Option<(Vec<u8>, Option<Vec<u8>>)>,
  dependencies: Vec<(u32, String)>,
  diagnostics: Vec<(u32, String)>,
  error: Option<String>,
}

impl CallState {
  fn new() -> Self {
    Self {
      content: RspackStr::NONE,
      source_map: RspackStr::NONE,
      resource: RspackStr::NONE,
      resource_path: RspackStr::NONE,
      resource_query: RspackStr::NONE,
      output: None,
      dependencies: Vec::new(),
      diagnostics: Vec::new(),
      error: None,
    }
  }

  fn handle(&mut self) -> RspackLoaderCall {
    std::ptr::from_mut(self) as RspackLoaderCall
  }
}

/// # Safety
/// `call` must be a handle from `CallState::handle` whose call is still running.
unsafe fn call_state<'a>(call: RspackLoaderCall) -> &'a mut CallState {
  unsafe { &mut *(call as *mut CallState) }
}

unsafe extern "C" fn host_get_content(call: RspackLoaderCall) -> RspackStr {
  unsafe { call_state(call) }.content
}
unsafe extern "C" fn host_get_source_map(call: RspackLoaderCall) -> RspackStr {
  unsafe { call_state(call) }.source_map
}
unsafe extern "C" fn host_get_resource(call: RspackLoaderCall) -> RspackStr {
  unsafe { call_state(call) }.resource
}
unsafe extern "C" fn host_get_resource_path(call: RspackLoaderCall) -> RspackStr {
  unsafe { call_state(call) }.resource_path
}
unsafe extern "C" fn host_get_resource_query(call: RspackLoaderCall) -> RspackStr {
  unsafe { call_state(call) }.resource_query
}
unsafe extern "C" fn host_set_content(
  call: RspackLoaderCall,
  data: *const u8,
  len: usize,
  map: *const u8,
  map_len: usize,
) {
  let state = unsafe { call_state(call) };
  let content = unsafe { library::copy_bytes(data, len) };
  let map = (map_len > 0).then(|| unsafe { library::copy_bytes(map, map_len) });
  state.output = Some((content, map));
}
unsafe extern "C" fn host_add_dependency(
  call: RspackLoaderCall,
  kind: u32,
  path: *const u8,
  len: usize,
) {
  let path = unsafe { library::copy_string(path, len) };
  unsafe { call_state(call) }.dependencies.push((kind, path));
}
unsafe extern "C" fn host_emit_diagnostic(
  call: RspackLoaderCall,
  severity: u32,
  message: *const u8,
  len: usize,
) {
  let message = unsafe { library::copy_string(message, len) };
  unsafe { call_state(call) }
    .diagnostics
    .push((severity, message));
}
unsafe extern "C" fn host_set_error(call: RspackLoaderCall, message: *const u8, len: usize) {
  unsafe { call_state(call) }.error = Some(unsafe { library::copy_string(message, len) });
}

static HOST_API: RspackLoaderApi = RspackLoaderApi {
  size: std::mem::size_of::<RspackLoaderApi>(),
  abi_version: abi::ABI_VERSION,
  reserved: 0,
  get_content: host_get_content,
  get_source_map: host_get_source_map,
  get_resource: host_get_resource,
  get_resource_path: host_get_resource_path,
  get_resource_query: host_get_resource_query,
  set_content: host_set_content,
  add_dependency: host_add_dependency,
  emit_diagnostic: host_emit_diagnostic,
  set_error: host_set_error,
};

// ---------------------------------------------------------------------------
// Libraries and loader instances.
// ---------------------------------------------------------------------------

struct NativeLibrary {
  init: abi::InitFn,
  run: abi::RunFn,
  deinit: Option<abi::DeinitFn>,
}

static LOADER_LIBRARIES: LazyLock<Mutex<FxHashMap<String, &'static NativeLibrary>>> =
  LazyLock::new(Default::default);

fn load_library(path: &str) -> std::result::Result<&'static NativeLibrary, String> {
  let mut libraries = LOADER_LIBRARIES.lock().map_err(|e| e.to_string())?;
  if let Some(library) = libraries.get(path) {
    return Ok(library);
  }
  let library = library::open(path, "native loader")?;
  // SAFETY: the symbol types match `rspack_native.h`; libraries are never
  // unloaded, so the function pointers stay valid.
  let native = unsafe {
    let missing = |symbol: &[u8]| {
      format!(
        "`{path}` is not an Rspack native loader: missing `{}`",
        library::symbol_name(symbol)
      )
    };
    let abi_version = library::symbol::<abi::AbiVersionFn>(library, abi::SYMBOL_ABI_VERSION)
      .ok_or_else(|| missing(abi::SYMBOL_ABI_VERSION))?;
    let version = abi_version();
    if version != abi::ABI_VERSION {
      return Err(format!(
        "native loader `{path}` was built for ABI v{version}, but this Rspack implements v{}. Rebuild it against a matching rspack_native_sdk.",
        abi::ABI_VERSION
      ));
    }
    NativeLibrary {
      init: library::symbol(library, abi::SYMBOL_INIT).ok_or_else(|| missing(abi::SYMBOL_INIT))?,
      run: library::symbol(library, abi::SYMBOL_RUN).ok_or_else(|| missing(abi::SYMBOL_RUN))?,
      deinit: library::symbol(library, abi::SYMBOL_DEINIT),
    }
  };
  let native: &'static NativeLibrary = Box::leak(Box::new(native));
  libraries.insert(path.to_owned(), native);
  Ok(native)
}

struct Instance {
  library: &'static NativeLibrary,
  state: *mut c_void,
}

// SAFETY: the ABI requires loader state to be thread safe.
unsafe impl Send for Instance {}
unsafe impl Sync for Instance {}

impl Drop for Instance {
  fn drop(&mut self) {
    if let Some(deinit) = self.library.deinit {
      // SAFETY: `state` came from this library's `init` and is freed once.
      unsafe { deinit(self.state) };
    }
  }
}

fn create_instance(path: &str, options: &str) -> std::result::Result<Instance, String> {
  let library = load_library(path)?;
  let mut call = CallState::new();
  let mut state: *mut c_void = std::ptr::null_mut();
  // SAFETY: arguments follow the contract in `rspack_native_loader.h`.
  let status = unsafe {
    (library.init)(
      &raw const HOST_API,
      call.handle(),
      options.as_ptr(),
      options.len(),
      &raw mut state,
    )
  };
  if status != abi::LOADER_OK {
    return Err(format!(
      "native loader `{path}` failed to initialize: {}",
      call.error.unwrap_or_else(|| "unknown error".into())
    ));
  }
  Ok(Instance { library, state })
}

// ---------------------------------------------------------------------------
// The loader.
// ---------------------------------------------------------------------------

#[cacheable]
pub struct NativeLoader {
  identifier: Identifier,
  library_path: String,
  options: String,
  cache_version: Option<String>,
  /// Created on first use, so a loader restored from the persistent cache
  /// reopens its library lazily.
  #[cacheable(with=Skip)]
  instance: OnceLock<std::result::Result<Arc<Instance>, String>>,
}

impl std::fmt::Debug for NativeLoader {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("NativeLoader")
      .field("identifier", &self.identifier)
      .field("library_path", &self.library_path)
      .finish_non_exhaustive()
  }
}

impl NativeLoader {
  fn instance(&self) -> Result<&Arc<Instance>> {
    self
      .instance
      .get_or_init(|| create_instance(&self.library_path, &self.options).map(Arc::new))
      .as_ref()
      .map_err(|e| error!("{e}"))
  }
}

#[cacheable_dyn]
#[async_trait::async_trait]
impl Loader<RunnerContext> for NativeLoader {
  fn identifier(&self) -> Identifier {
    self.identifier
  }

  fn cache_version(&self) -> Option<&str> {
    self.cache_version.as_deref()
  }

  async fn run(&self, loader_context: &mut LoaderContext<RunnerContext>) -> Result<()> {
    let instance = self.instance()?.clone();

    let resource = loader_context.resource().to_owned();
    let resource_path = loader_context
      .resource_path()
      .map(|p| p.as_str().to_owned());
    let resource_query = loader_context.resource_query().map(ToOwned::to_owned);
    let (content, source_map, additional_data) = loader_context.take_all();
    let source_map_json = source_map.as_ref().map(|map| map.to_json());

    let mut call = CallState::new();
    call.content = RspackStr::from_opt(content.as_ref().map(|content| match content {
      Content::String(s) => s.as_bytes(),
      Content::Buffer(b) => b.as_slice(),
    }));
    call.source_map = RspackStr::from_opt(source_map_json.as_deref().map(str::as_bytes));
    call.resource = RspackStr::from_bytes(resource.as_bytes());
    call.resource_path = RspackStr::from_opt(resource_path.as_deref().map(str::as_bytes));
    call.resource_query = RspackStr::from_opt(resource_query.as_deref().map(str::as_bytes));

    // SAFETY: every RspackStr above borrows a local that outlives the call.
    let status = unsafe { (instance.library.run)(instance.state, call.handle()) };

    for (kind, path) in call.dependencies.drain(..) {
      match kind {
        abi::DEPENDENCY_CONTEXT => loader_context.add_context_dependency(path.as_str()),
        abi::DEPENDENCY_MISSING => loader_context.add_missing_dependency(path.as_str()),
        abi::DEPENDENCY_BUILD => loader_context.add_build_dependency(path.as_str()),
        _ => loader_context.add_file_dependency(path.as_str()),
      }
    }
    for (severity, message) in call.diagnostics.drain(..) {
      let diagnostic = if severity == abi::SEVERITY_WARNING {
        Diagnostic::warn("NativeLoaderWarning".into(), message)
      } else {
        Diagnostic::error("NativeLoaderError".into(), message)
      };
      loader_context.emit_diagnostic(diagnostic);
    }

    if status != abi::LOADER_OK {
      return Err(error!(
        "{}",
        call
          .error
          .take()
          .unwrap_or_else(|| format!("native loader `{}` failed", self.library_path))
      ));
    }

    match call.output.take() {
      Some((bytes, map)) => {
        let content = match String::from_utf8(bytes) {
          Ok(s) => Content::String(s),
          Err(e) => Content::Buffer(e.into_bytes()),
        };
        let map = map
          .map(|map| {
            rspack_core::rspack_sources::SourceMap::from_json(
              String::from_utf8_lossy(&map).into_owned(),
            )
          })
          .transpose()
          .map_err(|e| error!("native loader returned an invalid source map: {e}"))?;
        loader_context.finish_with((Some(content), map, additional_data));
      }
      None => loader_context.finish_with((content, source_map, additional_data)),
    }
    Ok(())
  }
}

// ---------------------------------------------------------------------------
// Plugin: turns `native:<request>` rule uses into `NativeLoader`s.
// ---------------------------------------------------------------------------

#[plugin]
#[derive(Debug, Default)]
pub struct NativeLoaderPlugin;

impl NativeLoaderPlugin {
  pub fn new() -> Self {
    Self::new_inner()
  }
}

impl Plugin for NativeLoaderPlugin {
  fn name(&self) -> &'static str {
    "NativeLoaderPlugin"
  }

  fn apply(&self, ctx: &mut rspack_core::ApplyContext<'_>) -> Result<()> {
    ctx
      .normal_module_factory_hooks
      .resolve_loader
      .tap(resolve_loader::new(self));
    Ok(())
  }
}

type LoaderCache = LazyLock<RwLock<FxHashMap<(String, String), Arc<NativeLoader>>>>;
static LOADER_CACHE: LoaderCache = LazyLock::new(Default::default);

#[plugin_hook(NormalModuleFactoryResolveLoader for NativeLoaderPlugin)]
async fn resolve_loader(
  &self,
  context: &Context,
  resolver: &Resolver,
  l: &ModuleRuleUseLoader,
  data: &mut ModuleFactoryCreateData,
) -> Result<Option<BoxLoader>> {
  let loader_request = &l.loader;
  let Some(request) = loader_request.strip_prefix(NATIVE_LOADER_PREFIX) else {
    return Ok(None);
  };
  let options = l.options.clone().unwrap_or_default();
  let key = (loader_request.clone(), options);

  if let Some(loader) = LOADER_CACHE.read().await.get(&key) {
    return Ok(Some(loader.clone()));
  }

  let (request, _) = split_at_query_mark(request);
  let (result, dependencies) = resolver
    .resolve_with_context(context.as_path().as_std_path(), request)
    .await;
  data
    .file_dependencies
    .extend(dependencies.file_dependencies);
  data
    .missing_dependencies
    .extend(dependencies.missing_dependencies);
  let library_path = match result {
    Ok(ResolveResult::Resource(resource)) => resource.path.into_string(),
    Ok(ResolveResult::Ignored) => {
      return Err(error!(
        "native loader `{request}` resolved to an ignored module"
      ));
    }
    Err(e) => return Err(error!("can't resolve native loader `{request}`: {e:?}")),
  };

  // Rebuilding the library invalidates cached modules it transformed.
  let contents = resolver
    .inner_fs()
    .read(rspack_paths::Utf8Path::new(&library_path))
    .await?;
  let mut hasher = RspackHasher::new(&HashFunction::Xxhash64);
  hasher.write(&contents);
  let cache_version = Some(format!(
    "native-abi{}:{:016x}",
    abi::ABI_VERSION,
    hasher.finish()
  ));

  let loader = Arc::new(NativeLoader {
    identifier: Identifier::from(loader_request.as_str()),
    library_path,
    options: key.1.clone(),
    cache_version,
    instance: OnceLock::new(),
  });
  // Fail at resolve time, with the rule's request in the message, rather
  // than once per module.
  loader.instance()?;
  LOADER_CACHE.write().await.insert(key, loader.clone());
  Ok(Some(loader))
}
