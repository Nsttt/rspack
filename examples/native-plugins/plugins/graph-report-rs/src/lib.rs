//! Emits `graph.json`: every module with its size and dependencies, and every
//! chunk with its files and modules. Shows read access to the module and chunk
//! graphs from a native plugin.

use rspack_native_sdk::{Compilation, Error, Hook, Plugin, PluginSetup, register_plugin, stage};
use serde_json::json;

struct GraphReport {
  filename: String,
}

impl Plugin for GraphReport {
  fn new(options: &[u8], setup: &mut PluginSetup<'_>) -> Result<Self, Error> {
    let options: serde_json::Value = if options.is_empty() {
      serde_json::Value::Null
    } else {
      serde_json::from_slice(options)?
    };
    setup.tap(Hook::ProcessAssets);
    setup.set_process_assets_stage(stage::REPORT);
    Ok(GraphReport {
      filename: options["filename"]
        .as_str()
        .unwrap_or("graph.json")
        .to_owned(),
    })
  }

  fn process_assets(&self, compilation: &mut Compilation<'_>) -> Result<(), Error> {
    let modules: Vec<_> = compilation
      .modules()
      .map(|m| {
        json!({
          "identifier": m.identifier(),
          "resource": m.resource(),
          "size": m.size(),
          "dependencies": m.dependencies().iter().map(|d| d.index()).collect::<Vec<_>>(),
        })
      })
      .collect();
    let chunks: Vec<_> = compilation
      .chunks()
      .map(|c| {
        json!({
          "id": c.id(),
          "name": c.name(),
          "initial": c.is_initial(),
          "files": c.files(),
          "modules": c.modules().iter().map(|m| m.index()).collect::<Vec<_>>(),
          "entryModules": c.entry_modules().iter().map(|m| m.index()).collect::<Vec<_>>(),
        })
      })
      .collect();
    let report = serde_json::to_string_pretty(&json!({ "modules": modules, "chunks": chunks }))?;
    compilation.emit_asset(&self.filename, report);
    Ok(())
  }
}

register_plugin!(GraphReport);
