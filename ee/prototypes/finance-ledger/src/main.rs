//! PROTOTYPE runner: executes cases.json against the Rust ledger. Usage: <cases.json> <out.json> <scratch dir>
mod ledger;
mod money;
use chrono::NaiveDate;
use ledger::{Error, Ledger, NewLine, number};
use money::{CENTS, PERCENT, PRICE, QTY, RATE};
use rust_decimal::{Decimal, RoundingStrategy::MidpointAwayFromZero};
use serde_json::{Value, json};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{Barrier, Mutex}, time::{Duration, Instant}};

struct World {
    path: PathBuf,
    ids: Mutex<HashMap<String, i64>>,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn date(v: &Value) -> NaiveDate {
    s(v, "date").parse().expect("date")
}
fn fail(e: Error) -> Value {
    let class = match &e {
        Error::Invalid(_) => "invalid",
        Error::Conflict(_) => "conflict",
        Error::Locked(_) => "locked",
        Error::NotFound => "not_found",
        Error::Db(_) => "other",
    };
    json!({"ok": false, "err": class, "msg": format!("{e:?}")})
}
fn done<T>(r: Result<T, Error>, f: impl FnOnce(T) -> Value) -> Value {
    r.map_or_else(fail, |v| {
        let mut out = f(v);
        out["ok"] = json!(true);
        out
    })
}
fn tax(q: &str, p: &str, d: &str, r: &str) -> Result<Value, Error> {
    let [a, b, c] = money::invoice_line(money::parse(q, QTY)?, money::parse(p, PRICE)?, money::parse(d, PERCENT)?, money::parse(r, PERCENT)?)?;
    Ok(json!([money::text(a, CENTS), money::text(b, CENTS), money::text(c, CENTS)]))
}
/// The same line with rust_decimal, as a cross-check of money.rs.
fn tax_decimal(q: &str, p: &str, d: &str, r: &str) -> Value {
    let n = |x: &str| Decimal::from_str_exact(x).expect("decimal");
    let gross = n(q) * n(p);
    let sub = (gross - gross * n(d) / Decimal::ONE_HUNDRED).round_dp_with_strategy(2, MidpointAwayFromZero);
    let tax = (sub * n(r) / Decimal::ONE_HUNDRED).round_dp_with_strategy(2, MidpointAwayFromZero);
    let t = |x: Decimal| x.normalize().to_string();
    json!([t(sub), t(tax), t(sub + tax)])
}

impl World {
    fn id(&self, k: &str) -> Option<i64> {
        self.ids.lock().unwrap().get(k).copied()
    }
    fn set(&self, k: &str, id: i64) {
        self.ids.lock().unwrap().insert(k.into(), id);
    }
    fn codes(&self, l: &Ledger) -> HashMap<i64, String> {
        let mut q = l.raw().prepare("SELECT id, code FROM accounts").unwrap();
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<Result<_, _>>().unwrap()
    }
    fn run(&self, l: &mut Ledger, v: &Value) -> Value {
        let target = if v["ref"].is_string() {
            match self.id(s(v, "ref")) {
                Some(id) => id,
                None => return json!({"ok": false, "err": "no_ref"}),
            }
        } else {
            0
        };
        match s(v, "op") {
            "account" => done(l.create_account(s(v, "code"), s(v, "name"), s(v, "type"), v["parent"].as_str().and_then(|p| self.id(p))), |id| {
                self.set(s(v, "as"), id);
                json!({"code": s(v, "code").trim()})
            }),
            "deactivate" => done(l.deactivate_account(target), |()| json!({})),
            "draft" => {
                let raw = v["lines"].as_array().unwrap();
                let lines: Vec<_> = raw
                    .iter()
                    .map(|x| NewLine { account: self.id(s(x, "acct")).unwrap_or(0), debit: s(x, "dr"), credit: s(x, "cr"), currency: s(x, "currency"), rate: s(x, "rate") })
                    .collect();
                done(l.create_draft(date(v), &format!("entry {}", s(v, "as")), &lines), |c| {
                    self.set(s(v, "as"), c.id);
                    json!({"number": number(c.number)})
                })
            }
            "post" => done(l.post(target, s(v, "reason")), |()| json!({})),
            "void" => done(l.void(target, date(v), s(v, "reason")), |c| {
                self.set(s(v, "as"), c.id);
                json!({"number": number(c.number)})
            }),
            "close" => done(l.close_period(date(v)), |()| json!({})),
            "reopen" => done(l.reopen_period(v["date"].as_str().map(|d| d.parse().unwrap())), |()| json!({})),
            "trial" => done(l.trial_balance(date(v)), |rows| {
                let sum = |f: fn(&ledger::Balance) -> i64| rows.iter().map(f).sum::<i64>();
                let (d, c) = (sum(|b| b.debit), sum(|b| b.credit));
                let t = |x| money::text(x, CENTS);
                json!({"rows": rows.iter().map(|b| json!([b.code, t(b.debit), t(b.credit), t(b.net)])).collect::<Vec<_>>(), "debits": t(d), "credits": t(c), "balanced": d == c})
            }),
            "entry" => done(l.entry(target), |e| {
                let codes = self.codes(l);
                let t = |x| money::text(x, CENTS);
                let mut lines: Vec<_> = e
                    .lines
                    .iter()
                    .map(|x| json!([codes[&x.account], t(x.debit), t(x.credit), x.currency, money::text(x.rate, RATE), t(x.base_debit), t(x.base_credit)]))
                    .collect();
                lines.sort_by_key(Value::to_string);
                json!({"number": number(e.number), "status": e.status, "date": e.date.to_string(), "desc": e.description, "reference": e.reference, "source": e.source, "lines": lines})
            }),
            "numbers" => {
                let mut q = l.raw().prepare("SELECT number FROM entries ORDER BY number").unwrap();
                let ns: Vec<String> = q.query_map([], |r| r.get(0).map(number)).unwrap().collect::<Result<_, _>>().unwrap();
                json!({"ok": true, "numbers": ns})
            }
            "tax" => done(tax(s(v, "qty"), s(v, "price"), s(v, "disc"), s(v, "rate")), |a| json!({"amounts": a})),
            "tax_batch" => {
                let mut mismatched = 0;
                let out: Result<Vec<_>, _> = v["rows"].as_array().unwrap().iter().map(|r| {
                    let c = |i: usize| r[i].as_str().unwrap();
                    let a = tax(c(0), c(1), c(2), c(3))?;
                    mismatched += usize::from(a != tax_decimal(c(0), c(1), c(2), c(3)));
                    Ok(a)
                }).collect();
                eprintln!("rust_decimal cross-check: {mismatched} mismatches");
                done(out, |a| json!({"amounts": a}))
            }
            "race" => {
                let ops = v["ops"].as_array().unwrap();
                let gate = Barrier::new(ops.len());
                // Each racer has its own connection. This is harsher than one service-owned writer.
                let res: Vec<Value> = std::thread::scope(|t| {
                    let hs: Vec<_> = ops.iter().map(|op| {
                        let gate = &gate;
                        t.spawn(move || {
                            let mut own = Ledger::open(&self.path).unwrap();
                            gate.wait();
                            self.run(&mut own, op)
                        })
                    }).collect();
                    hs.into_iter().map(|h| h.join().unwrap()).collect()
                });
                let ok = res.iter().filter(|r| r["ok"] == true).count();
                let errs: Vec<_> = res.iter().filter(|r| r["ok"] != true).map(|r| r["err"].clone()).collect();
                let pass = match s(v, "kind") {
                    "one_wins" => ok == 1,
                    "all_win" => ok == res.len(),
                    _ => res[1]["ok"] == true && (res[0]["ok"] == true || res[0]["err"] == "locked"),
                };
                json!({"ok": pass, "msg": errs})
            }
            op => panic!("unknown op {op}"),
        }
    }
}

/// Direct SQL that skips the Rust checks. The database must refuse every statement.
fn guards(dir: &Path) {
    let mut l = Ledger::create(&dir.join("guards.db")).unwrap();
    let a = l.create_account("1", "a", "ASSET", None).unwrap();
    let line = |d, c| NewLine { account: a, debit: d, credit: c, currency: "", rate: "" };
    let e = l.create_draft("2026-01-01".parse().unwrap(), "x", &[line("5", "0"), line("0", "5")]).unwrap();
    l.create_draft("2026-01-01".parse().unwrap(), "y", &[line("5", "0"), line("0", "5")]).unwrap();
    l.post(e.id, "ok").unwrap();
    for sql in [
        "UPDATE lines SET base_debit = 1 WHERE entry_id = 1", "DELETE FROM lines WHERE entry_id = 1", "DELETE FROM entries WHERE id = 1",
        "UPDATE entries SET date = '2020-01-01' WHERE id = 1", "UPDATE entries SET status = 'DRAFT' WHERE id = 1",
        "INSERT INTO lines(entry_id,account_id,debit,credit,currency,rate,base_debit,base_credit) VALUES(1,1,5,0,'CAD',1,5,0)",
        "INSERT INTO lines(entry_id,account_id,debit,credit,currency,rate,base_debit,base_credit) VALUES(2,1,5.5,0,'CAD',1,5,0)",
        "BEGIN; UPDATE lines SET base_debit = base_debit * 2 WHERE entry_id = 2; UPDATE entries SET status = 'POSTED' WHERE id = 2; COMMIT",
    ] {
        let r = l.raw().execute_batch(sql);
        println!("{} {sql}", r.map_or_else(|e| format!("refused  [{e}]").replace(sql, ""), |()| "ACCEPTED".into()));
        let _ = l.raw().execute_batch("ROLLBACK");
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = Path::new(&a[3]);
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    let cases: Value = serde_json::from_str(&std::fs::read_to_string(&a[1]).unwrap()).unwrap();
    let (mut out, mut spent) = (serde_json::Map::new(), Duration::ZERO);
    for c in cases.as_array().unwrap() {
        let path = dir.join(format!("{}.db", s(c, "name")));
        let mut l = Ledger::create(&path).unwrap();
        let w = World { path, ids: Mutex::default() };
        let t = Instant::now();
        let r: Vec<Value> = c["steps"].as_array().unwrap().iter().map(|st| w.run(&mut l, st)).collect();
        spent += t.elapsed();
        out.insert(s(c, "name").into(), r.into());
    }
    std::fs::write(&a[2], Value::Object(out).to_string()).unwrap();
    println!("cases took {spent:?} without setup");
    guards(dir);
}
