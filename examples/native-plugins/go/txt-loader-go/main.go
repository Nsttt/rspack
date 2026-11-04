// txt-loader-go turns text files into ES modules that default-export their
// content. Port of Parcel's plugin-go/examples/txt-transformer.
//
//	go build -buildmode=c-shared -o libtxt_loader_go.dylib .
package main

import (
	"encoding/json"
	"fmt"
	"strings"

	"example.com/rspack-native-go/rspack"
)

type TxtLoader struct {
	Prefix string `json:"prefix"`
}

var _ rspack.Loader = (*TxtLoader)(nil)

func (t *TxtLoader) Run(ctx *rspack.LoaderContext) error {
	content := ctx.Content()
	if strings.TrimSpace(content) == "PANIC_TRANSFORM" {
		panic("example Go transform panic")
	}
	// A JSON string is a JavaScript string literal; Go's %q escapes are not.
	literal, err := json.Marshal(t.Prefix + content)
	if err != nil {
		return err
	}
	ctx.SetContent(fmt.Sprintf("export default %s;\n", literal), "")
	return nil
}

func init() {
	rspack.RegisterLoader(func(options []byte) (rspack.Loader, error) {
		loader := &TxtLoader{}
		if len(options) > 0 {
			if err := json.Unmarshal(options, loader); err != nil {
				return nil, fmt.Errorf("txt-loader-go: %w", err)
			}
		}
		return loader, nil
	})
}

func main() {}
