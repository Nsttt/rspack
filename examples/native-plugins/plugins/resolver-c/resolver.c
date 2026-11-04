/*
 * Resolves `custom:<name>` to `<name>.js` next to the importing module, and
 * drops `ignore:<anything>` dependencies.
 * Port of Parcel's plugin-rs/examples/custom-resolver, in plain C.
 *
 * Rspack calls before_resolve from many threads at once; the state is only
 * read after init, so no locking is needed.
 */
#include <stdlib.h>
#include <string.h>

#include "rspack_native.h"

typedef struct {
  const RspackPluginApi *api;
  char *prefix;
  size_t prefix_len;
} ResolverState;

static void set_error(const RspackPluginApi *api, RspackPluginCall call, const char *msg) {
  api->set_error(call, (const uint8_t *)msg, strlen(msg));
}

static bool starts_with(RspackStr s, const char *prefix, size_t len) {
  return s.ptr && s.len >= len && memcmp(s.ptr, prefix, len) == 0;
}

/* Minimal reader for {"prefix": "..."}: enough for a PoC, not a JSON parser.
 * Returns NULL when the key is absent. */
static char *read_string_option(const uint8_t *json, size_t len, const char *key, size_t *out) {
  size_t key_len = strlen(key);
  for (size_t i = 0; i + key_len + 2 <= len; i++) {
    if (json[i] != '"' || memcmp(json + i + 1, key, key_len) != 0 || json[i + 1 + key_len] != '"')
      continue;
    size_t p = i + key_len + 2;
    while (p < len && (json[p] == ' ' || json[p] == ':' || json[p] == '\n')) p++;
    if (p >= len || json[p] != '"') return NULL;
    size_t start = ++p;
    while (p < len && json[p] != '"') p++;
    char *value = malloc(p - start + 1);
    memcpy(value, json + start, p - start);
    value[p - start] = '\0';
    *out = p - start;
    return value;
  }
  return NULL;
}

uint32_t rspack_native_plugin_abi_version(void) { return RSPACK_NATIVE_PLUGIN_ABI_VERSION; }

int32_t rspack_native_plugin_init(const RspackPluginApi *api, RspackPluginCall call,
                                  const uint8_t *options, uintptr_t options_len, void **state) {
  if (api->abi_version != RSPACK_NATIVE_PLUGIN_ABI_VERSION) {
    set_error(api, call, "resolver-c: unsupported Rspack native plugin ABI");
    return RSPACK_PLUGIN_ERROR;
  }
  ResolverState *s = calloc(1, sizeof(ResolverState));
  s->api = api;
  s->prefix = read_string_option(options, options_len, "prefix", &s->prefix_len);
  if (!s->prefix) {
    s->prefix = strdup("custom:");
    s->prefix_len = strlen(s->prefix);
  }
  if (s->prefix_len == 0) {
    free(s->prefix);
    free(s);
    set_error(api, call, "resolver-c: `prefix` must not be empty");
    return RSPACK_PLUGIN_ERROR;
  }
  api->tap(call, RSPACK_HOOK_BEFORE_RESOLVE);
  *state = s;
  return RSPACK_PLUGIN_OK;
}

int32_t rspack_native_plugin_before_resolve(void *state, RspackPluginCall call) {
  ResolverState *s = state;
  const RspackPluginApi *api = s->api;
  RspackStr request = api->resolve_get_request(call);

  if (starts_with(request, "ignore:", 7)) return RSPACK_PLUGIN_IGNORE;
  if (!starts_with(request, s->prefix, s->prefix_len)) return RSPACK_PLUGIN_OK;

  /* <context>/<name>.js */
  RspackStr context = api->resolve_get_context(call);
  size_t name_len = request.len - s->prefix_len;
  size_t len = context.len + 1 + name_len + 3;
  char *path = malloc(len);
  memcpy(path, context.ptr, context.len);
  path[context.len] = '/';
  memcpy(path + context.len + 1, request.ptr + s->prefix_len, name_len);
  memcpy(path + context.len + 1 + name_len, ".js", 3);
  api->resolve_set_request(call, (const uint8_t *)path, len);
  free(path);
  return RSPACK_PLUGIN_OK;
}

void rspack_native_plugin_deinit(void *state) {
  ResolverState *s = state;
  free(s->prefix);
  free(s);
}
