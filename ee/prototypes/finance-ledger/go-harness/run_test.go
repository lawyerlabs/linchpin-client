//go:build integration

// PROTOTYPE. Runs cases.json through the real Go ledger. Copy to ee/finance/internal/ledgerproto/.
package ledgerproto

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"sort"
	"sync"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/jackc/pgx/v5"
	"github.com/lawyerlabs/linchpin/ee/finance/internal/accounting"
	"github.com/lawyerlabs/linchpin/ee/finance/internal/invoicing"
	"github.com/lawyerlabs/linchpin/internal/database"
	"github.com/lawyerlabs/linchpin/internal/testutil"
	"github.com/lawyerlabs/linchpin/pkg/moduleapi"
	"github.com/shopspring/decimal"
	"github.com/stretchr/testify/require"
)

type M = map[string]any
type line struct{ Acct, Dr, Cr, Currency, Rate string }
type step struct {
	Op, As, Ref, Code, Name, Type, Reason, Kind string
	Parent, Date                               *string
	Lines                                      []line
	Qty, Price, Disc, Rate                     string
	Rows                                       [][]string
	Ops                                        []step
}
type tcase struct {
	Name  string
	Steps []step
}
type world struct {
	svc              *accounting.Service
	schema, tid, uid string
	mu               sync.Mutex
	ids              map[string]string
	codes            map[string]string // account id -> code
	entries          []string
}

func d(s string) decimal.Decimal {
	if s == "" {
		return decimal.Zero
	}
	return decimal.RequireFromString(s)
}
func day(s *string) time.Time {
	t, err := time.Parse("2006-01-02", *s)
	if err != nil {
		panic(err)
	}
	return t
}
func fail(err error) M {
	c := "other"
	switch {
	case errors.Is(err, accounting.ErrPeriodLocked):
		c = "locked"
	case errors.Is(err, accounting.ErrStateConflict):
		c = "conflict"
	case errors.Is(err, accounting.ErrConcurrencyConflict):
		c = "concurrency"
	case errors.Is(err, accounting.ErrInvalidInput):
		c = "invalid"
	case errors.Is(err, accounting.ErrNotFound):
		c = "not_found"
	}
	return M{"ok": false, "err": c, "msg": err.Error()}
}
func (w *world) id(ref string) (string, bool) { w.mu.Lock(); defer w.mu.Unlock(); v, ok := w.ids[ref]; return v, ok }
func (w *world) set(ref, id string)           { w.mu.Lock(); defer w.mu.Unlock(); w.ids[ref] = id }

func tax(q, p, disc, r string) []string {
	l := invoicing.InvoiceLine{Quantity: d(q), UnitPrice: d(p), DiscountPercent: d(disc), TaxRate: d(r)}
	l.Calculate()
	return []string{l.LineSubtotal.String(), l.LineTax.String(), l.LineTotal.String()}
}

func (w *world) run(ctx context.Context, s step) M {
	noRef := M{"ok": false, "err": "no_ref"}
	switch s.Op {
	case "account":
		var parent *string
		if s.Parent != nil {
			p, _ := w.id(*s.Parent)
			parent = &p
		}
		a, err := w.svc.CreateAccount(ctx, w.schema, w.tid, &accounting.CreateAccountRequest{Code: s.Code, Name: s.Name, AccountType: accounting.AccountType(s.Type), ParentID: parent})
		if err != nil {
			return fail(err)
		}
		w.set(s.As, a.ID)
		w.mu.Lock()
		w.codes[a.ID] = a.Code
		w.mu.Unlock()
		return M{"ok": true, "code": a.Code}
	case "deactivate":
		id, _ := w.id(s.Ref)
		if _, err := w.svc.DeactivateAccount(ctx, w.schema, w.tid, id); err != nil {
			return fail(err)
		}
		return M{"ok": true}
	case "draft":
		req := &accounting.CreateJournalEntryRequest{EntryDate: day(s.Date), Description: "entry " + s.As, UserID: w.uid}
		for _, l := range s.Lines {
			id, _ := w.id(l.Acct)
			req.Lines = append(req.Lines, accounting.CreateJournalEntryLineReq{AccountID: id, DebitAmount: d(l.Dr), CreditAmount: d(l.Cr), Currency: l.Currency, ExchangeRate: d(l.Rate)})
		}
		e, err := w.svc.CreateJournalEntry(ctx, w.schema, w.tid, req)
		if err != nil {
			return fail(err)
		}
		w.set(s.As, e.ID)
		return M{"ok": true, "number": e.EntryNumber}
	case "post":
		id, ok := w.id(s.Ref)
		if !ok {
			return noRef
		}
		if err := w.svc.PostJournalEntry(ctx, w.schema, w.tid, id, w.uid, s.Reason); err != nil {
			return fail(err)
		}
		return M{"ok": true}
	case "void":
		id, ok := w.id(s.Ref)
		if !ok {
			return noRef
		}
		e, err := w.svc.VoidJournalEntryAt(ctx, w.schema, w.tid, id, w.uid, s.Reason, day(s.Date))
		if err != nil {
			return fail(err)
		}
		w.set(s.As, e.ID)
		return M{"ok": true, "number": e.EntryNumber}
	case "close":
		if _, err := w.svc.ClosePeriod(ctx, w.schema, w.tid, w.uid, day(s.Date), ""); err != nil {
			return fail(err)
		}
		return M{"ok": true}
	case "reopen":
		var dt *time.Time
		if s.Date != nil {
			t := day(s.Date)
			dt = &t
		}
		if _, err := w.svc.ReopenPeriod(ctx, w.schema, w.tid, w.uid, dt, ""); err != nil {
			return fail(err)
		}
		return M{"ok": true}
	case "trial":
		tb, err := w.svc.GetTrialBalance(ctx, w.schema, w.tid, w.uid, day(s.Date))
		if err != nil {
			return fail(err)
		}
		rows := [][]string{}
		for _, a := range tb.Accounts {
			rows = append(rows, []string{a.AccountCode, a.DebitBalance.String(), a.CreditBalance.String(), a.NetBalance.String()})
		}
		return M{"ok": true, "rows": rows, "debits": tb.TotalDebits.String(), "credits": tb.TotalCredits.String(), "balanced": tb.IsBalanced}
	case "entry":
		id, ok := w.id(s.Ref)
		if !ok {
			return noRef
		}
		e, err := w.svc.GetJournalEntry(ctx, w.schema, w.tid, w.uid, id)
		if err != nil {
			return fail(err)
		}
		rows := [][]string{}
		for _, l := range e.Lines {
			rows = append(rows, []string{w.codes[l.AccountID], l.DebitAmount.String(), l.CreditAmount.String(), l.Currency, l.ExchangeRate.String(), l.BaseDebit.String(), l.BaseCredit.String()})
		}
		sort.Slice(rows, func(i, j int) bool { a, _ := json.Marshal(rows[i]); b, _ := json.Marshal(rows[j]); return string(a) < string(b) })
		return M{"ok": true, "number": e.EntryNumber, "status": string(e.Status), "date": e.EntryDate.Format("2006-01-02"), "desc": e.Description, "reference": e.Reference, "source": e.SourceType, "lines": rows}
	case "numbers":
		es, err := w.svc.ListJournalEntries(ctx, w.schema, w.tid, w.uid, 1000)
		if err != nil {
			return fail(err)
		}
		ns := []string{}
		for _, e := range es {
			ns = append(ns, e.EntryNumber)
		}
		sort.Strings(ns)
		return M{"ok": true, "numbers": ns}
	case "tax":
		return M{"ok": true, "amounts": tax(s.Qty, s.Price, s.Disc, s.Rate)}
	case "tax_batch":
		out := [][]string{}
		for _, r := range s.Rows {
			out = append(out, tax(r[0], r[1], r[2], r[3]))
		}
		return M{"ok": true, "amounts": out}
	case "race":
		res := make([]M, len(s.Ops))
		start := make(chan struct{})
		var wg sync.WaitGroup
		for i := range s.Ops {
			wg.Add(1)
			go func() { defer wg.Done(); <-start; res[i] = w.run(ctx, s.Ops[i]) }()
		}
		close(start)
		wg.Wait()
		ok, errs := 0, []string{}
		for _, r := range res {
			if r["ok"] == true {
				ok++
			} else {
				errs = append(errs, r["err"].(string))
			}
		}
		pass := false
		switch s.Kind {
		case "one_wins":
			pass = ok == 1
		case "all_win":
			pass = ok == len(res)
		case "post_close":
			pass = res[1]["ok"] == true && (res[0]["ok"] == true || res[0]["err"] == "locked")
		}
		return M{"ok": pass, "msg": errs}
	}
	panic("unknown op " + s.Op)
}

func TestCases(t *testing.T) {
	raw, err := os.ReadFile(os.Getenv("CASES"))
	require.NoError(t, err)
	var cases []tcase
	require.NoError(t, json.Unmarshal(raw, &cases))
	pool := testutil.SetupTestDB(t)
	db, err := database.NewGormDBFromPool(t.Context(), pool)
	require.NoError(t, err)
	mods := map[string]moduleapi.Module{"finance": {ID: "finance", TenantMigrations: os.DirFS("../../migrations")}}
	out := M{}
	var spent time.Duration
	for _, c := range cases {
		tn := testutil.CreateTestTenant(t, pool, func(ctx context.Context, tx pgx.Tx, schema string) error {
			return database.MigrateTenantSchema(ctx, tx, schema, mods)
		})
		uid := testutil.CreateTestUser(t, pool, uuid.NewString()+"@example.invalid")
		testutil.AddUserToTenant(t, pool, tn.ID, uid, "owner")
		w := &world{svc: accounting.NewServiceWithRepository(accounting.NewGORMRepository(db)), schema: tn.SchemaName, tid: tn.ID, uid: uid, ids: map[string]string{}, codes: map[string]string{}}
		rs := []M{}
		begin := time.Now()
		for _, s := range c.Steps {
			rs = append(rs, w.run(t.Context(), s))
		}
		spent += time.Since(begin)
		out[c.Name] = rs
	}
	b, err := json.Marshal(out)
	require.NoError(t, err)
	require.NoError(t, os.WriteFile(os.Getenv("OUT"), b, 0o644))
	t.Logf("cases took %s without setup", spent)
}
