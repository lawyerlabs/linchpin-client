package openroutertransport

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"sync/atomic"
	"testing"
)

func TestProbeReportsCompletionSeparatelyFromGenerationEvidence(t *testing.T) {
	for _, tc := range []struct {
		name, generation, wantCost string
		status                     int
		serving, withinBudget      bool
	}{
		{"matched", `{"data":{"id":"gen-probe","model":"z-ai/glm-5.3-flash","provider_name":"Fireworks","total_cost":0.0002}}`, "0.0002", 200, true, true},
		{"not available", `{"error":{"message":"sensitive provider error"}}`, "", 404, false, false},
		{"different provider and missing cost", `{"data":{"id":"gen-probe","model":"z-ai/glm-5.3-flash","provider_name":"Other"}}`, "", 200, false, false},
		{"mismatched generation", `{"data":{"id":"gen-other","model":"z-ai/glm-5.3-flash","provider_name":"Fireworks","total_cost":0}}`, "", 200, false, false},
		{"above ceiling", `{"data":{"id":"gen-probe","model":"z-ai/glm-5.3-flash","provider_name":"Fireworks","total_cost":0.02}}`, "0.02", 200, true, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			var completions, lookups atomic.Int32
			c := localClient(t, func(w http.ResponseWriter, r *http.Request) {
				w.Header().Set("Content-Type", "application/json")
				switch {
				case r.Method == "POST" && r.URL.RequestURI() == "/api/v1/chat/completions":
					completions.Add(1)
					var request struct {
						Messages []struct{ Role, Content string }
						Provider struct {
							MaxPrice map[string]string `json:"max_price"`
						}
					}
					if json.NewDecoder(r.Body).Decode(&request) != nil || request.Provider.MaxPrice["prompt"] == "" ||
						request.Provider.MaxPrice["completion"] == "" || request.Provider.MaxPrice["request"] != "0" ||
						len(request.Messages) != 2 || request.Messages[1].Content != syntheticSelection {
						t.Error("probe did not price-limit or use the fixed synthetic selection")
					}
					fmt.Fprint(w, strings.Replace(validReply, `"object":`, `"id":"gen-probe","usage":{"prompt_tokens":30,"completion_tokens":10,"total_tokens":40},"object":`, 1))
				case r.Method == "GET" && r.URL.RequestURI() == "/api/v1/generation?id=gen-probe":
					lookups.Add(1)
					w.WriteHeader(tc.status)
					fmt.Fprint(w, tc.generation)
				default:
					t.Error("unexpected SDK request")
					w.WriteHeader(500)
				}
			})
			got, err := c.Probe(context.Background(), syntheticKey, syntheticRoute)
			if err != nil || !got.Completed || !got.SelectedRoute || !got.TokenCap ||
				got.ServingProvider != tc.serving || got.CostUSD != tc.wantCost || got.WithinBudget != tc.withinBudget ||
				completions.Load() != 1 || lookups.Load() != 1 {
				t.Fatalf("incorrect or repeated probe evidence: %+v; completion calls %d, lookups %d; %v", got, completions.Load(), lookups.Load(), err)
			}
		})
	}
}
