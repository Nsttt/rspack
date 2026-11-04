/*
 * Tier 3 in plain C: reads the chunk graph, appends a footer to every JS file
 * of each chunk, emits `manifest.json`, and optionally deletes an asset
 * (`{"delete": "graph.json"}`).
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "rspack_native.h"

typedef struct {
  const RspackPluginApi *api;
  char *delete_name; /* NULL when unset */
} ManifestState;

/* ---- tiny growable buffer ------------------------------------------------ */

typedef struct {
  char *data;
  size_t len, cap;
} Buf;

static void buf_put(Buf *b, const void *data, size_t len) {
  if (b->len + len + 1 > b->cap) {
    b->cap = (b->len + len + 1) * 2;
    b->data = realloc(b->data, b->cap);
  }
  memcpy(b->data + b->len, data, len);
  b->len += len;
  b->data[b->len] = '\0';
}
static void buf_str(Buf *b, const char *s) { buf_put(b, s, strlen(s)); }
static void buf_json_str(Buf *b, RspackStr s) {
  if (!s.ptr) {
    buf_str(b, "null");
    return;
  }
  buf_str(b, "\"");
  for (size_t i = 0; i < s.len; i++) {
    char c = (char)s.ptr[i];
    if (c == '"' || c == '\\') buf_put(b, "\\", 1);
    buf_put(b, &c, 1);
  }
  buf_str(b, "\"");
}

static bool ends_with(RspackStr s, const char *suffix) {
  size_t n = strlen(suffix);
  return s.ptr && s.len >= n && memcmp(s.ptr + s.len - n, suffix, n) == 0;
}

/* ---- entry points --------------------------------------------------------- */

uint32_t rspack_native_plugin_abi_version(void) { return RSPACK_NATIVE_PLUGIN_ABI_VERSION; }

int32_t rspack_native_plugin_init(const RspackPluginApi *api, RspackPluginCall call,
                                  const uint8_t *options, uintptr_t options_len, void **state) {
  ManifestState *s = calloc(1, sizeof(ManifestState));
  s->api = api;
  /* Minimal reader for {"delete": "..."}. */
  const char *key = "\"delete\"";
  for (size_t i = 0; options && i + strlen(key) < options_len; i++) {
    if (memcmp(options + i, key, strlen(key)) != 0) continue;
    const uint8_t *p = memchr(options + i + strlen(key), '"', options_len - i - strlen(key));
    if (!p) break;
    const uint8_t *end = memchr(p + 1, '"', options_len - (size_t)(p + 1 - options));
    if (!end) break;
    s->delete_name = strndup((const char *)p + 1, (size_t)(end - p - 1));
    break;
  }
  api->tap(call, RSPACK_HOOK_PROCESS_ASSETS);
  api->set_process_assets_stage(call, RSPACK_STAGE_REPORT);
  *state = s;
  return RSPACK_PLUGIN_OK;
}

int32_t rspack_native_plugin_process_assets(void *state, RspackPluginCall call) {
  ManifestState *s = state;
  const RspackPluginApi *api = s->api;
  Buf manifest = {0};
  buf_str(&manifest, "{\"chunks\":[");

  uintptr_t chunks = api->chunk_count(call);
  for (uintptr_t c = 0; c < chunks; c++) {
    RspackStr name = api->chunk_name(call, c);
    uintptr_t modules = api->chunk_module_count(call, c);
    RspackStr entry = {0};
    if (api->chunk_entry_module_count(call, c) > 0) {
      intptr_t m = api->chunk_entry_module(call, c, 0);
      if (m != RSPACK_NO_INDEX) entry = api->module_resource(call, (uintptr_t)m);
    }

    if (c > 0) buf_str(&manifest, ",");
    buf_str(&manifest, "{\"name\":");
    buf_json_str(&manifest, name);
    buf_str(&manifest, api->chunk_is_initial(call, c) ? ",\"initial\":true" : ",\"initial\":false");
    char count[64];
    snprintf(count, sizeof count, ",\"modules\":%lu,\"entry\":", (unsigned long)modules);
    buf_str(&manifest, count);
    buf_json_str(&manifest, entry);
    buf_str(&manifest, ",\"files\":[");

    uintptr_t files = api->chunk_file_count(call, c);
    for (uintptr_t f = 0; f < files; f++) {
      RspackStr file = api->chunk_file(call, c, f);
      if (f > 0) buf_str(&manifest, ",");
      buf_json_str(&manifest, file);
      if (!ends_with(file, ".js")) continue;

      /* Footer: read the asset, append, write it back. */
      RspackStr code = api->asset_source(call, file.ptr, file.len);
      if (!code.ptr) continue;
      Buf out = {0};
      buf_put(&out, code.ptr, code.len);
      char footer[160];
      snprintf(footer, sizeof footer, "\n/* chunk %.*s: %lu modules, footer added by C */\n",
               name.ptr ? (int)name.len : 4, name.ptr ? (const char *)name.ptr : "anon",
               (unsigned long)modules);
      buf_str(&out, footer);
      if (!api->asset_update(call, file.ptr, file.len, (const uint8_t *)out.data, out.len, NULL, 0)) {
        const char *msg = "manifest-c: could not update a JS asset";
        api->emit_diagnostic(call, RSPACK_SEVERITY_WARNING, (const uint8_t *)msg, strlen(msg));
      }
      free(out.data);
    }
    buf_str(&manifest, "]}");
  }
  buf_str(&manifest, "]}\n");

  const char *manifest_name = "manifest.json";
  api->asset_emit(call, (const uint8_t *)manifest_name, strlen(manifest_name),
                  (const uint8_t *)manifest.data, manifest.len);
  free(manifest.data);

  if (s->delete_name &&
      !api->asset_delete(call, (const uint8_t *)s->delete_name, strlen(s->delete_name))) {
    char msg[256];
    snprintf(msg, sizeof msg, "manifest-c: no asset named %s to delete", s->delete_name);
    api->emit_diagnostic(call, RSPACK_SEVERITY_WARNING, (const uint8_t *)msg, strlen(msg));
  }
  return RSPACK_PLUGIN_OK;
}

void rspack_native_plugin_deinit(void *state) {
  ManifestState *s = state;
  free(s->delete_name);
  free(s);
}
