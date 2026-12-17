// Command sign-local-fixture signs disposable rehearsal data with a public test seed.
// It is not a release authority and must never be used for production.
package main

import (
	"bytes"
	"crypto/ed25519"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"strings"
)

const maxInput = 8192

var roles = [...]string{"linchpin-web", "auth", "share", "init", "backup", "tailscale"}

type image struct {
	Role      string `json:"role"`
	Reference string `json:"reference"`
}

func (i *image) UnmarshalJSON(raw []byte) error {
	d := json.NewDecoder(bytes.NewReader(raw))
	tok, err := d.Token()
	if err != nil || tok != json.Delim('{') {
		return errors.New("row must be an object")
	}
	seen := map[string]bool{}
	for d.More() {
		tok, err = d.Token()
		if err != nil {
			return err
		}
		key, ok := tok.(string)
		if !ok || seen[key] {
			return errors.New("invalid or duplicate field")
		}
		seen[key] = true
		switch key {
		case "role":
			err = d.Decode(&i.Role)
		case "reference":
			err = d.Decode(&i.Reference)
		default:
			return errors.New("unknown field")
		}
		if err != nil {
			return err
		}
	}
	if _, err = d.Token(); err != nil {
		return err
	}
	if !seen["role"] || !seen["reference"] {
		return errors.New("missing field")
	}
	return nil
}

func sign(input io.Reader) ([]byte, error) {
	raw, err := io.ReadAll(io.LimitReader(input, maxInput+1))
	if err != nil {
		return nil, err
	}
	if len(raw) > maxInput {
		return nil, errors.New("input too large")
	}
	var images []image
	if err = json.Unmarshal(raw, &images); err != nil {
		return nil, err
	}
	if len(images) != len(roles) {
		return nil, errors.New("expected six roles")
	}
	digests := map[string]bool{}
	for n, role := range roles {
		ref := images[n].Reference
		prefix := "ghcr.io/lawyerlabs/linchpin/" + role + "@sha256:"
		if images[n].Role != role || !strings.HasPrefix(ref, prefix) {
			return nil, errors.New("invalid role or repository")
		}
		digest := strings.TrimPrefix(ref, prefix)
		if len(digest) != 64 || strings.Trim(digest, "0123456789abcdef") != "" || digests[digest] {
			return nil, errors.New("invalid or duplicate digest")
		}
		digests[digest] = true
	}
	manifest, err := json.Marshal(struct {
		Schema      int     `json:"schema"`
		Product     string  `json:"product"`
		ReleaseID   string  `json:"release_id"`
		Revision    int     `json:"revision"`
		ReleaseType string  `json:"release_type"`
		State       string  `json:"state"`
		Images      []image `json:"images"`
	}{2, "linchpin", "synthetic-local-rehearsal", 1, "feature", "published", images})
	if err != nil {
		return nil, err
	}
	seed := bytes.Repeat([]byte{42}, ed25519.SeedSize)
	message := append([]byte("linchpin-release-v2\x00"), manifest...)
	signature := base64.StdEncoding.EncodeToString(ed25519.Sign(ed25519.NewKeyFromSeed(seed), message))
	return json.Marshal(struct {
		KeyID     string          `json:"key_id"`
		Manifest  json.RawMessage `json:"manifest"`
		Signature string          `json:"signature"`
	}{"synthetic-release-test", manifest, signature})
}

func main() {
	envelope, err := sign(os.Stdin)
	if err != nil {
		fmt.Fprintln(os.Stderr, "fixture signing rejected:", err)
		os.Exit(1)
	}
	if _, err := os.Stdout.Write(envelope); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
