/*
 * Prepends a line to each module and keeps the source map of the previous
 * loader, so the bundle still maps back to the original files.
 * Port of Parcel's plugin-go/examples/prepend-transformer, in plain C.
 *
 * Build: cc -shared -fPIC -O2 -I<sdk>/include -o libprepend_loader.dylib prepend.c
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "rspack_native.h"

typedef struct {
  const RspackLoaderApi *api;
  char *line;
  size_t line_len;
} PrependState;

static void set_error(const RspackLoaderApi *api, RspackLoaderCall call, const char *msg) {
  api->set_error(call, (const uint8_t *)msg, strlen(msg));
}

/* Minimal reader for {"line": "..."}: enough for a PoC, not a JSON parser. */
static char *read_line_option(const uint8_t *json, size_t len, size_t *out_len) {
  const char *key = "\"line\"";
  size_t key_len = strlen(key);
  for (size_t i = 0; i + key_len <= len; i++) {
    if (memcmp(json + i, key, key_len) != 0) continue;
    size_t p = i + key_len;
    while (p < len && (json[p] == ' ' || json[p] == ':' || json[p] == '\n' || json[p] == '\t')) p++;
    if (p >= len || json[p] != '"') return NULL;
    p++;
    char *buf = malloc(len - p + 1);
    size_t n = 0;
    while (p < len && json[p] != '"') {
      if (json[p] == '\\' && p + 1 < len) {
        p++;
        buf[n++] = json[p] == 'n' ? '\n' : (char)json[p];
      } else {
        buf[n++] = (char)json[p];
      }
      p++;
    }
    buf[n] = '\0';
    *out_len = n;
    return buf;
  }
  return NULL;
}

uint32_t rspack_native_loader_abi_version(void) { return RSPACK_NATIVE_LOADER_ABI_VERSION; }

int32_t rspack_native_loader_init(const RspackLoaderApi *api, RspackLoaderCall call,
                                  const uint8_t *options, uintptr_t options_len, void **state) {
  if (api->abi_version != RSPACK_NATIVE_LOADER_ABI_VERSION) {
    set_error(api, call, "prepend-loader-c: unsupported Rspack native loader ABI");
    return RSPACK_LOADER_ERROR;
  }
  PrependState *s = calloc(1, sizeof(PrependState));
  s->api = api;
  s->line = read_line_option(options, options_len, &s->line_len);
  if (!s->line) {
    const char *fallback = "/* Built with an Rspack native loader written in C */";
    s->line = strdup(fallback);
    s->line_len = strlen(fallback);
  }
  *state = s;
  return RSPACK_LOADER_OK;
}

int32_t rspack_native_loader_run(void *state, RspackLoaderCall call) {
  PrependState *s = state;
  const RspackLoaderApi *api = s->api;

  RspackStr content = api->get_content(call);
  size_t out_len = s->line_len + 1 + content.len;
  char *out = malloc(out_len);
  memcpy(out, s->line, s->line_len);
  out[s->line_len] = '\n';
  if (content.len) memcpy(out + s->line_len + 1, content.ptr, content.len);

  /* Everything moved down a line. In VLQ mappings each ';' starts the next
   * generated line, so an empty one in front shifts the rest. */
  RspackStr map = api->get_source_map(call);
  char *shifted = NULL;
  size_t shifted_len = 0;
  if (map.ptr) {
    const char *needle = "\"mappings\":\"";
    size_t needle_len = strlen(needle);
    for (size_t i = 0; i + needle_len <= map.len; i++) {
      if (memcmp(map.ptr + i, needle, needle_len) == 0) {
        size_t at = i + needle_len;
        shifted_len = map.len + 1;
        shifted = malloc(shifted_len);
        memcpy(shifted, map.ptr, at);
        shifted[at] = ';';
        memcpy(shifted + at + 1, map.ptr + at, map.len - at);
        break;
      }
    }
  }

  /* Rspack copies both buffers, so they can be freed right after. */
  api->set_content(call, (const uint8_t *)out, out_len, (const uint8_t *)shifted, shifted_len);
  free(out);
  free(shifted);
  return RSPACK_LOADER_OK;
}

void rspack_native_loader_deinit(void *state) {
  PrependState *s = state;
  free(s->line);
  free(s);
}
