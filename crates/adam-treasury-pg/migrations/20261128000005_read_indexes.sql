-- Indexes for the reads (ANR-1522, ADR 0009): every route answers in under a second at the 99th percentile, and the
-- reads below grew with the size of a whole table, not with what they return. Measured on PostgreSQL 19.0 with 4.2
-- million outcomes (100 000 for the owner asked about) and one million credits:
--
--   usage per day and the statement's usage lines   190 ms -> 13 ms  (a heap read of every applied row of the owner)
--   the list's total count of one owner's outcomes  130 ms -> 11 ms  (a scan of the whole table)
--   one owner's credits (credits list, statement)    50 ms -> 0.1 ms (a scan of the whole table)
--
-- Nothing else changes: no function, no column, no rule. Two partial indexes of `…003` are replaced by the same
-- keys with the columns their queries read added (`INCLUDE`), so a query is answered from the index alone; the
-- index-only scans need the visibility map, which autovacuum keeps (the drain rewrites a row once, from pending).
-- Building them takes a lock that blocks writes to the table for as long as the build lasts: apply this migration in
-- a quiet minute on a table of tens of millions of rows.

-- An owner's applied usage per day (`ob_daily_usage`, the statement's usage lines, the usage series): the day, the
-- amount and the meter are in the index.
DROP INDEX ob_event_outcome_day;
CREATE INDEX ob_event_outcome_day ON ob_event_outcome (owner, currency, occurred_on) INCLUDE (amount, meter)
    WHERE state = 'applied';

-- A member's spend in a month (`ob_allowed`): the amount is in the index.
DROP INDEX ob_event_outcome_member;
CREATE INDEX ob_event_outcome_member ON ob_event_outcome (owner, currency, member, occurred_at) INCLUDE (amount)
    WHERE state = 'applied';

-- Every outcome of an owner whatever its state: the list route's page and its total count are filtered by owner
-- alone, and the two indexes above hold applied outcomes only.
CREATE INDEX ob_event_outcome_owner ON ob_event_outcome (owner, event_id);

-- The credits of an account, newest first: the credits list and the statement read the credits of an owner's few
-- accounts, and the table's only index is its key, `(source, credit_id)`.
CREATE INDEX ob_credit_account ON ob_credit (account_id, created_at);
