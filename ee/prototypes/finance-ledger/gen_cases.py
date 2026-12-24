#!/usr/bin/env python3
"""PROTOTYPE. Writes cases.json: synthetic ledger cases that both the Go and Rust runners execute."""
import json, random, datetime as dt
R = random.Random(110111)
cases = []
def acct(ref, code, typ, parent=None, name=None):
    return {"op": "account", "as": ref, "code": code, "name": name or f"Account {code}", "type": typ, "parent": parent}
BASE = [acct("cash", "1000", "ASSET"), acct("ar", "1110", "ASSET"), acct("hst", "2210", "LIABILITY"),
        acct("eq", "3000", "EQUITY"), acct("fees", "4000", "REVENUE"), acct("rent", "5000", "EXPENSE")]
def dr(a, v, **k): return {"acct": a, "dr": v, "cr": "0", **k}
def cr(a, v, **k): return {"acct": a, "dr": "0", "cr": v, **k}
def draft(ref, date, *lines): return {"op": "draft", "as": ref, "date": date, "lines": list(lines)}
def post(ref, reason="approved"): return {"op": "post", "ref": ref, "reason": reason}
def void(ref, date, reason="error", as_=None): return {"op": "void", "ref": ref, "date": date, "reason": reason, "as": as_ or ref + "_rev"}
def close(d): return {"op": "close", "date": d}
def reopen(d=None): return {"op": "reopen", "date": d}
def trial(d="2026-12-31"): return {"op": "trial", "date": d}
def entry(ref): return {"op": "entry", "ref": ref}
def simple(ref, date, amt): return draft(ref, date, dr("cash", amt), cr("fees", amt))
def case(name, *steps, base=True): cases.append({"name": name, "steps": (BASE if base else []) + list(steps)})

case("post_and_trial", simple("a", "2026-01-10", "100.00"), trial(), post("a"), entry("a"), trial(), trial("2026-01-09"), trial("2026-01-10"))
case("multi_line_hst", draft("a", "2026-01-10", dr("ar", "1130.00"), cr("fees", "1000.00"), cr("hst", "130.00")), post("a"), trial())
case("refused_entries",
     draft("x1", "2026-01-10", dr("cash", "100.00"), cr("fees", "99.99")),
     draft("x2", "2026-01-10"),
     draft("x3", "2026-01-10", {"acct": "cash", "dr": "5", "cr": "5"}, cr("fees", "5")),
     draft("x4", "2026-01-10", dr("cash", "-5"), cr("fees", "-5")),
     draft("x5", "2026-01-10", dr("cash", "0"), cr("fees", "0")),
     draft("x6", "2026-01-10", dr("cash", "1", currency="usd"), cr("fees", "1")),
     draft("x7", "2026-01-10", dr("cash", "1", currency="US"), cr("fees", "1")),
     draft("x8", "2026-01-10", dr("cash", "1", rate="1.2"), cr("fees", "1")),
     draft("x9", "2026-01-10", dr("cash", "1", currency="USD", rate="-1"), cr("fees", "1")),
     draft("x10", "2026-01-10", dr("cash", "1", currency="USD", rate="1.12345678901"), cr("fees", "1.12")),
     draft("x11", "2026-01-10", dr("cash", "0.01", currency="USD", rate="0.1"), cr("fees", "0.01", currency="USD", rate="0.1")),
     trial())
case("post_states", simple("a", "2026-01-10", "10"), post("a", "  "), post("a"), post("a"), void("a", "2026-01-11"), post("a"), entry("a"), trial())
case("void", simple("a", "2026-01-10", "250.55"), void("a", "2026-01-12"), post("a"), void("a", "2026-01-12"), entry("a"), entry("a_rev"),
     trial("2026-01-11"), trial("2026-01-12"), void("a", "2026-01-12", as_="again"), void("a_rev", "2026-01-12"), trial())
case("void_blank_reason_and_early_date", simple("a", "2026-01-10", "1"), post("a"), void("a", "2026-01-05", reason=""), entry("a_rev"), trial("2026-01-07"), trial())
case("void_foreign", draft("a", "2026-01-10", dr("cash", "10.01", currency="USD", rate="1.3333333333"), cr("fees", "10.01", currency="USD", rate="1.3333333333")),
     post("a"), void("a", "2026-02-01"), entry("a"), entry("a_rev"), trial("2026-01-31"), trial())
case("closed_period", simple("a", "2026-01-31", "10"), simple("b", "2026-02-01", "20"), simple("c", "2026-01-15", "40"), post("c"),
     close("2026-01-31"), post("a"), post("b"), simple("d", "2026-01-31", "5"), simple("e", "2026-02-01", "5"),
     void("c", "2026-02-02"), void("b", "2026-01-31"), entry("b"), trial(), close("2026-01-30"), close("2026-01-31"),
     reopen("2026-01-31"), reopen("2026-01-20"), post("a"), void("c", "2026-02-02"), reopen(), reopen(), void("c", "2026-02-02"), trial())
case("inactive_account", simple("a", "2026-01-10", "10"), simple("b", "2026-01-10", "7"), post("a"), {"op": "deactivate", "ref": "fees"},
     simple("c", "2026-01-10", "10"), post("b"), void("a", "2026-01-11"), entry("a"), trial())
case("account_rules", acct("dup", "1000", "ASSET"), acct("bad", "1", "OTHER"), acct("blank", " ", "ASSET"), acct("trim", " 1500 ", "ASSET"),
     acct("max", "1" * 20, "ASSET"), acct("long", "1" * 21, "ASSET"), acct("kid", "1010", "ASSET", parent="cash"))
case("code_order", *[acct(f"k{i}", c, "ASSET") for i, c in enumerate(["1000", "1000-A", "1000a", "1000B", "A100", "a100", "999", "1000 1", "É10"])], acct("eq", "3000", "EQUITY"),
     draft("a", "2026-01-10", *[dr(f"k{i}", "1") for i in range(9)], cr("eq", "9")), post("a"), trial(), base=False)
case("fx_half_cent", *[s for i, (amt, rate) in enumerate([("0.01", "1.5"), ("0.01", "0.5"), ("0.05", "0.1"), ("1.00", "1.005"), ("1.00", "1.0049999999"),
     ("1.00", "1.015"), ("1.00", "1.025"), ("3.33", "1.3333333333"), ("999999999.99", "1.9999999999")])
     for s in (draft(f"f{i}", "2026-03-01", dr("cash", amt, currency="USD", rate=rate), cr("fees", amt, currency="USD", rate=rate)), post(f"f{i}"), entry(f"f{i}"))], trial())
case("fx_split_does_not_balance", draft("a", "2026-01-10", dr("ar", "0.03", currency="USD", rate="1.5"), *[cr("fees", "0.01", currency="USD", rate="1.5")] * 3))
case("sub_cent", draft("a", "2026-01-10", dr("cash", "10.125"), cr("fees", "10.125")), draft("b", "2026-01-10", dr("cash", "10.120"), cr("fees", "10.12")),
     draft("c", "2026-01-10", dr("cash", "0.123456789"), cr("fees", "0.123456789")), post("a"), post("b"), trial())
case("zero_decimal_currency", draft("a", "2026-01-10", dr("cash", "1000", currency="JPY", rate="0.0093"), cr("fees", "1000", currency="JPY", rate="0.0093")), post("a"), trial())
case("large_amounts", simple("a", "2026-01-10", "90000000000000.01"), post("a"), trial(), simple("b", "2026-01-10", "100000000000000000.00"), post("b"), trial())
case("tax_fixed", *[{"op": "tax", "qty": q, "price": p, "disc": d, "rate": r} for q, p, d, r in [
     ("1", "0.05", "0", "13"), ("1", "1.50", "0", "13"), ("1", "11.50", "0", "13"), ("1", "0.125", "0", "13"), ("1", "2.675", "0", "0"), ("3", "33.333333", "0", "13"),
     ("0.1", "450", "0", "13"), ("1.234567", "375.12345678", "12.5", "13"), ("2", "0.10", "33.33", "5"), ("1", "100", "100", "13"), ("7", "19.99", "10", "14.98"), ("1", "-0.125", "0", "13"), ("-1", "11.50", "0", "13")]])
case("tax_random", {"op": "tax_batch", "rows": [[f"{R.randint(1, 50_000_000)/1e6:.6f}", f"{R.randint(0, 10**12)/1e8:.8f}" if i % 2 else f"{R.randint(0, 200000)/1000:.3f}",
     f"{R.choice([0, 0, 500, 1000, 1250, R.randint(0, 10000)])/100:.2f}", R.choice(["0", "5", "13", "14.98", "15"])] for i in range(20000)]})

# A long random year. Refusals are expected and are compared too.
steps, live, day = [], [], dt.date(2026, 1, 1)
accts = ["cash", "ar", "hst", "eq", "fees", "rent"]
for i in range(400):
    day += dt.timedelta(days=R.choice([0, 0, 1, 1, 2]))
    ref = f"r{i}"; n = R.randint(1, 5); parts = [R.randint(1, 500000) for _ in range(n)]
    d = str(day - dt.timedelta(days=R.choice([0, 0, 0, 40])))
    fx = {"currency": "USD", "rate": f"{R.randint(12000000000, 15000000000)/1e10:.10f}"} if R.random() < .3 else {}
    c = lambda v: f"{v//100}.{v%100:02d}"
    steps.append(draft(ref, d, dr(R.choice(accts), c(sum(parts)), **fx), *[cr(R.choice(accts), c(p), **fx) for p in parts]))
    if R.random() < .85: steps.append(post(ref)); live.append(ref)
    if live and R.random() < .15:
        v = R.choice(live); steps.append(void(v, str(day), as_=f"{v}_v{i}"))
    if i % 40 == 39: steps += [close(str(day - dt.timedelta(days=30))), trial(str(day)), trial("2027-12-31")]
case("random_year", *steps, trial("2027-12-31"))

case("race_same_entry", *[s for i in range(10) for s in (simple(f"a{i}", "2026-01-10", "10"), {"op": "race", "kind": "one_wins", "ops": [post(f"a{i}"), post(f"a{i}")]})], trial())
case("race_two_entries", *[s for i in range(10) for s in (simple(f"a{i}", "2026-01-10", "10"), simple(f"b{i}", "2026-01-10", "3"), {"op": "race", "kind": "all_win", "ops": [post(f"a{i}"), post(f"b{i}")]})], trial())
case("race_void_twice", *[s for i in range(10) for s in (simple(f"a{i}", "2026-01-10", "10"), post(f"a{i}"), {"op": "race", "kind": "one_wins", "ops": [void(f"a{i}", "2026-01-11", as_=f"p{i}"), void(f"a{i}", "2026-01-11", as_=f"q{i}")]})], trial())
case("race_create_numbers", {"op": "race", "kind": "all_win", "ops": [simple(f"n{i}", "2026-01-10", "1") for i in range(16)]}, {"op": "numbers"})
case("race_post_close", *[s for i in range(10) for s in (simple(f"a{i}", f"2026-{i+1:02d}-10", "10"), {"op": "race", "kind": "post_close", "ops": [post(f"a{i}"), close(f"2026-{i+1:02d}-28")]})])
json.dump(cases, open("cases.json", "w"), ensure_ascii=False)
print(len(cases), "cases", sum(len(c["steps"]) for c in cases), "steps")
