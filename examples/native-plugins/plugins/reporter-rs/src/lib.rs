//! Logs build start, success and failure, counting builds across rebuilds.
//! Port of Parcel's `plugin-rs/examples/custom-reporter`.

use std::{
  io::Write,
  sync::atomic::{AtomicUsize, Ordering},
};

use rspack_native_sdk::{Compilation, Error, Hook, Plugin, PluginSetup, register_plugin};

struct Reporter {
  builds: AtomicUsize,
  /// Appended to instead of stdout when set, e.g. for CI.
  file: Option<String>,
}

impl Reporter {
  fn log(&self, line: &str) -> Result<(), Error> {
    match &self.file {
      Some(file) => {
        let mut file = std::fs::OpenOptions::new()
          .create(true)
          .append(true)
          .open(file)?;
        writeln!(file, "{line}")?;
      }
      None => println!("{line}"),
    }
    Ok(())
  }
}

impl Plugin for Reporter {
  fn new(options: &[u8], setup: &mut PluginSetup<'_>) -> Result<Self, Error> {
    let options: serde_json::Value = if options.is_empty() {
      serde_json::Value::Null
    } else {
      serde_json::from_slice(options)?
    };
    setup.tap(Hook::BuildStart);
    setup.tap(Hook::Done);
    Ok(Reporter {
      builds: AtomicUsize::new(0),
      file: options["file"].as_str().map(ToOwned::to_owned),
    })
  }

  fn build_start(&self, _compilation: &mut Compilation<'_>) -> Result<(), Error> {
    let build = self.builds.fetch_add(1, Ordering::Relaxed) + 1;
    self.log(&format!("build {build} starting"))
  }

  fn done(&self, compilation: &mut Compilation<'_>) -> Result<(), Error> {
    let build = self.builds.load(Ordering::Relaxed);
    let errors = compilation.errors();
    if errors.is_empty() {
      self.log(&format!(
        "build {build} succeeded: {} chunks, {} assets, {} modules, {} warnings",
        compilation.chunk_count(),
        compilation.assets().len(),
        compilation.module_count(),
        compilation.warning_count(),
      ))
    } else {
      let mut summary = format!("build {build} failed with {} errors:", errors.len());
      for error in errors {
        summary += &format!("\n  - {}", error.lines().next().unwrap_or_default());
      }
      self.log(&summary)
    }
  }
}

register_plugin!(Reporter);
