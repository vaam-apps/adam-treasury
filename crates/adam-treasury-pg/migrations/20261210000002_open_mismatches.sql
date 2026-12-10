-- The open mismatches of top-ups, listed for an operator (ADR 0019, proposed; the owner's answer of 2026-12-10 to
-- question 13, "Yes: write the ADR, then build the list procedure"). A top-up is an open mismatch while its state is
-- `mismatched`: the payment provider and the ledger disagree on it, and no operator has resolved it (`resolveTopUp`).
-- Until now an operator needed read access to `ob_top_up` to find one.
--
-- `ob_open_mismatches` is the read behind the procedure `listMismatchedTopUps`. It changes nothing, and it holds the
-- one rule of the read, the order and the bound, so that no client keeps them a second time (rule 12):
--   * oldest first, by `(created_at, payment_id)`. Neither column of a row ever changes, so a page keyed on them
--     skips no row and repeats none while rows are resolved or arrive. (`last_read_at` is not a key: a read moves it.)
--   * keyset paging: a page starts after the `(p_after_micros, p_after_payment)` of the last row of the one before.
--     Both are NULL for the first page. `o_cursor` is the pair as text, `<microseconds>:<payment id>`.
--   * at most 500 rows, whatever `p_limit` says (a NULL or a smaller-than-one limit is 1); the API asks for fewer.
--   * the filters are the kind of mismatch (`mismatch_field`), the owner, and a creation window (`p_from` included,
--     `p_to` excluded). A NULL filter is not applied.
-- The row holds the terms the top-up recorded. For a mismatch of the field `unrecorded` it holds the values read back
-- from the provider, and `o_recorded` is false: no key, no recorded terms, so it can only be dismissed. The
-- idempotency key and the resolution (`resolved_by`) stay in the table and are never read here.
--
-- Plain SQL: a SQL-standard body. The partial index serves the filter and the order.
CREATE INDEX ob_top_up_mismatched ON ob_top_up (created_at, payment_id) WHERE state = 'mismatched';

CREATE FUNCTION ob_open_mismatches(p_field text, p_owner text, p_from timestamptz, p_to timestamptz,
                                   p_after_micros bigint, p_after_payment text, p_limit integer)
    RETURNS TABLE (o_payment_id text, o_owner text, o_currency smallint, o_label smallint, o_amount bigint,
                   o_field text, o_recorded boolean, o_created_at timestamptz, o_last_read_at timestamptz,
                   o_cursor text)
    LANGUAGE sql STABLE
BEGIN ATOMIC
    SELECT t.payment_id, t.owner, t.currency, t.label, t.amount, t.mismatch_field, t.idem_key IS NOT NULL,
           t.created_at, t.last_read_at, ob_micros(t.created_at)::text || ':' || t.payment_id
    FROM ob_top_up t
    WHERE t.state = 'mismatched'
      AND (p_field IS NULL OR t.mismatch_field = p_field)
      AND (p_owner IS NULL OR t.owner = p_owner)
      AND (p_from IS NULL OR t.created_at >= p_from)
      AND (p_to IS NULL OR t.created_at < p_to)
      AND (p_after_micros IS NULL OR (t.created_at, t.payment_id) > (ob_ts(p_after_micros), p_after_payment))
    ORDER BY t.created_at, t.payment_id
    LIMIT least(greatest(coalesce(p_limit, 1), 1), 500);
END;
