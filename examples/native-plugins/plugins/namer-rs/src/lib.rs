//! Renames the JS file of each entry chunk after its entry module:
//! `src/index.js` → `rust-index.js`. Port of Parcel's
//! `plugin-rs/examples/custom-namer`, done as an asset rename because Rspack
//! names files through `output.filename` rather than namer plugins.

use std::path::Path;

use rspack_native_sdk::{Compilation, Error, Hook, Plugin, PluginSetup, register_plugin, stage};

struct Namer {
  panic: bool,
}

impl Plugin for Namer {
  fn new(options: &[u8], setup: &mut PluginSetup<'_>) -> Result<Self, Error> {
    let options: serde_json::Value = if options.is_empty() {
      serde_json::Value::Null
    } else {
      serde_json::from_slice(options)?
    };
    setup.tap(Hook::ProcessAssets);
    setup.set_process_assets_stage(stage::OPTIMIZE_TRANSFER);
    Ok(Namer {
      panic: options["panic"].as_bool().unwrap_or(false),
    })
  }

  fn process_assets(&self, compilation: &mut Compilation<'_>) -> Result<(), Error> {
    if self.panic {
      panic!("namer-rs: asked to panic");
    }
    // Collect first: renaming changes the chunk graph snapshot.
    let mut renames = Vec::new();
    for chunk in compilation.chunks() {
      if !chunk.is_initial() {
        continue;
      }
      let Some(entry) = chunk.entry_modules().into_iter().next() else {
        continue;
      };
      let stem = entry
        .resource()
        .and_then(|r| Path::new(r.split('?').next().unwrap_or(r)).file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("bundle");
      for file in chunk.files() {
        if file.ends_with(".js") {
          renames.push((file.to_owned(), format!("rust-{stem}.js")));
        }
      }
    }
    for (from, to) in renames {
      if !compilation.rename_asset(&from, &to) {
        compilation.emit_warning(&format!("namer-rs: could not rename {from}"));
      }
    }
    Ok(())
  }
}

register_plugin!(Namer);
