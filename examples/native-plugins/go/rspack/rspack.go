// Package rspack builds Rspack native loaders and plugins in Go (proof of
// concept). Build the importing main package with:
//
//	go build -buildmode=c-shared -o libmy_plugin.dylib .
//
// The library talks to Rspack only through the C ABI in rspack_native.h.
// Everything Rspack hands out is copied into Go memory, so nothing borrowed
// outlives a call.
package rspack

/*
#cgo CFLAGS: -I${SRCDIR}/../../../../crates/rspack_native_sdk/include
#include <stdlib.h>
#include "bridge.h"
*/
import "C"

import (
	"errors"
	"fmt"
	"runtime/cgo"
	"unsafe"
)

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

func goString(s C.RspackStr) (string, bool) {
	if s.ptr == nil {
		return "", false
	}
	return C.GoStringN((*C.char)(unsafe.Pointer(s.ptr)), C.int(s.len)), true
}

func goBytes(s C.RspackStr) ([]byte, bool) {
	if s.ptr == nil {
		return nil, false
	}
	return C.GoBytes(unsafe.Pointer(s.ptr), C.int(s.len)), true
}

// cBytes points C at Go string data for the duration of a call. Rspack copies
// it before returning, as the ABI requires.
func cBytes(s string) (*C.uint8_t, C.uintptr_t) {
	return (*C.uint8_t)(unsafe.Pointer(unsafe.StringData(s))), C.uintptr_t(len(s))
}

func newState(value any) unsafe.Pointer {
	p := C.malloc(C.size_t(unsafe.Sizeof(C.uintptr_t(0))))
	*(*C.uintptr_t)(p) = C.uintptr_t(cgo.NewHandle(value))
	return p
}

func stateValue(state unsafe.Pointer) any {
	return cgo.Handle(*(*C.uintptr_t)(state)).Value()
}

func freeState(state unsafe.Pointer) {
	if state == nil {
		return
	}
	cgo.Handle(*(*C.uintptr_t)(state)).Delete()
	C.free(state)
}

// guard runs f, turning an error or a panic into a message for report.
func guard(scope string, report func(string), f func() error) (ok bool) {
	defer func() {
		if r := recover(); r != nil {
			report(fmt.Sprintf("Go %s panicked: %v", scope, r))
			ok = false
		}
	}()
	if err := f(); err != nil {
		report(err.Error())
		return false
	}
	return true
}

// ---------------------------------------------------------------------------
// Loaders
// ---------------------------------------------------------------------------

// DependencyKind tells Rspack what a dependency added by a loader tracks.
type DependencyKind uint32

const (
	FileDependency    DependencyKind = C.RSPACK_DEPENDENCY_FILE
	ContextDependency DependencyKind = C.RSPACK_DEPENDENCY_CONTEXT
	MissingDependency DependencyKind = C.RSPACK_DEPENDENCY_MISSING
	BuildDependency   DependencyKind = C.RSPACK_DEPENDENCY_BUILD
)

// LoaderContext is the module being transformed, valid for one Run call.
type LoaderContext struct {
	call C.RspackLoaderCall
}

func (c *LoaderContext) Content() string {
	s, _ := goString(C.rsg_l_content(c.call))
	return s
}

func (c *LoaderContext) SourceMap() (string, bool) { return goString(C.rsg_l_source_map(c.call)) }
func (c *LoaderContext) Resource() string {
	s, _ := goString(C.rsg_l_resource(c.call))
	return s
}
func (c *LoaderContext) ResourcePath() (string, bool) {
	return goString(C.rsg_l_resource_path(c.call))
}

// SetContent replaces the module content; sourceMap may be empty.
func (c *LoaderContext) SetContent(content, sourceMap string) {
	d, dn := cBytes(content)
	m, mn := cBytes(sourceMap)
	C.rsg_l_set_content(c.call, d, dn, m, mn)
}

func (c *LoaderContext) AddDependency(kind DependencyKind, path string) {
	p, n := cBytes(path)
	C.rsg_l_add_dependency(c.call, C.uint32_t(kind), p, n)
}

func (c *LoaderContext) EmitWarning(message string) {
	m, n := cBytes(message)
	C.rsg_l_emit(c.call, C.RSPACK_SEVERITY_WARNING, m, n)
}

// Loader transforms modules. One is created per distinct options value and
// called from many goroutines (Rspack threads) at once.
type Loader interface {
	Run(ctx *LoaderContext) error
}

var loaderFactory func(options []byte) (Loader, error)

// RegisterLoader makes this library a native loader. Call it from init().
func RegisterLoader(factory func(options []byte) (Loader, error)) {
	loaderFactory = factory
}

//export rspack_native_loader_abi_version
func rspack_native_loader_abi_version() C.uint32_t {
	return C.RSPACK_NATIVE_LOADER_ABI_VERSION
}

//export rspack_native_loader_init
func rspack_native_loader_init(api *C.RspackLoaderApi, call C.RspackLoaderCall, options *C.uint8_t, optionsLen C.uintptr_t, state *unsafe.Pointer) C.int32_t {
	report := func(msg string) {
		m, n := cBytes(msg)
		C.rsg_l_set_error(api, call, m, n)
	}
	if api.abi_version != C.RSPACK_NATIVE_LOADER_ABI_VERSION {
		report("Go loader built for another Rspack loader ABI")
		return C.RSPACK_LOADER_ERROR
	}
	C.rspack_go_loader_api = api
	ok := guard("loader init", report, func() error {
		if loaderFactory == nil {
			return errors.New("this library does not register a loader (rspack.RegisterLoader)")
		}
		loader, err := loaderFactory(C.GoBytes(unsafe.Pointer(options), C.int(optionsLen)))
		if err != nil {
			return err
		}
		*state = newState(loader)
		return nil
	})
	if !ok {
		return C.RSPACK_LOADER_ERROR
	}
	return C.RSPACK_LOADER_OK
}

//export rspack_native_loader_run
func rspack_native_loader_run(state unsafe.Pointer, call C.RspackLoaderCall) C.int32_t {
	api := C.rspack_go_loader_api
	report := func(msg string) {
		m, n := cBytes(msg)
		C.rsg_l_set_error(api, call, m, n)
	}
	ok := guard("loader", report, func() error {
		return stateValue(state).(Loader).Run(&LoaderContext{call: call})
	})
	if !ok {
		return C.RSPACK_LOADER_ERROR
	}
	return C.RSPACK_LOADER_OK
}

//export rspack_native_loader_deinit
func rspack_native_loader_deinit(state unsafe.Pointer) { freeState(state) }

// ---------------------------------------------------------------------------
// Plugins
// ---------------------------------------------------------------------------

// processAssets stages, as in webpack.
const (
	StageAdditions    int32 = C.RSPACK_STAGE_ADDITIONS
	StageOptimize     int32 = C.RSPACK_STAGE_OPTIMIZE
	StageOptimizeSize int32 = C.RSPACK_STAGE_OPTIMIZE_SIZE
	StageSummarize    int32 = C.RSPACK_STAGE_SUMMARIZE
	StageReport       int32 = C.RSPACK_STAGE_REPORT
)

// A plugin implements any of these. Rspack only taps the hooks it implements.
type (
	// BeforeResolver runs for every dependency, on many threads at once.
	BeforeResolver interface {
		BeforeResolve(ctx *ResolveContext) (ResolveAction, error)
	}
	BuildStarter interface {
		BuildStart(c *Compilation) error
	}
	AssetProcessor interface {
		ProcessAssets(c *Compilation) error
	}
	// StagedAssetProcessor picks the processAssets stage (default StageOptimize).
	StagedAssetProcessor interface {
		ProcessAssetsStage() int32
	}
	// DoneReporter sees the finished compilation, read only.
	DoneReporter interface {
		Done(c *Compilation) error
	}
)

type ResolveAction int

const (
	Continue ResolveAction = iota
	// Ignore drops the dependency, like webpack's IgnorePlugin.
	Ignore
)

// ResolveContext is a dependency about to be resolved.
type ResolveContext struct{ call C.RspackPluginCall }

func (r *ResolveContext) Request() string {
	s, _ := goString(C.rsg_p_request(r.call))
	return s
}
func (r *ResolveContext) Context() string {
	s, _ := goString(C.rsg_p_context(r.call))
	return s
}
func (r *ResolveContext) Issuer() (string, bool) { return goString(C.rsg_p_issuer(r.call)) }
func (r *ResolveContext) DependencyType() string {
	s, _ := goString(C.rsg_p_dependency_type(r.call))
	return s
}
func (r *ResolveContext) SetRequest(request string) {
	p, n := cBytes(request)
	C.rsg_p_set_request(r.call, p, n)
}

// Compilation gives access to assets and the module and chunk graphs during a
// compilation hook.
type Compilation struct{ call C.RspackPluginCall }

func (c *Compilation) Assets() []string {
	n := int(C.rsg_p_asset_count(c.call))
	names := make([]string, 0, n)
	for i := 0; i < n; i++ {
		if s, ok := goString(C.rsg_p_asset_name(c.call, C.uintptr_t(i))); ok {
			names = append(names, s)
		}
	}
	return names
}

func (c *Compilation) AssetSource(name string) ([]byte, bool) {
	p, n := cBytes(name)
	return goBytes(C.rsg_p_asset_source(c.call, p, n))
}

func (c *Compilation) AssetSourceMap(name string) (string, bool) {
	p, n := cBytes(name)
	return goString(C.rsg_p_asset_source_map(c.call, p, n))
}

// UpdateAsset replaces an asset (processAssets only); sourceMap may be empty.
func (c *Compilation) UpdateAsset(name, content, sourceMap string) bool {
	np, nn := cBytes(name)
	dp, dn := cBytes(content)
	mp, mn := cBytes(sourceMap)
	return bool(C.rsg_p_asset_update(c.call, np, nn, dp, dn, mp, mn))
}

func (c *Compilation) EmitAsset(name, content string) bool {
	np, nn := cBytes(name)
	dp, dn := cBytes(content)
	return bool(C.rsg_p_asset_emit(c.call, np, nn, dp, dn))
}

func (c *Compilation) RenameAsset(name, newName string) bool {
	np, nn := cBytes(name)
	tp, tn := cBytes(newName)
	return bool(C.rsg_p_asset_rename(c.call, np, nn, tp, tn))
}

func (c *Compilation) DeleteAsset(name string) bool {
	np, nn := cBytes(name)
	return bool(C.rsg_p_asset_delete(c.call, np, nn))
}

func (c *Compilation) ModuleCount() int    { return int(C.rsg_p_module_count(c.call)) }
func (c *Compilation) Module(i int) Module { return Module{c.call, i} }
func (c *Compilation) ChunkCount() int     { return int(C.rsg_p_chunk_count(c.call)) }
func (c *Compilation) Chunk(i int) Chunk   { return Chunk{c.call, i} }
func (c *Compilation) WarningCount() int   { return int(C.rsg_p_warning_count(c.call)) }

func (c *Compilation) Errors() []string {
	n := int(C.rsg_p_error_count(c.call))
	out := make([]string, 0, n)
	for i := 0; i < n; i++ {
		if s, ok := goString(C.rsg_p_error_message(c.call, C.uintptr_t(i))); ok {
			out = append(out, s)
		}
	}
	return out
}

func (c *Compilation) EmitWarning(message string) {
	m, n := cBytes(message)
	C.rsg_p_emit(c.call, C.RSPACK_SEVERITY_WARNING, m, n)
}

// Module of the module graph, read only.
type Module struct {
	call  C.RspackPluginCall
	Index int
}

func (m Module) Identifier() string {
	s, _ := goString(C.rsg_p_module_identifier(m.call, C.uintptr_t(m.Index)))
	return s
}
func (m Module) Resource() (string, bool) {
	return goString(C.rsg_p_module_resource(m.call, C.uintptr_t(m.Index)))
}
func (m Module) Size() float64 { return float64(C.rsg_p_module_size(m.call, C.uintptr_t(m.Index))) }
func (m Module) Dependencies() []Module {
	n := int(C.rsg_p_module_dependency_count(m.call, C.uintptr_t(m.Index)))
	out := make([]Module, 0, n)
	for i := 0; i < n; i++ {
		if d := C.rsg_p_module_dependency(m.call, C.uintptr_t(m.Index), C.uintptr_t(i)); d >= 0 {
			out = append(out, Module{m.call, int(d)})
		}
	}
	return out
}

// Chunk of the chunk graph, read only.
type Chunk struct {
	call  C.RspackPluginCall
	Index int
}

func (k Chunk) Name() (string, bool) {
	return goString(C.rsg_p_chunk_name(k.call, C.uintptr_t(k.Index)))
}
func (k Chunk) ID() (string, bool) { return goString(C.rsg_p_chunk_id(k.call, C.uintptr_t(k.Index))) }
func (k Chunk) IsInitial() bool    { return bool(C.rsg_p_chunk_is_initial(k.call, C.uintptr_t(k.Index))) }
func (k Chunk) Files() []string {
	n := int(C.rsg_p_chunk_file_count(k.call, C.uintptr_t(k.Index)))
	out := make([]string, 0, n)
	for i := 0; i < n; i++ {
		if s, ok := goString(C.rsg_p_chunk_file(k.call, C.uintptr_t(k.Index), C.uintptr_t(i))); ok {
			out = append(out, s)
		}
	}
	return out
}
func (k Chunk) Modules() []Module {
	n := int(C.rsg_p_chunk_module_count(k.call, C.uintptr_t(k.Index)))
	out := make([]Module, 0, n)
	for i := 0; i < n; i++ {
		if m := C.rsg_p_chunk_module(k.call, C.uintptr_t(k.Index), C.uintptr_t(i)); m >= 0 {
			out = append(out, Module{k.call, int(m)})
		}
	}
	return out
}
func (k Chunk) EntryModules() []Module {
	n := int(C.rsg_p_chunk_entry_module_count(k.call, C.uintptr_t(k.Index)))
	out := make([]Module, 0, n)
	for i := 0; i < n; i++ {
		if m := C.rsg_p_chunk_entry_module(k.call, C.uintptr_t(k.Index), C.uintptr_t(i)); m >= 0 {
			out = append(out, Module{k.call, int(m)})
		}
	}
	return out
}

var pluginFactory func(options []byte) (any, error)

// RegisterPlugin makes this library a native plugin. Call it from init().
// The value returned by factory implements any of the hook interfaces.
func RegisterPlugin(factory func(options []byte) (any, error)) {
	pluginFactory = factory
}

//export rspack_native_plugin_abi_version
func rspack_native_plugin_abi_version() C.uint32_t {
	return C.RSPACK_NATIVE_PLUGIN_ABI_VERSION
}

func pluginReporter(call C.RspackPluginCall) func(string) {
	api := C.rspack_go_plugin_api
	return func(msg string) {
		m, n := cBytes(msg)
		C.rsg_p_set_error(api, call, m, n)
	}
}

//export rspack_native_plugin_init
func rspack_native_plugin_init(api *C.RspackPluginApi, call C.RspackPluginCall, options *C.uint8_t, optionsLen C.uintptr_t, state *unsafe.Pointer) C.int32_t {
	if api.abi_version != C.RSPACK_NATIVE_PLUGIN_ABI_VERSION {
		m, n := cBytes("Go plugin built for another Rspack plugin ABI")
		C.rsg_p_set_error(api, call, m, n)
		return C.RSPACK_PLUGIN_ERROR
	}
	C.rspack_go_plugin_api = api
	ok := guard("plugin init", pluginReporter(call), func() error {
		if pluginFactory == nil {
			return errors.New("this library does not register a plugin (rspack.RegisterPlugin)")
		}
		plugin, err := pluginFactory(C.GoBytes(unsafe.Pointer(options), C.int(optionsLen)))
		if err != nil {
			return err
		}
		if _, ok := plugin.(BeforeResolver); ok {
			C.rsg_p_tap(call, C.RSPACK_HOOK_BEFORE_RESOLVE)
		}
		if _, ok := plugin.(BuildStarter); ok {
			C.rsg_p_tap(call, C.RSPACK_HOOK_BUILD_START)
		}
		if _, ok := plugin.(AssetProcessor); ok {
			C.rsg_p_tap(call, C.RSPACK_HOOK_PROCESS_ASSETS)
			if staged, ok := plugin.(StagedAssetProcessor); ok {
				C.rsg_p_set_stage(call, C.int32_t(staged.ProcessAssetsStage()))
			}
		}
		if _, ok := plugin.(DoneReporter); ok {
			C.rsg_p_tap(call, C.RSPACK_HOOK_DONE)
		}
		*state = newState(plugin)
		return nil
	})
	if !ok {
		return C.RSPACK_PLUGIN_ERROR
	}
	return C.RSPACK_PLUGIN_OK
}

//export rspack_native_plugin_before_resolve
func rspack_native_plugin_before_resolve(state unsafe.Pointer, call C.RspackPluginCall) C.int32_t {
	action := Continue
	ok := guard("before_resolve", pluginReporter(call), func() (err error) {
		action, err = stateValue(state).(BeforeResolver).BeforeResolve(&ResolveContext{call})
		return err
	})
	switch {
	case !ok:
		return C.RSPACK_PLUGIN_ERROR
	case action == Ignore:
		return C.RSPACK_PLUGIN_IGNORE
	default:
		return C.RSPACK_PLUGIN_OK
	}
}

func compilationHook(state unsafe.Pointer, call C.RspackPluginCall, name string, f func(any, *Compilation) error) C.int32_t {
	if !guard(name, pluginReporter(call), func() error {
		return f(stateValue(state), &Compilation{call})
	}) {
		return C.RSPACK_PLUGIN_ERROR
	}
	return C.RSPACK_PLUGIN_OK
}

//export rspack_native_plugin_build_start
func rspack_native_plugin_build_start(state unsafe.Pointer, call C.RspackPluginCall) C.int32_t {
	return compilationHook(state, call, "build_start", func(p any, c *Compilation) error {
		return p.(BuildStarter).BuildStart(c)
	})
}

//export rspack_native_plugin_process_assets
func rspack_native_plugin_process_assets(state unsafe.Pointer, call C.RspackPluginCall) C.int32_t {
	return compilationHook(state, call, "process_assets", func(p any, c *Compilation) error {
		return p.(AssetProcessor).ProcessAssets(c)
	})
}

//export rspack_native_plugin_done
func rspack_native_plugin_done(state unsafe.Pointer, call C.RspackPluginCall) C.int32_t {
	return compilationHook(state, call, "done", func(p any, c *Compilation) error {
		return p.(DoneReporter).Done(c)
	})
}

//export rspack_native_plugin_deinit
func rspack_native_plugin_deinit(state unsafe.Pointer) { freeState(state) }
