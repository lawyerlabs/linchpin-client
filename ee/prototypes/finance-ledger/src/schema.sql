CREATE TABLE accounts (
  id INTEGER PRIMARY KEY,
  code TEXT NOT NULL UNIQUE CHECK (length(code) BETWEEN 1 AND 20),
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('ASSET','LIABILITY','EQUITY','REVENUE','EXPENSE')),
  parent_id INTEGER REFERENCES accounts(id),
  active INTEGER NOT NULL DEFAULT 1
) STRICT;
CREATE TABLE entries (
  id INTEGER PRIMARY KEY,
  number INTEGER NOT NULL UNIQUE,
  date TEXT NOT NULL,
  description TEXT NOT NULL,
  reference TEXT NOT NULL DEFAULT '',
  source TEXT NOT NULL DEFAULT '',
  source_id INTEGER REFERENCES entries(id),
  status TEXT NOT NULL CHECK (status IN ('DRAFT','POSTED','VOIDED')),
  reason TEXT NOT NULL DEFAULT '',
  void_reason TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE INDEX entries_date ON entries(date);
CREATE UNIQUE INDEX one_reversal ON entries(source_id) WHERE source = 'VOID';
-- Amounts are cents. rate is 10^-10 units. STRICT refuses REAL.
CREATE TABLE lines (
  id INTEGER PRIMARY KEY,
  entry_id INTEGER NOT NULL REFERENCES entries(id),
  account_id INTEGER NOT NULL REFERENCES accounts(id),
  description TEXT NOT NULL DEFAULT '',
  debit INTEGER NOT NULL CHECK (debit >= 0),
  credit INTEGER NOT NULL CHECK (credit >= 0),
  currency TEXT NOT NULL CHECK (length(currency) = 3),
  rate INTEGER NOT NULL CHECK (rate > 0),
  base_debit INTEGER NOT NULL CHECK (base_debit >= 0),
  base_credit INTEGER NOT NULL CHECK (base_credit >= 0),
  CHECK ((debit > 0) <> (credit > 0))
) STRICT;
CREATE INDEX lines_entry ON lines(entry_id);
CREATE INDEX lines_account ON lines(account_id);
CREATE TABLE settings (id INTEGER PRIMARY KEY CHECK (id = 1), currency TEXT NOT NULL, lock_date TEXT) STRICT;
INSERT INTO settings VALUES (1, 'CAD', NULL);
CREATE TABLE period_closes (id INTEGER PRIMARY KEY, action TEXT NOT NULL, before TEXT, after TEXT) STRICT;

-- The database itself refuses an unbalanced post and any change to a posted entry.
CREATE TRIGGER post_balances BEFORE UPDATE OF status ON entries WHEN NEW.status = 'POSTED'
  AND (SELECT COALESCE(SUM(base_debit),0) = 0 OR SUM(base_debit) <> SUM(base_credit) FROM lines WHERE entry_id = NEW.id)
BEGIN SELECT RAISE(ABORT, 'entry does not balance'); END;
CREATE TRIGGER only_drafts BEFORE INSERT ON entries WHEN NEW.status <> 'DRAFT'
BEGIN SELECT RAISE(ABORT, 'entries start as drafts'); END;
CREATE TRIGGER status_path BEFORE UPDATE ON entries WHEN OLD.status <> 'DRAFT' AND
  (NEW.status <> 'VOIDED' OR OLD.status <> 'POSTED' OR NEW.number <> OLD.number OR NEW.date <> OLD.date OR NEW.description <> OLD.description)
BEGIN SELECT RAISE(ABORT, 'posted entry cannot change'); END;
CREATE TRIGGER no_delete BEFORE DELETE ON entries WHEN OLD.status <> 'DRAFT'
BEGIN SELECT RAISE(ABORT, 'posted entry cannot be deleted'); END;
CREATE TRIGGER line_ins BEFORE INSERT ON lines WHEN (SELECT status FROM entries WHERE id = NEW.entry_id) <> 'DRAFT'
BEGIN SELECT RAISE(ABORT, 'posted entry cannot change'); END;
CREATE TRIGGER line_upd BEFORE UPDATE ON lines WHEN (SELECT status FROM entries WHERE id = OLD.entry_id) <> 'DRAFT'
BEGIN SELECT RAISE(ABORT, 'posted entry cannot change'); END;
CREATE TRIGGER line_del BEFORE DELETE ON lines WHEN (SELECT status FROM entries WHERE id = OLD.entry_id) <> 'DRAFT'
BEGIN SELECT RAISE(ABORT, 'posted entry cannot change'); END;
