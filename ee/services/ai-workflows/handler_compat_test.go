package main

import (
	"context"
	"net/http"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/internal/modelpolicy"
	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/workflow"
)

// Keep the existing fixture and cross-tool tests driving the shared handler.
const rewriteWorkflow = string(modelpolicy.RewriteSelection)

type admissionGate = workflow.AdmissionGate

type grant struct{ token, firm, app, workflow string }

func (g grant) appGrant() workflow.Grant {
	return workflow.Grant{Firm: g.firm, Surface: modelpolicy.Surface(g.app), Workflow: modelpolicy.Workflow(g.workflow)}
}

type resolvedRewrite struct {
	firm       string
	connection modelpolicy.ConnectionRef
	generation string
	model      string
	route      string
	run        rewrite
}

type rewriteResult struct {
	SuggestedText string `json:"suggested_text"`
}

func newHandler(firm string, caller grant, revision string, model rewrite) http.Handler {
	return workflow.NewFixtureHandler(firm, caller.appGrant(), caller.token, revision, model)
}

func newPolicyHandler(firm string, gate *admissionGate, lookup func(context.Context, string) (grant, bool), policy *modelpolicy.Policy, resolve func(context.Context, string, modelpolicy.Execution) resolvedRewrite) http.Handler {
	var appLookup workflow.LookupGrant
	if lookup != nil {
		appLookup = func(ctx context.Context, token string) (workflow.Grant, bool) {
			g, ok := lookup(ctx, token)
			return g.appGrant(), ok
		}
	}
	var bind workflow.ResolveRewrite
	if resolve != nil {
		bind = func(ctx context.Context, firm string, ex modelpolicy.Execution) workflow.ResolvedRewrite {
			r := resolve(ctx, firm, ex)
			return workflow.ResolvedRewrite{Firm: r.firm, Connection: r.connection, Generation: r.generation, Model: r.model, Route: r.route, Run: r.run}
		}
	}
	return workflow.NewPolicyHandler(firm, gate, appLookup, policy, bind)
}
