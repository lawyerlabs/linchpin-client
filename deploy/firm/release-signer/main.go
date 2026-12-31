// Command release-signer signs a firm release manifest (schema 3, 4 or 5) into the envelope that
// Setup verifies in apps/firm-setup/src/release.rs. Standard library only.
//
// The Ed25519 seed (base64) comes from LINCHPIN_RELEASE_SIGNING_KEY; it is never a flag,
// so it cannot appear in process listings or shell history. Usage:
//
//	(read -rs LINCHPIN_RELEASE_SIGNING_KEY; export LINCHPIN_RELEASE_SIGNING_KEY; release-signer -key-id release-20261218-b164cfbb manifest.json > envelope.json)
//
// With -app-plugin it signs an app plugin manifest instead, with the separate app plugin key, and
// writes only the signature that ee/services/plugins reads. With -app-package it signs the package of an
// app that a firm downloads separately, and writes the envelope that crates/app-package reads.
// Steps: docs/operations/release-signing-keys.md.
package main

import (
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"strconv"
	"strings"
)

const (
	domainV3     = "linchpin-release-v3\x00"
	domainV4     = "linchpin-release-v4\x00"
	domainV5     = "linchpin-release-v5\x00"
	domainApp    = "linchpin-app-plugin-v1\x00"
	domainPack   = "linchpin-app-package-v1\x00"
	appKeyPrefix = "app-plugin-"
	packPrefix   = "app-package-"
	maxEnvelope  = 16 * 1024 // must match MAX_ENVELOPE_BYTES in release.rs
	maxPackage   = 64 * 1024 // must match MAX_ENVELOPE_BYTES in crates/app-package
	seedEnvName  = "LINCHPIN_RELEASE_SIGNING_KEY"
	keyIDTrailer = 8 // hex characters of sha256(public key) that end every key id
)

// keyFromSeed decodes the base64 seed.
func keyFromSeed(b64 string) (ed25519.PrivateKey, error) {
	seed, err := base64.StdEncoding.DecodeString(strings.TrimSpace(b64))
	if err != nil || len(seed) != ed25519.SeedSize {
		return nil, errors.New("signing key must be a base64 Ed25519 seed (32 bytes)")
	}
	return ed25519.NewKeyFromSeed(seed), nil
}

// checkKeyID refuses a seed whose public key does not match the id's trailing fingerprint,
// so a wrong secret cannot produce an envelope that names a key it does not belong to.
func checkKeyID(keyID string, pub ed25519.PublicKey) error {
	sum := sha256.Sum256(pub)
	want := hex.EncodeToString(sum[:keyIDTrailer/2])
	if !strings.HasSuffix(keyID, "-"+want) {
		return fmt.Errorf("key id %q does not match the signing key (fingerprint %s)", keyID, want)
	}
	return nil
}

// sign returns the envelope. The manifest bytes are signed and embedded verbatim.
func sign(key ed25519.PrivateKey, keyID string, manifest []byte) ([]byte, error) {
	// Signed verbatim: surrounding whitespace is rejected, never silently trimmed.
	if !json.Valid(manifest) || manifest[0] != '{' || manifest[len(manifest)-1] != '}' {
		return nil, errors.New("manifest must be one JSON object with no surrounding whitespace")
	}
	domain, err := domainFor(manifest)
	if err != nil {
		return nil, err
	}
	return envelope(key, keyID, domain, "manifest", manifest, maxEnvelope)
}

// signPackage checks only the marks that tell a package from another file. The verifiers check the rest.
func signPackage(key ed25519.PrivateKey, keyID string, pack []byte) ([]byte, error) {
	var head struct {
		Schema       int
		HostContract int `json:"host_contract"`
		Service      *json.RawMessage
	}
	if err := json.Unmarshal(pack, &head); err != nil || head.Schema != 1 || head.HostContract == 0 || head.Service == nil ||
		pack[0] != '{' || pack[len(pack)-1] != '}' {
		return nil, errors.New("not an app package, or it has surrounding whitespace")
	}
	return envelope(key, keyID, domainPack, "package", pack, maxPackage)
}

func envelope(key ed25519.PrivateKey, keyID, domain, member string, manifest []byte, limit int) ([]byte, error) {
	signature := base64.StdEncoding.EncodeToString(ed25519.Sign(key, append([]byte(domain), manifest...)))
	idJSON, _ := json.Marshal(keyID)
	// Concatenated, not formatted into a template: the manifest must stay byte-exact, because
	// Setup verifies the signature over the raw bytes it reads back (release.rs RawValue).
	envelope := []byte("{\n  \"key_id\": ")
	envelope = append(envelope, idJSON...)
	envelope = append(envelope, ",\n  \""+member+"\": "...)
	envelope = append(envelope, manifest...)
	envelope = append(envelope, ",\n  \"signature\": "...)
	envelope = append(envelope, strconv.Quote(signature)...)
	envelope = append(envelope, "\n}\n"...)
	if len(envelope) > limit {
		return nil, fmt.Errorf("envelope is %d bytes; the limit is %d", len(envelope), limit)
	}
	return envelope, nil
}

// domainFor selects the signature domain from the manifest's top-level
// integer schema: 3, 4 or 5. Missing, duplicate, or any other schema is refused.
func domainFor(manifest []byte) (string, error) {
	dec := json.NewDecoder(strings.NewReader(string(manifest)))
	if _, err := dec.Token(); err != nil { // opening brace
		return "", errors.New("manifest must be one JSON object")
	}
	count, schema := 0, ""
	for dec.More() {
		tok, err := dec.Token()
		if err != nil {
			return "", err
		}
		key, ok := tok.(string)
		if !ok {
			return "", errors.New("manifest must be one JSON object")
		}
		var raw json.RawMessage
		if err := dec.Decode(&raw); err != nil {
			return "", err
		}
		if key == "schema" {
			count++
			schema = string(raw) // the exact token, so "3" and 3.0 are refused
		}
	}
	if count != 1 {
		return "", errors.New("manifest must carry exactly one schema")
	}
	switch schema {
	case "3":
		return domainV3, nil
	case "4":
		return domainV4, nil
	case "5":
		return domainV5, nil
	}
	return "", errors.New("unsupported manifest schema")
}

// signApp returns the base64url signature without a newline: the plugin service refuses one.
func signApp(key ed25519.PrivateKey, manifest []byte) ([]byte, error) {
	var head struct{ Type string }
	if err := json.Unmarshal(manifest, &head); err != nil || head.Type != "app" {
		return nil, errors.New("not an app plugin manifest")
	}
	signature := ed25519.Sign(key, append([]byte(domainApp), manifest...))
	return []byte(base64.RawURLEncoding.EncodeToString(signature)), nil
}

func run(app, pack bool, keyID string, args []string, seed string) ([]byte, error) {
	if keyID == "" || len(args) != 1 {
		return nil, errors.New("usage: release-signer [-app-plugin | -app-package] -key-id ID manifest.json")
	}
	if app != strings.HasPrefix(keyID, appKeyPrefix) || pack != strings.HasPrefix(keyID, packPrefix) {
		return nil, errors.New("each key signs only its own kind of file: app-plugin- with -app-plugin, app-package- with -app-package")
	}
	key, err := keyFromSeed(seed)
	if err != nil {
		return nil, err
	}
	if err := checkKeyID(keyID, key.Public().(ed25519.PublicKey)); err != nil {
		return nil, err
	}
	f, err := os.Open(args[0])
	if err != nil {
		return nil, err
	}
	defer f.Close()
	manifest, err := io.ReadAll(io.LimitReader(f, maxPackage+1))
	if err != nil {
		return nil, err
	}
	if len(manifest) > maxPackage || !pack && len(manifest) > maxEnvelope {
		return nil, errors.New("the file is too large")
	}
	if app {
		return signApp(key, manifest)
	}
	if pack {
		return signPackage(key, keyID, manifest)
	}
	return sign(key, keyID, manifest)
}

func main() {
	app := flag.Bool("app-plugin", false, "sign an app plugin manifest and write only the signature")
	pack := flag.Bool("app-package", false, "sign the package of a separate app and write the envelope")
	keyID := flag.String("key-id", "", "id of the trusted key")
	flag.Parse()
	out, err := run(*app, *pack, *keyID, flag.Args(), os.Getenv(seedEnvName))
	if err != nil {
		fmt.Fprintln(os.Stderr, "release-signer:", err)
		os.Exit(1)
	}
	if _, err := os.Stdout.Write(out); err != nil {
		fmt.Fprintln(os.Stderr, "release-signer:", err)
		os.Exit(1)
	}
}
