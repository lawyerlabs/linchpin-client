package main

import (
	"bytes"
	"encoding/json"
	"strings"
	"testing"
)

func rows() []image {
	var result []image
	for i, role := range roles {
		result = append(result, image{role, "ghcr.io/lawyerlabs/linchpin/" + role + "@sha256:" + strings.Repeat(string(rune('a'+i)), 64)})
	}
	return result
}

func TestSigningAcceptsOnlyMeasuredCanonicalRows(t *testing.T) {
	valid, _ := json.Marshal(rows())
	envelope, err := sign(bytes.NewReader(valid))
	if err != nil || !json.Valid(envelope) {
		t.Fatalf("valid rows: %v", err)
	}
	invalid := [][]byte{[]byte(`[]`), append(valid, []byte(` {}`)...), bytes.Repeat([]byte(" "), maxInput+1)}
	swapped := rows()
	swapped[0], swapped[1] = swapped[1], swapped[0]
	b, _ := json.Marshal(swapped)
	invalid = append(invalid, b)
	duplicate := rows()
	duplicate[1].Reference = strings.Replace(duplicate[1].Reference, strings.Repeat("b", 64), strings.Repeat("a", 64), 1)
	b, _ = json.Marshal(duplicate)
	invalid = append(invalid, b)
	tagged := rows()
	tagged[0].Reference = strings.Replace(tagged[0].Reference, "@sha256:", ":latest@sha256:", 1)
	b, _ = json.Marshal(tagged)
	invalid = append(invalid, b)
	invalid = append(invalid, []byte(strings.Replace(string(valid), `"role":`, `"unexpected":1,"role":`, 1)))
	invalid = append(invalid, []byte(strings.Replace(string(valid), `"role":`, `"role":"linchpin-web","role":`, 1)))
	for _, input := range invalid {
		if _, err := sign(bytes.NewReader(input)); err == nil {
			t.Fatalf("accepted invalid input: %.100s", input)
		}
	}
}
