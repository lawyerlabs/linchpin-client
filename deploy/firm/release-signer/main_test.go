package main

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"os"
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
	for _, bad := range []string{`{}`, `{"schema": 2}`, `{"schema": 5}`, `{"schema": "3"}`, `{"schema": 3.0}`, `{"schema": 3, "schema": 4}`} {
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
	out, err := run(true, "app-plugin-x-"+id, manifest, seed)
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
	if _, err := run(true, "release-x-"+id, manifest, seed); err == nil {
		t.Fatal("a release key signed an app plugin")
	}
	if _, err := run(false, "app-plugin-x-"+id, manifest, seed); err == nil {
		t.Fatal("the app plugin key signed a release")
	}
	release := []string{fixtureDir + "release-v3-envelope.json"}
	if _, err := run(true, "app-plugin-x-"+id, release, seed); err == nil {
		t.Fatal("a file that is not an app plugin manifest was signed")
	}
}
