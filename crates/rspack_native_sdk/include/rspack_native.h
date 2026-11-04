/*
 * rspack_native.h: C ABI for Rspack native loaders and plugins (proof of concept).
 *
 * Native extensions are dynamic libraries (.dylib / .so / .dll) that Rspack
 * loads at runtime:
 *
 *   - loaders, for rules using `loader: "native:<request>"`
 *   - plugins, added with `new rspack.experiments.NativePlugin({ path })`
 *
 * A library never links against Rspack: every call into Rspack goes through
 * the function table it receives in its init entry point.
 *
 * Memory: everything Rspack hands out (RspackStr) is borrowed and valid only
 * until the entry point that received it returns. Everything the library
 * hands to Rspack is copied before the function returns, so the library keeps
 * ownership of its own buffers.
 *
 * Threads: loaders and the before_resolve hook are called from many threads at
 * once, with the same state pointer, so state must be thread safe. The other
 * plugin hooks are called one at a time.
 */
#ifndef RSPACK_NATIVE_H
#define RSPACK_NATIVE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ======================================================================== */
/* Shared                                                                    */
/* ======================================================================== */

/* Borrowed bytes. `ptr` is NULL when the value is absent. Not NUL-terminated. */
typedef struct RspackStr {
  const uint8_t *ptr;
  uintptr_t len;
} RspackStr;

typedef enum RspackDependencyKind {
  RSPACK_DEPENDENCY_FILE = 0,
  RSPACK_DEPENDENCY_CONTEXT = 1,
  RSPACK_DEPENDENCY_MISSING = 2,
  RSPACK_DEPENDENCY_BUILD = 3,
} RspackDependencyKind;

typedef enum RspackSeverity {
  RSPACK_SEVERITY_ERROR = 0,
  RSPACK_SEVERITY_WARNING = 1,
} RspackSeverity;

/* ======================================================================== */
/* Loaders                                                                   */
/* ======================================================================== */

/* Bumped on any incompatible change. Rspack rejects a loader built against a
 * different version, so it has to be rebuilt. */
#define RSPACK_NATIVE_LOADER_ABI_VERSION 1

/* Return values of the loader entry points. */
#define RSPACK_LOADER_OK 0
#define RSPACK_LOADER_ERROR 1

/* Opaque handle to the current call. Valid only until the entry point that
 * received it returns: never store it. */
typedef uint64_t RspackLoaderCall;

typedef struct RspackLoaderApi {
  /* sizeof(RspackLoaderApi) as Rspack was built. Functions are only ever
   * appended, so a loader may check `size` before using newer ones. */
  uintptr_t size;
  uint32_t abi_version;
  uint32_t reserved;

  /* Inputs of the current module. Only valid inside rspack_native_loader_run(). */
  RspackStr (*get_content)(RspackLoaderCall call);
  /* Source map JSON from the previous loader, if any. */
  RspackStr (*get_source_map)(RspackLoaderCall call);
  /* Full resource: path + query + fragment. */
  RspackStr (*get_resource)(RspackLoaderCall call);
  RspackStr (*get_resource_path)(RspackLoaderCall call);
  RspackStr (*get_resource_query)(RspackLoaderCall call);

  /* Replace the module content and, when `map_len` > 0, its source map JSON.
   * Both are copied. Not calling it passes the input through unchanged. */
  void (*set_content)(RspackLoaderCall call, const uint8_t *data, uintptr_t len,
                      const uint8_t *map, uintptr_t map_len);

  /* Rebuild the module when this path changes (or appears, for MISSING). */
  void (*add_dependency)(RspackLoaderCall call, RspackDependencyKind kind,
                         const uint8_t *path, uintptr_t len);

  /* Report a warning or a non-fatal error for this module. */
  void (*emit_diagnostic)(RspackLoaderCall call, RspackSeverity severity,
                          const uint8_t *message, uintptr_t len);

  /* Message for the failure an entry point returns RSPACK_LOADER_ERROR with. */
  void (*set_error)(RspackLoaderCall call, const uint8_t *message, uintptr_t len);
} RspackLoaderApi;

/* Entry point prototypes. Define RSPACK_NATIVE_NO_ENTRY_POINT_PROTOTYPES when
 * the toolchain declares them itself, as cgo does for //export functions. */
#ifndef RSPACK_NATIVE_NO_ENTRY_POINT_PROTOTYPES

/* Required. Must return RSPACK_NATIVE_LOADER_ABI_VERSION. */
uint32_t rspack_native_loader_abi_version(void);

/* Required. Called once per distinct (loader, options) pair. `options` is the
 * rule's `options` as UTF-8 JSON, or empty. Store whatever the loader needs
 * in `*state`. `api` stays valid for the lifetime of the process. */
int32_t rspack_native_loader_init(const RspackLoaderApi *api, RspackLoaderCall call,
                                  const uint8_t *options, uintptr_t options_len,
                                  void **state);

/* Required. Transforms one module. */
int32_t rspack_native_loader_run(void *state, RspackLoaderCall call);

/* Optional. Frees the state. */
void rspack_native_loader_deinit(void *state);

#endif /* RSPACK_NATIVE_NO_ENTRY_POINT_PROTOTYPES */

/* ======================================================================== */
/* Plugins                                                                   */
/* ======================================================================== */

#define RSPACK_NATIVE_PLUGIN_ABI_VERSION 1

/* Return values of the plugin entry points. */
#define RSPACK_PLUGIN_OK 0
#define RSPACK_PLUGIN_ERROR 1
/* before_resolve only: drop the dependency, like webpack's IgnorePlugin. */
#define RSPACK_PLUGIN_IGNORE 2

typedef uint64_t RspackPluginCall;

/* Hooks a plugin asks for with `tap()` during init. Rspack only calls the
 * entry points of hooks that were tapped. */
typedef enum RspackHook {
  /* rspack_native_plugin_before_resolve: every dependency, before resolution. */
  RSPACK_HOOK_BEFORE_RESOLVE = 0,
  /* rspack_native_plugin_build_start: a compilation starts. */
  RSPACK_HOOK_BUILD_START = 1,
  /* rspack_native_plugin_process_assets: at the stage set with
   * `set_process_assets_stage` (default RSPACK_STAGE_OPTIMIZE). */
  RSPACK_HOOK_PROCESS_ASSETS = 2,
  /* rspack_native_plugin_done: the compilation finished, with or without errors. */
  RSPACK_HOOK_DONE = 3,
} RspackHook;

/* compilation.hooks.processAssets stages, as in webpack. */
#define RSPACK_STAGE_ADDITIONAL (-2000)
#define RSPACK_STAGE_PRE_PROCESS (-1000)
#define RSPACK_STAGE_DERIVED (-200)
#define RSPACK_STAGE_ADDITIONS (-100)
#define RSPACK_STAGE_OPTIMIZE 100
#define RSPACK_STAGE_OPTIMIZE_COUNT 200
#define RSPACK_STAGE_OPTIMIZE_COMPATIBILITY 300
#define RSPACK_STAGE_OPTIMIZE_SIZE 400
#define RSPACK_STAGE_DEV_TOOLING 500
#define RSPACK_STAGE_OPTIMIZE_INLINE 700
#define RSPACK_STAGE_SUMMARIZE 1000
#define RSPACK_STAGE_OPTIMIZE_HASH 2500
#define RSPACK_STAGE_OPTIMIZE_TRANSFER 3000
#define RSPACK_STAGE_ANALYSE 4000
#define RSPACK_STAGE_REPORT 5000

/* "No such module/chunk" for functions returning an index. */
#define RSPACK_NO_INDEX ((intptr_t)-1)

typedef struct RspackPluginApi {
  uintptr_t size;
  uint32_t abi_version;
  uint32_t reserved;

  /* ---- init only ------------------------------------------------------- */
  void (*tap)(RspackPluginCall call, RspackHook hook);
  void (*set_process_assets_stage)(RspackPluginCall call, int32_t stage);

  /* ---- every entry point ---------------------------------------------- */
  void (*set_error)(RspackPluginCall call, const uint8_t *message, uintptr_t len);
  /* Adds a warning or error to the compilation (or to the module being
   * resolved, in before_resolve). */
  void (*emit_diagnostic)(RspackPluginCall call, RspackSeverity severity,
                          const uint8_t *message, uintptr_t len);

  /* ---- before_resolve (Tier 2) ---------------------------------------- */
  /* The request as written, e.g. "./foo" or "custom:greeting". */
  RspackStr (*resolve_get_request)(RspackPluginCall call);
  /* Directory the request is resolved from. */
  RspackStr (*resolve_get_context)(RspackPluginCall call);
  /* Resource of the module containing the request, if any. */
  RspackStr (*resolve_get_issuer)(RspackPluginCall call);
  /* e.g. "esm import", "cjs require", "dynamic import". */
  RspackStr (*resolve_get_dependency_type)(RspackPluginCall call);
  /* Replace the request before Rspack resolves it. */
  void (*resolve_set_request)(RspackPluginCall call, const uint8_t *request, uintptr_t len);

  /* ---- compilation (build_start, process_assets, done) ---------------- */
  /* Assets. Indices are valid until the list changes; names stay valid. */
  uintptr_t (*asset_count)(RspackPluginCall call);
  RspackStr (*asset_name)(RspackPluginCall call, uintptr_t index);
  /* Content of an asset, NULL if there is none with that name. */
  RspackStr (*asset_source)(RspackPluginCall call, const uint8_t *name, uintptr_t len);
  /* Source map JSON of an asset, NULL if it has none. */
  RspackStr (*asset_source_map)(RspackPluginCall call, const uint8_t *name, uintptr_t len);
  /* Mutations: process_assets only. Return false when not allowed or the
   * asset does not exist. `map_len` 0 means no source map. */
  bool (*asset_update)(RspackPluginCall call, const uint8_t *name, uintptr_t name_len,
                       const uint8_t *data, uintptr_t len, const uint8_t *map,
                       uintptr_t map_len);
  bool (*asset_emit)(RspackPluginCall call, const uint8_t *name, uintptr_t name_len,
                     const uint8_t *data, uintptr_t len);
  bool (*asset_rename)(RspackPluginCall call, const uint8_t *name, uintptr_t name_len,
                       const uint8_t *new_name, uintptr_t new_name_len);
  bool (*asset_delete)(RspackPluginCall call, const uint8_t *name, uintptr_t name_len);

  /* Module graph, read only. Modules are indexed 0..module_count. */
  uintptr_t (*module_count)(RspackPluginCall call);
  RspackStr (*module_identifier)(RspackPluginCall call, uintptr_t module);
  /* Resource path for normal modules, NULL otherwise. */
  RspackStr (*module_resource)(RspackPluginCall call, uintptr_t module);
  double (*module_size)(RspackPluginCall call, uintptr_t module);
  /* Modules this module depends on (outgoing connections). */
  uintptr_t (*module_dependency_count)(RspackPluginCall call, uintptr_t module);
  intptr_t (*module_dependency)(RspackPluginCall call, uintptr_t module, uintptr_t index);

  /* Chunk graph, read only. Chunks are indexed 0..chunk_count. */
  uintptr_t (*chunk_count)(RspackPluginCall call);
  RspackStr (*chunk_name)(RspackPluginCall call, uintptr_t chunk);
  RspackStr (*chunk_id)(RspackPluginCall call, uintptr_t chunk);
  bool (*chunk_is_initial)(RspackPluginCall call, uintptr_t chunk);
  uintptr_t (*chunk_file_count)(RspackPluginCall call, uintptr_t chunk);
  RspackStr (*chunk_file)(RspackPluginCall call, uintptr_t chunk, uintptr_t index);
  uintptr_t (*chunk_module_count)(RspackPluginCall call, uintptr_t chunk);
  intptr_t (*chunk_module)(RspackPluginCall call, uintptr_t chunk, uintptr_t index);
  uintptr_t (*chunk_entry_module_count)(RspackPluginCall call, uintptr_t chunk);
  intptr_t (*chunk_entry_module)(RspackPluginCall call, uintptr_t chunk, uintptr_t index);

  /* Diagnostics collected so far. */
  uintptr_t (*error_count)(RspackPluginCall call);
  RspackStr (*error_message)(RspackPluginCall call, uintptr_t index);
  uintptr_t (*warning_count)(RspackPluginCall call);
} RspackPluginApi;

#ifndef RSPACK_NATIVE_NO_ENTRY_POINT_PROTOTYPES

/* Required. Must return RSPACK_NATIVE_PLUGIN_ABI_VERSION. */
uint32_t rspack_native_plugin_abi_version(void);

/* Required. Called once per plugin instance. `options` is UTF-8 JSON or empty.
 * Call api->tap() for every hook the plugin implements. */
int32_t rspack_native_plugin_init(const RspackPluginApi *api, RspackPluginCall call,
                                  const uint8_t *options, uintptr_t options_len,
                                  void **state);

/* Optional, one per hook. */
int32_t rspack_native_plugin_before_resolve(void *state, RspackPluginCall call);
int32_t rspack_native_plugin_build_start(void *state, RspackPluginCall call);
int32_t rspack_native_plugin_process_assets(void *state, RspackPluginCall call);
int32_t rspack_native_plugin_done(void *state, RspackPluginCall call);

/* Optional. Frees the state. */
void rspack_native_plugin_deinit(void *state);

#endif /* RSPACK_NATIVE_NO_ENTRY_POINT_PROTOTYPES */

#ifdef __cplusplus
}
#endif

#endif /* RSPACK_NATIVE_H */
