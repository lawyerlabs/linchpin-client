package openroutertransport

import (
	"context"
	"encoding/json"
	"fmt"
	"regexp"
	"time"

	"github.com/OpenRouterTeam/go-sdk/models/components"
)

// ProbeBudgetUSD is the maximum authorized charge for the operator test. The
// request's price filters are not a hard account limit: the operator must also
// enforce this ceiling on the dedicated credential before arming the test.
const ProbeBudgetUSD = 0.01

// ProbeResult contains only safe evidence. The response text and generation ID
// never leave this package. Missing evidence is not success or authorization.
type ProbeResult struct {
	Completed, SelectedRoute, ServingProvider, TokenCap, WithinBudget bool
	CostUSD                                                           string
}

var generationID = regexp.MustCompile(`^[A-Za-z0-9_-]{1,160}$`)

// Probe submits fixed text once, then makes at most one generation lookup for
// a completed, exactly matching model. It never retries either operation.
func (c *Client) Probe(ctx context.Context, key string, route Route) (ProbeResult, error) {
	ctx, cancel := context.WithTimeout(ctx, 25*time.Second)
	defer cancel()
	// Rates are USD per million text tokens. No media, tools, or per-request
	// fee; the short fixed prompt and completion cap keep the estimate low.
	price := &components.MaxPrice{Prompt: new("1"), Completion: new("1"), Request: new("0")}
	_, chat, err := c.send(ctx, key, route, syntheticSelection, price)
	if err != nil {
		return ProbeResult{}, err
	}
	result := ProbeResult{
		Completed:     true,
		SelectedRoute: route.matchesSelection(chat.OpenrouterMetadata),
		TokenCap:      chat.Usage != nil && chat.Usage.CompletionTokens > 0 && chat.Usage.CompletionTokens <= completionCap,
	}
	if !generationID.MatchString(chat.ID) {
		return result, nil
	}
	// Allow the generation record to become visible without polling.
	timer := time.NewTimer(2 * time.Second)
	defer timer.Stop()
	select {
	case <-ctx.Done():
		return result, nil
	case <-timer.C:
	}
	guard := &responseClient{http: c.http}
	generation, err := sdkClient(key, guard).Generations.GetGeneration(ctx, chat.ID)
	if err != nil || generation == nil || generation.Data.ID != chat.ID || generation.Data.Model != route.Model {
		return result, nil
	}
	provider := generation.Data.ProviderName
	result.ServingProvider = provider != nil && route.matchesProvider(*provider)
	// A missing amount must not be interpreted as the SDK's zero value.
	var evidence struct {
		Data struct {
			CostUSD *float64 `json:"total_cost"`
		} `json:"data"`
	}
	if json.Unmarshal(guard.body, &evidence) == nil && evidence.Data.CostUSD != nil && *evidence.Data.CostUSD >= 0 {
		result.CostUSD = fmt.Sprintf("%.10g", *evidence.Data.CostUSD)
		result.WithinBudget = *evidence.Data.CostUSD <= ProbeBudgetUSD
	}
	return result, nil
}
