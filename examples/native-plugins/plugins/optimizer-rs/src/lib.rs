//! Prepends a comment with graph stats to every JS asset, keeping its source
//! map. Port of Parcel's `plugin-rs/examples/custom-optimizer`.

use rspack_native_sdk::{Compilation, Error, Hook, Plugin, PluginSetup, register_plugin, stage};

struct Optimizer {
  fail: bool,
}

impl Plugin for Optimizer {
  fn new(options: &[u8], setup: &mut PluginSetup<'_>) -> Result<Self, Error> {
    let options: serde_json::Value = if options.is_empty() {
      serde_json::Value::Null
    } else {
      serde_json::from_slice(options)?
    };
    setup.tap(Hook::ProcessAssets);
    // Before DEV_TOOLING, so the devtool builds the final map from ours.
    setup.set_process_assets_stage(stage::OPTIMIZE);
    Ok(Optimizer {
      fail: options["fail"].as_bool().unwrap_or(false),
    })
  }

  fn process_assets(&self, compilation: &mut Compilation<'_>) -> Result<(), Error> {
    if self.fail {
      return Err(Error::new("optimizer-rs: asked to fail"));
    }
    let modules = compilation.module_count();
    let chunks = compilation.chunk_count();
    for name in compilation.assets() {
      if !name.ends_with(".js") {
        continue;
      }
      let Some(code) = compilation.asset_source_str(name) else {
        continue;
      };
      let map = compilation.asset_source_map(name);
      let banner = format!(
        "/* optimized by Rust: modules={modules} chunks={chunks} type=js map={} */",
        map.is_some()
      );
      let code = format!("{banner}\n{code}");
      // One more generated line: an empty `;` group shifts the mappings.
      let map = match map {
        Some(map) => {
          let mut map: serde_json::Value = serde_json::from_str(map)?;
          if let Some(mappings) = map["mappings"].as_str() {
            map["mappings"] = format!(";{mappings}").into();
          }
          Some(map.to_string())
        }
        None => None,
      };
      compilation.update_asset(name, code, map.as_deref());
    }
    Ok(())
  }
}

register_plugin!(Optimizer);
