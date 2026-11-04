// Go cannot call C function pointers, so every host function is wrapped in a
// static inline C function that cgo can call.
#ifndef RSPACK_GO_BRIDGE_H
#define RSPACK_GO_BRIDGE_H

// cgo declares the //export entry points itself.
#define RSPACK_NATIVE_NO_ENTRY_POINT_PROTOTYPES
#include "rspack_native.h"

extern const RspackLoaderApi *rspack_go_loader_api;
extern const RspackPluginApi *rspack_go_plugin_api;

#define L rspack_go_loader_api
#define P rspack_go_plugin_api

// ---- loader ----
static inline RspackStr rsg_l_content(RspackLoaderCall c) { return L->get_content(c); }
static inline RspackStr rsg_l_source_map(RspackLoaderCall c) { return L->get_source_map(c); }
static inline RspackStr rsg_l_resource(RspackLoaderCall c) { return L->get_resource(c); }
static inline RspackStr rsg_l_resource_path(RspackLoaderCall c) { return L->get_resource_path(c); }
static inline RspackStr rsg_l_resource_query(RspackLoaderCall c) { return L->get_resource_query(c); }
static inline void rsg_l_set_content(RspackLoaderCall c, const uint8_t *d, uintptr_t n, const uint8_t *m, uintptr_t mn) { L->set_content(c, d, n, m, mn); }
static inline void rsg_l_add_dependency(RspackLoaderCall c, uint32_t k, const uint8_t *p, uintptr_t n) { L->add_dependency(c, (RspackDependencyKind)k, p, n); }
static inline void rsg_l_emit(RspackLoaderCall c, uint32_t s, const uint8_t *m, uintptr_t n) { L->emit_diagnostic(c, (RspackSeverity)s, m, n); }
static inline void rsg_l_set_error(const RspackLoaderApi *api, RspackLoaderCall c, const uint8_t *m, uintptr_t n) { api->set_error(c, m, n); }

// ---- plugin ----
static inline void rsg_p_tap(RspackPluginCall c, uint32_t h) { P->tap(c, (RspackHook)h); }
static inline void rsg_p_set_stage(RspackPluginCall c, int32_t s) { P->set_process_assets_stage(c, s); }
static inline void rsg_p_set_error(const RspackPluginApi *api, RspackPluginCall c, const uint8_t *m, uintptr_t n) { api->set_error(c, m, n); }
static inline void rsg_p_emit(RspackPluginCall c, uint32_t s, const uint8_t *m, uintptr_t n) { P->emit_diagnostic(c, (RspackSeverity)s, m, n); }
static inline RspackStr rsg_p_request(RspackPluginCall c) { return P->resolve_get_request(c); }
static inline RspackStr rsg_p_context(RspackPluginCall c) { return P->resolve_get_context(c); }
static inline RspackStr rsg_p_issuer(RspackPluginCall c) { return P->resolve_get_issuer(c); }
static inline RspackStr rsg_p_dependency_type(RspackPluginCall c) { return P->resolve_get_dependency_type(c); }
static inline void rsg_p_set_request(RspackPluginCall c, const uint8_t *r, uintptr_t n) { P->resolve_set_request(c, r, n); }
static inline uintptr_t rsg_p_asset_count(RspackPluginCall c) { return P->asset_count(c); }
static inline RspackStr rsg_p_asset_name(RspackPluginCall c, uintptr_t i) { return P->asset_name(c, i); }
static inline RspackStr rsg_p_asset_source(RspackPluginCall c, const uint8_t *n, uintptr_t l) { return P->asset_source(c, n, l); }
static inline RspackStr rsg_p_asset_source_map(RspackPluginCall c, const uint8_t *n, uintptr_t l) { return P->asset_source_map(c, n, l); }
static inline bool rsg_p_asset_update(RspackPluginCall c, const uint8_t *n, uintptr_t nl, const uint8_t *d, uintptr_t dl, const uint8_t *m, uintptr_t ml) { return P->asset_update(c, n, nl, d, dl, m, ml); }
static inline bool rsg_p_asset_emit(RspackPluginCall c, const uint8_t *n, uintptr_t nl, const uint8_t *d, uintptr_t dl) { return P->asset_emit(c, n, nl, d, dl); }
static inline bool rsg_p_asset_rename(RspackPluginCall c, const uint8_t *n, uintptr_t nl, const uint8_t *t, uintptr_t tl) { return P->asset_rename(c, n, nl, t, tl); }
static inline bool rsg_p_asset_delete(RspackPluginCall c, const uint8_t *n, uintptr_t nl) { return P->asset_delete(c, n, nl); }
static inline uintptr_t rsg_p_module_count(RspackPluginCall c) { return P->module_count(c); }
static inline RspackStr rsg_p_module_identifier(RspackPluginCall c, uintptr_t m) { return P->module_identifier(c, m); }
static inline RspackStr rsg_p_module_resource(RspackPluginCall c, uintptr_t m) { return P->module_resource(c, m); }
static inline double rsg_p_module_size(RspackPluginCall c, uintptr_t m) { return P->module_size(c, m); }
static inline uintptr_t rsg_p_module_dependency_count(RspackPluginCall c, uintptr_t m) { return P->module_dependency_count(c, m); }
static inline intptr_t rsg_p_module_dependency(RspackPluginCall c, uintptr_t m, uintptr_t i) { return P->module_dependency(c, m, i); }
static inline uintptr_t rsg_p_chunk_count(RspackPluginCall c) { return P->chunk_count(c); }
static inline RspackStr rsg_p_chunk_name(RspackPluginCall c, uintptr_t k) { return P->chunk_name(c, k); }
static inline RspackStr rsg_p_chunk_id(RspackPluginCall c, uintptr_t k) { return P->chunk_id(c, k); }
static inline bool rsg_p_chunk_is_initial(RspackPluginCall c, uintptr_t k) { return P->chunk_is_initial(c, k); }
static inline uintptr_t rsg_p_chunk_file_count(RspackPluginCall c, uintptr_t k) { return P->chunk_file_count(c, k); }
static inline RspackStr rsg_p_chunk_file(RspackPluginCall c, uintptr_t k, uintptr_t i) { return P->chunk_file(c, k, i); }
static inline uintptr_t rsg_p_chunk_module_count(RspackPluginCall c, uintptr_t k) { return P->chunk_module_count(c, k); }
static inline intptr_t rsg_p_chunk_module(RspackPluginCall c, uintptr_t k, uintptr_t i) { return P->chunk_module(c, k, i); }
static inline uintptr_t rsg_p_chunk_entry_module_count(RspackPluginCall c, uintptr_t k) { return P->chunk_entry_module_count(c, k); }
static inline intptr_t rsg_p_chunk_entry_module(RspackPluginCall c, uintptr_t k, uintptr_t i) { return P->chunk_entry_module(c, k, i); }
static inline uintptr_t rsg_p_error_count(RspackPluginCall c) { return P->error_count(c); }
static inline RspackStr rsg_p_error_message(RspackPluginCall c, uintptr_t i) { return P->error_message(c, i); }
static inline uintptr_t rsg_p_warning_count(RspackPluginCall c) { return P->warning_count(c); }

#undef L
#undef P

#endif
