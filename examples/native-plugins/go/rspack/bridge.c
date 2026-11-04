#include "bridge.h"

// The single definitions of the host function tables. The init entry points
// assign them before any other entry point runs. They cannot live in a cgo
// preamble: files with //export directives have their preamble copied into
// more than one translation unit.
const RspackLoaderApi *rspack_go_loader_api = 0;
const RspackPluginApi *rspack_go_plugin_api = 0;
