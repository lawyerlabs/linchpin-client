-- Successful publications outlive the share record and ciphertext retention.
CREATE TABLE publication_usage (
    share_id TEXT PRIMARY KEY NOT NULL,
    month_start INTEGER NOT NULL
);
CREATE INDEX publication_usage_month ON publication_usage(month_start);
