-- Budgets (ADR 0020), what takes time on a full database: apart from the first migration, so that its locks are gone and reads
-- go on.

ALTER TABLE ob_usage_event VALIDATE CONSTRAINT ob_usage_event_budget;

-- A budget's spend in a month, all together and per member: read by `ob_budget_allowed` and `ob_budget_usage`.
CREATE INDEX ob_event_outcome_budget ON ob_event_outcome (budget, owner, currency, occurred_at)
    INCLUDE (member, amount)
    WHERE state = 'applied' AND budget IS NOT NULL;
