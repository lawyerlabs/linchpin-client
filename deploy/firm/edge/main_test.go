package main

import "testing"

func TestConfiguration(t *testing.T) {
	for _, tc := range []struct {
		input string
		ok    bool
	}{
		{"", false}, {"staff\n", true}, {"recipient\nhttp://10.2.0.4:8080\n", true},
		{"recipient\n", false}, {"staff\nhttp://10.2.0.4:8080\n", false},
		{"recipient\nhttp://127.0.0.1:8080\n", false},
		{"recipient\nhttp://10.2.0.4:8080/path\n", false},
		{"recipient\nhttp://user:pass@10.2.0.4:8080\n", false},
		{"staff\nextra\n", false},
	} {
		_, err := parseConfig([]byte(tc.input))
		if (err == nil) != tc.ok {
			t.Errorf("input %q: unexpected result %v", tc.input, err)
		}
	}
}
