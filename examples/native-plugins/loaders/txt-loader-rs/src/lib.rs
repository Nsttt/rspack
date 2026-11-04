//! Turns text files into ES modules that default-export their content.
//! Port of Parcel's `plugin-rs/examples/txt-transformer`.

use rspack_native_sdk::{DependencyKind, Error, Loader, LoaderContext, register_loader};

struct TxtLoader {
  prefix: String,
}

impl Loader for TxtLoader {
  fn new(options: &[u8]) -> Result<Self, Error> {
    if options.is_empty() {
      return Ok(TxtLoader {
        prefix: String::new(),
      });
    }
    let options: serde_json::Value = serde_json::from_slice(options)?;
    let prefix = match options.get("prefix") {
      None => String::new(),
      Some(serde_json::Value::String(prefix)) => prefix.clone(),
      Some(other) => {
        return Err(Error::new(format!(
          "txt-loader: `prefix` must be a string, got {other}"
        )));
      }
    };
    Ok(TxtLoader { prefix })
  }

  fn run(&self, ctx: &mut LoaderContext<'_>) -> Result<(), Error> {
    let content = ctx.content_str()?;
    if content.trim() == "PANIC_TRANSFORM" {
      panic!("example transform panic");
    }
    if content.trim().is_empty() {
      ctx.emit_warning(&format!("{} is empty", ctx.resource()));
    }
    // Watch a sibling `.meta` file, to show dependencies flow back to Rspack.
    if let Some(path) = ctx.resource_path() {
      let meta = format!("{path}.meta");
      ctx.add_dependency(DependencyKind::Missing, &meta);
    }
    let literal = serde_json::to_string(&format!("{}{}", self.prefix, content))?;
    ctx.set_content(format!("export default {literal};\n"));
    Ok(())
  }
}

register_loader!(TxtLoader);
