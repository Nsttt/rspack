use napi_derive::napi;

/// Options of `experiments.NativePlugin`.
#[derive(Debug)]
#[napi(object, object_to_js = false)]
pub struct RawNativePluginOptions {
  /// Absolute path of the dynamic library.
  pub path: String,
  /// Plugin options, serialized as JSON.
  pub options: Option<String>,
}
