// Command main writes the app package vectors to stdout. All values are synthetic, and the key is
// the public test seed. See ../../app-package-v1.md.
package main

import (
	"crypto/ed25519"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"os"
	"strings"
)

const domain = "linchpin-app-package-v1\x00"

type vector struct {
	Name     string `json:"name"`
	Envelope string `json:"envelope"`
	// Result is "good", or the reason of the refusal.
	Result string `json:"result"`
}

func main() {
	key := ed25519.NewKeyFromSeed([]byte(strings.Repeat("\x2a", 32)))
	sign := func(signedDomain, body string) string {
		signature := base64.StdEncoding.EncodeToString(ed25519.Sign(key, []byte(signedDomain+body)))
		return fmt.Sprintf(`{"key_id":"synthetic-b600306c","package":%s,"signature":"%s"}`, body, signature)
	}
	digest := strings.Repeat("a", 64)
	register := `{"schema":1,"id":"linchpin.register","version":"1.0.0","revision":2,"state":"active","host_contract":1,"module":null,` +
		`"app":null,"requires":[],"connections":[],"service":{"image":"sha256:` + digest + `","archive":{"sha256":"` + digest +
		`","bytes":4096},"command":["/opt/linchpin/bin/linchpin-register","run"],"folders":["companies","snapshots"],"memory_mb":512}}`
	// The space is on purpose: the signature covers these exact bytes.
	finance := `{"schema": 1,"id":"linchpin.finance","version":"1.2.0","revision":7,"state":"active","host_contract":1,"module":"finance",` +
		`"app":{"manifest":"{\"schema\":2}","signature":"` + strings.Repeat("A", 86) + `"},"requires":[{"id":"linchpin.register","revision":2}],` +
		`"connections":["auth","plugins","register"],"service":{"image":"sha256:` + digest + `","archive":{"sha256":"` + digest +
		`","bytes":4096},"command":["/opt/linchpin/bin/linchpin-finance","run"],"folders":["companies","snapshots"],"memory_mb":1024}}`

	vectors := []vector{
		{"the register", sign(domain, register), "good"},
		{"finance", sign(domain, finance), "good"},
		{"a withdrawn package verifies", sign(domain, strings.Replace(finance, `"active"`, `"withdrawn"`, 1)), "good"},
		{"another host contract verifies", sign(domain, strings.Replace(finance, `"host_contract":1`, `"host_contract":2`, 1)), "good"},
		{"another signature domain", sign("linchpin-release-v4\x00", finance), "signature"},
		{"a changed value", strings.Replace(sign(domain, finance), `"revision":7`, `"revision":8`, 1), "signature"},
		{"an unknown key", strings.Replace(sign(domain, finance), "synthetic-b600306c", "synthetic-other", 1), "key"},
		{"a second member", strings.Replace(sign(domain, finance), "{", `{"extra":1,`, 1), "envelope"},
	}
	bad := func(name, body, old, new string) {
		if strings.Count(body, old) == 0 {
			panic(name)
		}
		vectors = append(vectors, vector{name, sign(domain, strings.Replace(body, old, new, 1)), "package"})
	}
	bad("another schema", finance, `"schema": 1`, `"schema":2`)
	bad("an unknown member", finance, `"schema": 1`, `"schema":1,"privileged":true`)
	bad("a repeated member", finance, `"revision":7`, `"revision":7,"revision":8`)
	bad("an absent member", finance, `"module":"finance",`, ``)
	bad("an unknown package", finance, `linchpin.finance`, `linchpin.other`)
	bad("the module of another app", finance, `"module":"finance"`, `"module":"draft"`)
	bad("the register with a module", register, `"module":null`, `"module":"finance"`)
	bad("finance without an app manifest", finance, `{"manifest":"{\"schema\":2}","signature":"`+strings.Repeat("A", 86)+`"}`, `null`)
	bad("a version that is not three numbers", finance, `1.2.0`, `1.2`)
	bad("revision zero", finance, `"revision":7`, `"revision":0`)
	bad("a connection that is not permitted", register, `"connections":[]`, `"connections":["auth"]`)
	bad("an unknown connection", finance, `"auth",`, `"auth","share",`)
	bad("a connection that is not named", finance, `"auth","plugins"`, `"auth"`)
	bad("connections in another order", finance, `"auth","plugins"`, `"plugins","auth"`)
	bad("the register connection without the requirement", finance, `{"id":"linchpin.register","revision":2}`, ``)
	bad("a requirement of itself", finance, `{"id":"linchpin.register"`, `{"id":"linchpin.finance"`)
	bad("an image tag", finance, `"sha256:`+digest+`"`, `"finance:latest"`)
	bad("an image digest with capital letters", finance, `sha256:`+digest, `sha256:`+strings.ToUpper(digest))
	bad("an archive that is too large", finance, `"bytes":4096`, `"bytes":2147483649`)
	bad("no command", finance, `["/opt/linchpin/bin/linchpin-finance","run"]`, `[]`)
	bad("a relative program", finance, `"/opt/linchpin/bin/linchpin-finance"`, `"linchpin-finance"`)
	bad("a variable in the command", finance, `"run"`, `"$HOME"`)
	bad("a parent folder in the command", finance, `"run"`, `"/instance/../etc"`)
	bad("a folder with a path", finance, `"companies"`, `"companies/one"`)
	bad("a host path", finance, `"folders":`, `"volumes":["/:/host"],"folders":`)
	bad("a port", finance, `"folders":`, `"ports":["8786:8786"],"folders":`)
	bad("too much memory", finance, `"memory_mb":1024`, `"memory_mb":8192`)

	encoder := json.NewEncoder(os.Stdout)
	encoder.SetEscapeHTML(false)
	encoder.SetIndent("", " ")
	if err := encoder.Encode(vectors); err != nil {
		panic(err)
	}
}
