package main

import (
	"context"
	"flag"
	"log"
	"net/http"
	"os"
	"strings"
	"time"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/internal/modelpolicy"
	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/workflow"
)

type rewrite = workflow.Rewrite

func main() {
	live := flag.Bool("omniroute-test", false, "use approved OmniRoute routing for synthetic inputs only")
	flag.Parse()
	token := os.Getenv("AI_WORKFLOWS_TEST_TOKEN")
	if strings.TrimSpace(token) == "" {
		log.Fatal("AI_WORKFLOWS_TEST_TOKEN is required for the local test service")
	}
	revision := "test-revision"
	model := func(context.Context, string) (string, error) { return "Please reply by Friday.", nil }
	if *live {
		key := strings.TrimSpace(os.Getenv("KEY_OMNIROUTE"))
		if key == "" {
			log.Fatal("KEY_OMNIROUTE is required for the approved OmniRoute test mode")
		}
		revision = omniRouteTestRevision
		model = newOmniRouteRewrite(key, omniRouteEndpoint, nil)
	}
	caller := workflow.Grant{Firm: "test-firm", Surface: "test-caller", Workflow: modelpolicy.RewriteSelection}
	srv := &http.Server{
		Addr:         "127.0.0.1:8789",
		Handler:      workflow.NewFixtureHandler(caller.Firm, caller, token, revision, model),
		ReadTimeout:  5 * time.Second,
		WriteTimeout: 20 * time.Second,
		IdleTimeout:  10 * time.Second,
	}
	log.Print("synthetic AI workflow service listening on ", srv.Addr)
	log.Fatal(srv.ListenAndServe())
}
