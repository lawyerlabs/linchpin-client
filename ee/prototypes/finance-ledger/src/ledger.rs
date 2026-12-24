//! Ledger slice: accounts, draft, post, void, period close and trial balance.
use crate::money::{self, CENTS, RATE};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::{path::Path, time::Duration};

#[derive(Debug)]
pub enum Error {
    Invalid(String),
    Conflict(String),
    Locked(String),
    NotFound,
    Db(rusqlite::Error),
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Db(e)
    }
}
type Res<T> = Result<T, Error>;
fn invalid<T>(m: impl Into<String>) -> Res<T> {
    Err(Error::Invalid(m.into()))
}
fn conflict<T>(m: impl Into<String>) -> Res<T> {
    Err(Error::Conflict(m.into()))
}

pub struct NewLine<'a> {
    pub account: i64,
    pub debit: &'a str,
    pub credit: &'a str,
    pub currency: &'a str,
    pub rate: &'a str,
}
#[derive(Clone)]
pub struct Line {
    pub account: i64,
    pub debit: i64,
    pub credit: i64,
    pub currency: String,
    pub rate: i64,
    pub base_debit: i64,
    pub base_credit: i64,
}
pub struct Entry {
    pub number: i64,
    pub date: NaiveDate,
    pub description: String,
    pub reference: String,
    pub source: String,
    pub status: String,
    pub lines: Vec<Line>,
}
pub struct Balance {
    pub code: String,
    pub debit: i64,
    pub credit: i64,
    pub net: i64,
}
pub struct Created {
    pub id: i64,
    pub number: i64,
}

/// ISO 4217 currencies whose minor unit is not 1/100.
const NOT_TWO_DECIMALS: &[&str] = &[
    "BHD", "BIF", "CLF", "CLP", "DJF", "GNF", "IQD", "ISK", "JOD", "JPY", "KMF", "KRW", "KWD", "LYD", "OMR", "PYG", "RWF", "TND", "UGX", "UYI", "UYW", "VND", "VUV", "XAF", "XOF", "XPF",
];

pub struct Ledger {
    conn: Connection,
}

pub fn number(n: i64) -> String {
    format!("JE-{n:05}")
}

impl Ledger {
    pub fn create(path: &Path) -> Res<Self> {
        let l = Self::open(path)?;
        l.conn.execute_batch(include_str!("schema.sql"))?;
        Ok(l)
    }
    pub fn open(path: &Path) -> Res<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(10))?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")?;
        Ok(Self { conn })
    }
    pub fn raw(&self) -> &Connection {
        &self.conn
    }

    /// Every write runs here. BEGIN IMMEDIATE takes the one write lock before the first read.
    fn write<T>(&mut self, f: impl FnOnce(&Transaction) -> Res<T>) -> Res<T> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    pub fn create_account(&mut self, code: &str, name: &str, kind: &str, parent: Option<i64>) -> Res<i64> {
        let (code, name) = (code.trim(), name.trim());
        if code.is_empty() || name.is_empty() || code.chars().count() > 20 {
            return invalid("code (at most 20 characters) and name are required");
        }
        if !["ASSET", "LIABILITY", "EQUITY", "REVENUE", "EXPENSE"].contains(&kind) {
            return invalid("unknown account type");
        }
        self.write(|tx| {
            if tx.query_row("SELECT 1 FROM accounts WHERE code=?", [code], |_| Ok(())).optional()?.is_some() {
                return conflict("account code is in use");
            }
            tx.execute("INSERT INTO accounts(code,name,kind,parent_id) VALUES(?,?,?,?)", params![code, name, kind, parent])?;
            Ok(tx.last_insert_rowid())
        })
    }

    pub fn deactivate_account(&mut self, id: i64) -> Res<()> {
        self.write(|tx| match tx.execute("UPDATE accounts SET active=0 WHERE id=?", [id])? {
            0 => Err(Error::NotFound),
            _ => Ok(()),
        })
    }

    pub fn create_draft(&mut self, date: NaiveDate, description: &str, lines: &[NewLine]) -> Res<Created> {
        self.write(|tx| {
            let base: String = tx.query_row("SELECT currency FROM settings", [], |r| r.get(0))?;
            let lines = lines.iter().map(|l| build_line(&base, l)).collect::<Res<Vec<_>>>()?;
            check_balance(&lines)?;
            require_active(tx, &lines)?;
            require_open(tx, date)?;
            insert_entry(tx, date, description, "", None, &lines)
        })
    }

    pub fn post(&mut self, id: i64, reason: &str) -> Res<()> {
        let reason = reason.trim();
        if reason.is_empty() {
            return invalid("post reason is required");
        }
        self.write(|tx| {
            let e = load(tx, id)?;
            if e.status != "DRAFT" {
                return conflict(format!("only draft entries can be posted, not {}", e.status));
            }
            check_balance(&e.lines)?;
            require_open(tx, e.date)?;
            require_active(tx, &e.lines)?;
            tx.execute("UPDATE entries SET status='POSTED', reason=? WHERE id=?", params![reason, id])?;
            Ok(())
        })
    }

    /// Marks a posted entry void and posts a reversal. Both periods must be open.
    pub fn void(&mut self, id: i64, date: NaiveDate, reason: &str) -> Res<Created> {
        self.write(|tx| {
            let e = load(tx, id)?;
            if e.status != "POSTED" {
                return conflict(format!("only posted entries can be voided, not {}", e.status));
            }
            if e.source == "VOID" {
                return conflict("a reversal cannot be voided");
            }
            require_open(tx, e.date)?;
            require_open(tx, date)?;
            require_active(tx, &e.lines)?;
            let reversed: Vec<Line> = e
                .lines
                .iter()
                .cloned()
                .map(|l| Line { debit: l.credit, credit: l.debit, base_debit: l.base_credit, base_credit: l.base_debit, ..l })
                .collect();
            tx.execute("UPDATE entries SET status='VOIDED', void_reason=? WHERE id=?", params![reason, id])?;
            let description = format!("Reversal of {}: {reason}", number(e.number));
            let r = insert_entry(tx, date, &description, &number(e.number), Some(id), &reversed)?;
            tx.execute("UPDATE entries SET status='POSTED' WHERE id=?", [r.id])?;
            Ok(r)
        })
    }

    pub fn close_period(&mut self, to: NaiveDate) -> Res<()> {
        self.write(|tx| {
            let before = lock_date(tx)?;
            if before.is_some_and(|b| to < b) {
                return conflict("close cannot move the lock date back; reopen first");
            }
            set_lock(tx, "CLOSE", before, Some(to))
        })
    }

    pub fn reopen_period(&mut self, to: Option<NaiveDate>) -> Res<()> {
        self.write(|tx| {
            let Some(before) = lock_date(tx)? else { return conflict("no closed period to reopen") };
            if to.is_some_and(|t| t >= before) {
                return conflict("reopen must move the lock date earlier");
            }
            set_lock(tx, "REOPEN", Some(before), to)
        })
    }

    pub fn entry(&self, id: i64) -> Res<Entry> {
        load(&self.conn, id)
    }

    /// Voided entries count, because their reversal also counts. Accounts that net to zero drop out.
    pub fn trial_balance(&self, as_of: NaiveDate) -> Res<Vec<Balance>> {
        let mut q = self.conn.prepare(
            "SELECT a.code, a.kind, SUM(l.base_debit) - SUM(l.base_credit) AS net
             FROM entries e JOIN lines l ON l.entry_id = e.id JOIN accounts a ON a.id = l.account_id
             WHERE e.date <= ? AND e.status IN ('POSTED','VOIDED')
             GROUP BY a.id HAVING net <> 0 ORDER BY a.code",
        )?;
        let rows = q.query_map([as_of], |r| {
            let (kind, net): (String, i64) = (r.get(1)?, r.get(2)?);
            let debit_normal = kind == "ASSET" || kind == "EXPENSE";
            Ok(Balance { code: r.get(0)?, debit: net.max(0), credit: (-net).max(0), net: if debit_normal { net } else { -net } })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn build_line(base: &str, l: &NewLine) -> Res<Line> {
    let (debit, credit) = (money::parse(l.debit, CENTS)?, money::parse(l.credit, CENTS)?);
    let rate = if l.rate.is_empty() { 0 } else { money::parse(l.rate, RATE)? };
    let one = 10i64.pow(RATE);
    let mut currency = l.currency.trim().to_uppercase();
    if currency.is_empty() {
        currency = base.into();
    }
    if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
        return invalid("currency must be a 3-letter ISO code");
    }
    if NOT_TWO_DECIMALS.contains(&currency.as_str()) {
        return invalid("only currencies with two decimals are accepted");
    }
    let rate = match (currency == base, rate) {
        (_, r) if r < 0 => return invalid("exchange rate must be positive"),
        (true, r) if r == 0 || r == one => one,
        (true, _) => return invalid("exchange rate must be 1 for the base currency"),
        (false, 0) => return invalid("exchange rate is required for a foreign currency"),
        (false, r) => r,
    };
    if debit < 0 || credit < 0 || (debit > 0) == (credit > 0) {
        return invalid("exactly one of debit or credit must be positive");
    }
    Ok(Line { account: l.account, debit, credit, currency, rate, base_debit: money::to_base(debit, rate)?, base_credit: money::to_base(credit, rate)? })
}

fn check_balance(lines: &[Line]) -> Res<()> {
    let sum = |f: fn(&Line) -> i64| lines.iter().map(|l| i128::from(f(l))).sum::<i128>();
    let (d, c) = (sum(|l| l.base_debit), sum(|l| l.base_credit));
    if d != c || d == 0 {
        return invalid("entry does not balance, or is zero");
    }
    Ok(())
}

fn require_active(tx: &Connection, lines: &[Line]) -> Res<()> {
    let mut q = tx.prepare_cached("SELECT active FROM accounts WHERE id=?")?;
    for l in lines {
        if q.query_row([l.account], |r| r.get::<_, bool>(0)).optional()? != Some(true) {
            return invalid("every line must use an active account");
        }
    }
    Ok(())
}

fn lock_date(tx: &Connection) -> Res<Option<NaiveDate>> {
    Ok(tx.query_row("SELECT lock_date FROM settings", [], |r| r.get(0))?)
}

fn require_open(tx: &Connection, date: NaiveDate) -> Res<()> {
    match lock_date(tx)? {
        Some(lock) if date <= lock => Err(Error::Locked(format!("{date} is on or before lock date {lock}"))),
        _ => Ok(()),
    }
}

fn set_lock(tx: &Connection, action: &str, before: Option<NaiveDate>, after: Option<NaiveDate>) -> Res<()> {
    tx.execute("UPDATE settings SET lock_date=?", [after])?;
    tx.execute("INSERT INTO period_closes(action,before,after) VALUES(?,?,?)", params![action, before, after])?;
    Ok(())
}

fn insert_entry(tx: &Connection, date: NaiveDate, description: &str, reference: &str, reversal_of: Option<i64>, lines: &[Line]) -> Res<Created> {
    let number: i64 = tx.query_row("SELECT COALESCE(MAX(number),0)+1 FROM entries", [], |r| r.get(0))?;
    let source = if reversal_of.is_some() { "VOID" } else { "" };
    tx.execute(
        "INSERT INTO entries(number,date,description,reference,source,source_id,status) VALUES(?,?,?,?,?,?,'DRAFT')",
        params![number, date, description, reference, source, reversal_of],
    )?;
    let id = tx.last_insert_rowid();
    let mut q = tx.prepare_cached("INSERT INTO lines(entry_id,account_id,debit,credit,currency,rate,base_debit,base_credit) VALUES(?,?,?,?,?,?,?,?)")?;
    for l in lines {
        q.execute(params![id, l.account, l.debit, l.credit, l.currency, l.rate, l.base_debit, l.base_credit])?;
    }
    Ok(Created { id, number })
}

fn load(c: &Connection, id: i64) -> Res<Entry> {
    let mut e = c
        .query_row("SELECT number,date,description,reference,source,status FROM entries WHERE id=?", [id], |r| {
            Ok(Entry { number: r.get(0)?, date: r.get(1)?, description: r.get(2)?, reference: r.get(3)?, source: r.get(4)?, status: r.get(5)?, lines: vec![] })
        })
        .optional()?
        .ok_or(Error::NotFound)?;
    let mut q = c.prepare_cached("SELECT account_id,debit,credit,currency,rate,base_debit,base_credit FROM lines WHERE entry_id=? ORDER BY id")?;
    e.lines = q
        .query_map([id], |r| {
            Ok(Line { account: r.get(0)?, debit: r.get(1)?, credit: r.get(2)?, currency: r.get(3)?, rate: r.get(4)?, base_debit: r.get(5)?, base_credit: r.get(6)? })
        })?
        .collect::<Result<_, _>>()?;
    Ok(e)
}
