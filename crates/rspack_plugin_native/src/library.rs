//! Opening native libraries and reading their symbols.

use std::sync::{LazyLock, Mutex};

use libloading::Library;
use rustc_hash::FxHashMap;

/// Libraries are never unloaded: a loaded library may have registered thread
/// locals or atexit handlers, and unloading it while a worker still runs its
/// code is undefined behavior. One library may be both a loader and a plugin.
static LIBRARIES: LazyLock<Mutex<FxHashMap<String, &'static Library>>> =
  LazyLock::new(Default::default);

pub(crate) fn open(path: &str, what: &str) -> Result<&'static Library, String> {
  let mut libraries = LIBRARIES.lock().map_err(|e| e.to_string())?;
  if let Some(library) = libraries.get(path) {
    return Ok(library);
  }
  // SAFETY: loading a library runs its initializers. Native extensions are
  // trusted code, like any Node.js addon.
  let library =
    unsafe { Library::new(path) }.map_err(|e| format!("failed to load {what} `{path}`: {e}"))?;
  let library: &'static Library = Box::leak(Box::new(library));
  libraries.insert(path.to_owned(), library);
  Ok(library)
}

/// Name of a NUL-terminated symbol, for messages.
pub(crate) fn symbol_name(symbol: &[u8]) -> &str {
  std::str::from_utf8(&symbol[..symbol.len() - 1]).unwrap_or("?")
}

/// # Safety
/// `T` must be the function pointer type the symbol was declared with.
pub(crate) unsafe fn symbol<T: Copy>(library: &'static Library, symbol: &[u8]) -> Option<T> {
  unsafe { library.get::<T>(symbol) }.ok().map(|f| *f)
}

/// # Safety
/// `ptr` must point to `len` readable bytes, or be null.
pub(crate) unsafe fn copy_bytes(ptr: *const u8, len: usize) -> Vec<u8> {
  if ptr.is_null() || len == 0 {
    return Vec::new();
  }
  unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec()
}

/// # Safety
/// See [`copy_bytes`].
pub(crate) unsafe fn copy_string(ptr: *const u8, len: usize) -> String {
  String::from_utf8_lossy(&unsafe { copy_bytes(ptr, len) }).into_owned()
}
