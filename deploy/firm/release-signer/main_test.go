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

// The Rust verifier accepts release-v3-envelope.json (see release/tests.rs), so reproducing
// it byte for byte proves this signer uses the format and domain Setup expects.
func TestReproducesTheRustVerifiedFixture(t *testing.T) {
	want, err := os.ReadFile(fixtureDir + "release-v3-envelope.json")
	if err != nil {
		t.Fatal(err)
	}
	var env struct{ Manifest string }
	start := bytes.Index(want, []byte(`"manifest": `)) + len(`"manifest": `)
	end := bytes.LastIndex(want, []byte(",\n  \"signature\""))
	env.Manifest = string(want[start:end])
	key := ed25519.NewKeyFromSeed(bytes.Repeat([]byte{42}, ed25519.SeedSize))
	got, err := sign(key, "synthetic-release-test", []byte(env.Manifest))
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Fatalf("envelope differs from the fixture:\n%s", got)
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
	if _, err := sign(key, "k", []byte(`{"pad":"`+strings.Repeat("a", maxEnvelope)+`"}`)); err == nil {
		t.Fatal("oversized envelope accepted")
	}
}
