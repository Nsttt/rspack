// optimizer-go prepends graph stats to every JS asset, keeping its source map.
// Port of Parcel's plugin-go/examples/custom-optimizer. Its Done hook also
// records that the finished compilation is read only.
//
//	go build -buildmode=c-shared -o liboptimizer_go.dylib .
package main

import (
	"encoding/json"
	"fmt"
	"os"
	"strings"

	"example.com/rspack-native-go/rspack"
)

type Optimizer struct {
	File string `json:"file"`
}

var (
	_ rspack.AssetProcessor       = (*Optimizer)(nil)
	_ rspack.StagedAssetProcessor = (*Optimizer)(nil)
	_ rspack.DoneReporter         = (*Optimizer)(nil)
)

func (*Optimizer) ProcessAssetsStage() int32 { return rspack.StageOptimize }

func (*Optimizer) ProcessAssets(c *rspack.Compilation) error {
	modules, chunks := c.ModuleCount(), c.ChunkCount()
	for _, name := range c.Assets() {
		if !strings.HasSuffix(name, ".js") {
			continue
		}
		code, ok := c.AssetSource(name)
		if !ok {
			continue
		}
		sourceMap, hasMap := c.AssetSourceMap(name)
		out := fmt.Sprintf("/* optimized by Go: modules=%d chunks=%d type=js map=%t */\n%s",
			modules, chunks, hasMap, code)
		if hasMap {
			// One more generated line: an empty `;` group shifts the mappings.
			var m map[string]any
			if err := json.Unmarshal([]byte(sourceMap), &m); err != nil {
				return err
			}
			if mappings, ok := m["mappings"].(string); ok {
				m["mappings"] = ";" + mappings
			}
			shifted, err := json.Marshal(m)
			if err != nil {
				return err
			}
			sourceMap = string(shifted)
		}
		c.UpdateAsset(name, out, sourceMap)
	}
	return nil
}

func (o *Optimizer) Done(c *rspack.Compilation) error {
	if o.File == "" {
		return nil
	}
	line := fmt.Sprintf("done: modules=%d errors=%d emitAllowed=%t\n",
		c.ModuleCount(), len(c.Errors()), c.EmitAsset("late.txt", "too late"))
	f, err := os.OpenFile(o.File, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o644)
	if err != nil {
		return err
	}
	defer f.Close()
	_, err = f.WriteString(line)
	return err
}

func init() {
	rspack.RegisterPlugin(func(options []byte) (any, error) {
		o := &Optimizer{}
		if len(options) > 0 {
			if err := json.Unmarshal(options, o); err != nil {
				return nil, err
			}
		}
		return o, nil
	})
}

func main() {}
