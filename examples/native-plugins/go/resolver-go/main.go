// resolver-go resolves `go:<name>` to `<name>.js` next to the importing
// module and drops `ignore:` dependencies. Port of Parcel's
// plugin-go/examples/custom-resolver.
//
//	go build -buildmode=c-shared -o libresolver_go.dylib .
package main

import (
	"encoding/json"
	"path/filepath"
	"strings"

	"example.com/rspack-native-go/rspack"
)

type Resolver struct {
	Prefix string `json:"prefix"`
}

var _ rspack.BeforeResolver = (*Resolver)(nil)

func (r *Resolver) BeforeResolve(ctx *rspack.ResolveContext) (rspack.ResolveAction, error) {
	request := ctx.Request()
	if strings.HasPrefix(request, "ignore:") {
		return rspack.Ignore, nil
	}
	if name, ok := strings.CutPrefix(request, r.Prefix); ok {
		ctx.SetRequest(filepath.Join(ctx.Context(), name+".js"))
	}
	return rspack.Continue, nil
}

func init() {
	rspack.RegisterPlugin(func(options []byte) (any, error) {
		r := &Resolver{Prefix: "go:"}
		if len(options) > 0 {
			if err := json.Unmarshal(options, r); err != nil {
				return nil, err
			}
		}
		return r, nil
	})
}

func main() {}
