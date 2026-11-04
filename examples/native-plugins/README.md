# Native extensions for Rspack (proof of concept)

Rspack extensions compiled to dynamic libraries and loaded at runtime, modeled
on [Parcel 3 native plugins](https://v3.parceljs.org/plugin-system/native-plugins/).
They never link against Rspack: they get a versioned table of host functions,
so they work across Rust versions and with any language that speaks the C ABI.

```js
const { NativePlugin } = rspack.experiments;

module.exports = {
  module: {
    rules: [
      {
        test: /\.txt$/,
        type: 'javascript/auto',
        // Tier 1: native loader
        use: [
          {
            loader: 'native:./libtxt_loader_rs.dylib',
            options: { prefix: '> ' },
          },
        ],
      },
    ],
  },
  plugins: [
    // Tier 2: resolver hook
    new NativePlugin({ path: './libresolver_c.dylib' }),
    // Tier 3: compilation hooks
    new NativePlugin({ path: './liboptimizer_rs.dylib' }),
  ],
};
```

| Piece                      | Where                                                                                                        |
| -------------------------- | ------------------------------------------------------------------------------------------------------------ |
| C ABI                      | [`crates/rspack_native_sdk/include/rspack_native.h`](../../crates/rspack_native_sdk/include/rspack_native.h) |
| Rust SDK (no dependencies) | `crates/rspack_native_sdk`: `Loader` + `register_loader!`, `Plugin` + `register_plugin!`                     |
| Host                       | `crates/rspack_plugin_native`: `NativeLoaderPlugin` (`native:` loaders), `NativePlugin`                      |
| JS                         | `rspack.experiments.NativePlugin`, `native:` prefix in `adapterRuleUse.ts`                                   |

## What a native extension can do

| Tier | Hook                                                                  | API                                                                                                                                                                                                                              |
| ---- | --------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1    | loader `run`                                                          | content, source map, resource, add dependencies, warnings, errors                                                                                                                                                                |
| 2    | `before_resolve` (normalModuleFactory.beforeResolve)                  | read request / context / issuer / dependency type, rewrite the request, ignore the dependency                                                                                                                                    |
| 3    | `build_start` (thisCompilation), `process_assets` (any stage), `done` | list / read / update (with source map) / emit / rename / delete assets; read the module graph (identifier, resource, size, dependencies) and chunk graph (name, id, initial, files, modules, entry modules); errors and warnings |

Loaders and `before_resolve` run on many threads at once; other plugin hooks run one at a time.

## Examples

Ported from Parcel's examples where one exists:

| Example                    | Tier | Language | Parcel original                                            |
| -------------------------- | ---- | -------- | ---------------------------------------------------------- |
| `loaders/txt-loader-rs`    | 1    | Rust     | `txt-transformer`                                          |
| `loaders/prepend-loader-c` | 1    | C        | `prepend-transformer`                                      |
| `plugins/resolver-c`       | 2    | C        | `custom-resolver`                                          |
| `plugins/optimizer-rs`     | 3    | Rust     | `custom-optimizer`                                         |
| `plugins/namer-rs`         | 3    | Rust     | `custom-namer` (as an asset rename)                        |
| `plugins/reporter-rs`      | 3    | Rust     | `custom-reporter`                                          |
| `plugins/graph-report-rs`  | 3    | Rust     | (Rspack-specific: dumps module and chunk graphs)           |
| `plugins/manifest-c`       | 3    | C        | (reads the chunk graph; updates, emits and deletes assets) |
| `go/txt-loader-go`         | 1    | Go       | Go `txt-transformer`                                       |
| `go/resolver-go`           | 2    | Go       | Go `custom-resolver`                                       |
| `go/optimizer-go`          | 3    | Go       | Go `custom-optimizer`                                      |

## Other languages

- **C**: include `rspack_native.h` and build with `cc -shared -fPIC`.
- **Go**: `go/rspack` is a small SDK (cgo). Go cannot call C function
  pointers, so `bridge.h` wraps each host function in a static inline C
  function; cgo declares the `//export` entry points itself, so the bridge
  defines `RSPACK_NATIVE_NO_ENTRY_POINT_PROTOTYPES`. Build with
  `go build -buildmode=c-shared`. Each library carries its own Go runtime
  (~2.7 MB); several Go libraries load into one Rspack process.

## Run

```sh
pnpm run build:cli:dev            # binding + JS
node examples/native-plugins/run.mjs
```

`run.mjs` builds every extension, then checks behavior (chaining with JS loaders
and `builtin:swc-loader`, source maps through loaders and asset updates,
resolver rewrites and ignores, renamed entries still loading async chunks, graph
contents, reporter state across rebuilds), the persistent cache, and failures
(bad options, panics, ABI mismatches, missing libraries, missing hook exports).
It also times the same work done natively and in JS.
