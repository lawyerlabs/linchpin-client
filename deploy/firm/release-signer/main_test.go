package main

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const fixtureDir = "../../../linchpin/contracts/firm-apps/fixtures/"

// The Rust verifier accepts these fixtures (see release/tests.rs), so reproducing them byte
// for byte proves this signer uses the format and the domain Setup expects for each schema.
func TestReproducesTheRustVerifiedFixtures(t *testing.T) {
	key := ed25519.NewKeyFromSeed(bytes.Repeat([]byte{42}, ed25519.SeedSize))
	for _, name := range []string{"release-v3-envelope.json", "release-v4-envelope.json"} {
		want, err := os.ReadFile(fixtureDir + name)
		if err != nil {
			t.Fatal(err)
		}
		start := bytes.Index(want, []byte(`"manifest": `)) + len(`"manifest": `)
		end := bytes.LastIndex(want, []byte(",\n  \"signature\""))
		got, err := sign(key, "synthetic-release-test", want[start:end])
		if err != nil {
			t.Fatal(err)
		}
		if !bytes.Equal(got, want) {
			t.Fatalf("envelope differs from %s:\n%s", name, got)
		}
	}
}

func TestRejectsAKeyIDThatDoesNotMatchTheSeed(t *testing.T) {
	seed := base64.StdEncoding.EncodeToString(bytes.Repeat([]byte{7}, ed25519.SeedSize))
	key, _ := keyFromSeed(seed)
	pub := key.Public().(ed25519.PublicKey)
	sum := sha256.Sum256(pub)
	if err := checkKeyID("release-x-"+hex.EncodeToString(sum[:4]), pub); err != nil {
		t.Fatal(err)
	}
	if checkKeyID("release-x-00000000", pub) == nil {
		t.Fatal("mismatched key id accepted")
	}
}

// Schema 5 signs under its own domain, so a schema-4 signature never verifies as schema 5.
func TestSignsSchema5UnderItsOwnDomain(t *testing.T) {
	key := ed25519.NewKeyFromSeed(bytes.Repeat([]byte{42}, ed25519.SeedSize))
	manifest := []byte(`{"schema": 5, "product": "linchpin"}`)
	envelope, err := sign(key, "synthetic-release-test", manifest)
	if err != nil {
		t.Fatal(err)
	}
	var got struct {
		Manifest  json.RawMessage `json:"manifest"`
		Signature string          `json:"signature"`
	}
	if err := json.Unmarshal(envelope, &got); err != nil || !bytes.Equal(got.Manifest, manifest) {
		t.Fatalf("envelope: %v %s", err, got.Manifest)
	}
	signature, err := base64.StdEncoding.DecodeString(got.Signature)
	if err != nil {
		t.Fatal(err)
	}
	if !ed25519.Verify(key.Public().(ed25519.PublicKey), append([]byte(domainV5), manifest...), signature) {
		t.Fatal("schema-5 signature does not verify under domainV5")
	}
	if ed25519.Verify(key.Public().(ed25519.PublicKey), append([]byte(domainV4), manifest...), signature) {
		t.Fatal("schema-5 signature verified under domainV4")
	}
}

func TestRejectsBadInput(t *testing.T) {
	if _, err := keyFromSeed("not a seed"); err == nil {
		t.Fatal("bad seed accepted")
	}
	key := ed25519.NewKeyFromSeed(bytes.Repeat([]byte{1}, ed25519.SeedSize))
	for _, bad := range []string{"[1]", "", " {}", "{}\n"} {
		if _, err := sign(key, "k", []byte(bad)); err == nil {
			t.Fatalf("manifest %q accepted", bad)
		}
	}
	if _, err := sign(key, "k", []byte(`{"schema":3,"pad":"`+strings.Repeat("a", maxEnvelope)+`"}`)); err == nil {
		t.Fatal("oversized envelope accepted")
	}
}

func TestDomainForSchema(t *testing.T) {
	if d, err := domainFor([]byte(`{"schema": 3}`)); err != nil || d != domainV3 {
		t.Fatalf("schema 3: %q %v", d, err)
	}
	if d, err := domainFor([]byte(`{"schema": 4}`)); err != nil || d != domainV4 {
		t.Fatalf("schema 4: %q %v", d, err)
	}
	if d, err := domainFor([]byte(`{"schema": 5}`)); err != nil || d != domainV5 {
		t.Fatalf("schema 5: %q %v", d, err)
	}
	for _, bad := range []string{`{}`, `{"schema": 2}`, `{"schema": 6}`, `{"schema": "3"}`, `{"schema": 3.0}`, `{"schema": 3, "schema": 4}`, `{"schema": 5, "schema": 5}`} {
		if _, err := domainFor([]byte(bad)); err == nil {
			t.Fatalf("manifest %s accepted", bad)
		}
	}
}

func TestSignsAnAppPluginWithItsOwnKeyOnly(t *testing.T) {
	raw := bytes.Repeat([]byte{7}, ed25519.SeedSize)
	seed := base64.StdEncoding.EncodeToString(raw)
	pub := ed25519.NewKeyFromSeed(raw).Public().(ed25519.PublicKey)
	sum := sha256.Sum256(pub)
	id := hex.EncodeToString(sum[:4])
	manifest := []string{"../../../ee/services/plugins/draft-package/manifest.json"}
	out, err := run(true, false, "app-plugin-x-"+id, manifest, seed)
	if err != nil {
		t.Fatal(err)
	}
	signature, err := base64.RawURLEncoding.DecodeString(string(out))
	if err != nil {
		t.Fatal(err)
	}
	signed, err := os.ReadFile(manifest[0])
	if err != nil {
		t.Fatal(err)
	}
	if !ed25519.Verify(pub, append([]byte("linchpin-app-plugin-v1\x00"), signed...), signature) {
		t.Fatal("signature does not verify")
	}
	if _, err := run(true, false, "release-x-"+id, manifest, seed); err == nil {
		t.Fatal("a release key signed an app plugin")
	}
	if _, err := run(false, false, "app-plugin-x-"+id, manifest, seed); err == nil {
		t.Fatal("the app plugin key signed a release")
	}
	release := []string{fixtureDir + "release-v3-envelope.json"}
	if _, err := run(true, false, "app-plugin-x-"+id, release, seed); err == nil {
		t.Fatal("a file that is not an app plugin manifest was signed")
	}
}

// The Rust and the licensing verifiers accept these vectors, so the same bytes prove the format.
func TestSignsAnAppPackageWithItsOwnKeyOnly(t *testing.T) {
	raw := bytes.Repeat([]byte{42}, ed25519.SeedSize)
	seed := base64.StdEncoding.EncodeToString(raw)
	sum := sha256.Sum256(ed25519.NewKeyFromSeed(raw).Public().(ed25519.PublicKey))
	id := hex.EncodeToString(sum[:4])
	data, err := os.ReadFile(fixtureDir + "app-package-v1-vectors.json")
	if err != nil {
		t.Fatal(err)
	}
	var vectors []struct{ Name, Envelope, Result string }
	if err := json.Unmarshal(data, &vectors); err != nil {
		t.Fatal(err)
	}
	type wire struct {
		Package   json.RawMessage `json:"package"`
		Signature string          `json:"signature"`
	}
	good := 0
	for _, vector := range vectors {
		if vector.Result != "good" {
			continue
		}
		good++
		var want, got wire
		if err := json.Unmarshal([]byte(vector.Envelope), &want); err != nil {
			t.Fatal(err)
		}
		path := filepath.Join(t.TempDir(), "package.json")
		if err := os.WriteFile(path, want.Package, 0o600); err != nil {
			t.Fatal(err)
		}
		out, err := run(false, true, "app-package-x-"+id, []string{path}, seed)
		if err != nil {
			t.Fatal(vector.Name, err)
		}
		if err := json.Unmarshal(out, &got); err != nil || got.Signature != want.Signature || !bytes.Equal(got.Package, want.Package) {
			t.Fatalf("%s: %v\n%s", vector.Name, err, out)
		}
		for _, wrong := range []struct {
			app, pack bool
			key       string
		}{{false, true, "release-x-"}, {false, false, "app-package-x-"}, {true, false, "app-package-x-"}, {false, true, "app-plugin-x-"}} {
			if _, err := run(wrong.app, wrong.pack, wrong.key+id, []string{path}, seed); err == nil {
				t.Fatalf("%+v signed a package", wrong)
			}
		}
	}
	if good == 0 {
		t.Fatal("no good vector")
	}
	if _, err := run(false, true, "app-package-x-"+id, []string{fixtureDir + "release-v3-envelope.json"}, seed); err == nil {
		t.Fatal("another file was signed as a package")
	}
}
