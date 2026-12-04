-- openbilling chooses the currency a caller leaves out (ADR 0017).
--
-- `getAllowed` and raw usage may now leave the currency out. The ledger then chooses it, by one rule, so the check and
-- the charge agree:
--
--   1. the owner's currencies are the currencies of its accounts;
--   2. the first currency, in the order the configuration lists them, where the owner's drawable credit is greater
--      than its debt (it has money to spend there);
--   3. when there is none, the first currency, in that order, where the owner has an account: usage there becomes debt.
--
-- Within the chosen currency the draw is unchanged (ADR 0002, point 12): accounts by label rank, lots by kind rank. The
-- account named in the answer is the one the draw starts from: the first, by label rank, that holds drawable credit,
-- else the first by label rank.
--
-- A raw event takes the currency when it is taken in, and keeps it: the drain charges it there, by the same draw. A
-- copy of an event already taken in keeps the currency of the first copy, so a replay is a replay and never a
-- conflict because the balances moved in between. Rating is unchanged: a meter with no price in the chosen currency
-- is refused (`unpriced_meter`, OB110, or `unpriced_dimension`, OB111, when the meter has other prices in it), never
-- charged zero. An owner with no account at all has no currency to
-- choose: the batch is refused `unknown_account` (OB112), naming its events.
--
-- The configuration argument (`p_config`, migration `…20261130000001`) carries the currencies' order as
-- `"currency_order": [1, 2]`. A configuration without it orders the currencies by number.

-- A currency's place in the configuration's order, 1 first; NULL when it is not listed there. Plain SQL.
CREATE FUNCTION ob_currency_rank(p_config jsonb, p_currency smallint) RETURNS integer
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    RETURN (SELECT t.place::integer
            FROM jsonb_array_elements(p_config -> 'currency_order') WITH ORDINALITY AS t(currency, place)
            WHERE t.currency = to_jsonb(p_currency));

-- The currency and the account a spend of the owner draws from at `p_at_micros`: the currency `p_currency`, or, when it
-- is NULL, the currency the rule above chooses. No row when the owner has no account in it (or none at all). `o_funded`
-- says whether the owner's drawable credit in that currency is greater than its debt. Plain SQL.
CREATE FUNCTION ob_spend_account(p_owner text, p_currency smallint, p_at_micros bigint, p_config jsonb)
    RETURNS TABLE (o_currency smallint, o_account_id text, o_funded boolean)
    LANGUAGE sql STABLE
BEGIN ATOMIC
    WITH accounts AS (
        SELECT a.account_id, a.currency, a.label,
               coalesce((SELECT sum(l.remaining) FROM ob_lot l
                         WHERE l.account_id = a.account_id AND l.remaining > 0
                           AND (l.not_before IS NULL OR l.not_before <= ob_ts(p_at_micros))
                           AND (l.expires_at IS NULL OR l.expires_at > ob_ts(p_at_micros))), 0) AS available
        FROM ob_account a
        WHERE a.owner = p_owner AND (p_currency IS NULL OR a.currency = p_currency)
    ), currencies AS (
        SELECT c.currency,
               sum(c.available) > coalesce((SELECT b.debt FROM ob_balance b
                                            WHERE b.owner = p_owner AND b.currency = c.currency), 0) AS funded
        FROM accounts c
        GROUP BY c.currency
    )
    SELECT x.currency,
           (SELECT a.account_id FROM accounts a
            WHERE a.currency = x.currency
            ORDER BY a.available > 0 DESC, ob_label_rank(p_config, a.label), a.account_id
            LIMIT 1),
           x.funded
    FROM currencies x
    ORDER BY x.funded DESC, ob_currency_rank(p_config, x.currency), x.currency
    LIMIT 1;
END;

-- The currencies of an intake batch, with each one left out (NULL) chosen: the currency an event already taken in
-- under the same id and day holds, else the rule's choice for its owner now. A batch with an owner that has no account
-- is refused OB112, naming its events. Given currencies are returned as they are. `plpgsql`: it raises OB112.
CREATE FUNCTION ob_spend_currencies(p_event_ids text[], p_owners text[], p_currencies smallint[],
                                    p_occurred_micros bigint[], p_config jsonb)
    RETURNS smallint[]
    LANGUAGE plpgsql STABLE AS $$
DECLARE
    v_chosen smallint[];
    v_named  text;
BEGIN
    IF coalesce(cardinality(p_event_ids), 0) = 0 THEN
        RETURN p_currencies;
    END IF;
    IF cardinality(p_owners) <> cardinality(p_event_ids) OR cardinality(p_currencies) <> cardinality(p_event_ids)
       OR cardinality(p_occurred_micros) <> cardinality(p_event_ids) THEN
        RAISE EXCEPTION 'malformed intake call' USING ERRCODE = '22023';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM unnest(p_currencies) AS c(currency) WHERE c.currency IS NULL) THEN
        RETURN p_currencies;
    END IF;

    SELECT array_agg(
               coalesce(r.currency,
                        (SELECT e.currency FROM ob_usage_event e
                         WHERE e.event_id = r.event_id AND e.occurred_on = ob_utc_day(ob_ts(r.occurred))),
                        (SELECT s.o_currency FROM ob_spend_account(r.owner, NULL, ob_micros(now()), p_config) s))
               ORDER BY r.pos),
           string_agg(r.event_id, ' ' ORDER BY r.pos) FILTER (
               WHERE r.currency IS NULL
                 AND NOT EXISTS (SELECT 1 FROM ob_account a WHERE a.owner = r.owner)
                 AND NOT EXISTS (SELECT 1 FROM ob_usage_event e
                                 WHERE e.event_id = r.event_id AND e.occurred_on = ob_utc_day(ob_ts(r.occurred))))
    INTO v_chosen, v_named
    FROM unnest(p_event_ids, p_owners, p_currencies, p_occurred_micros) WITH ORDINALITY
         AS r(event_id, owner, currency, occurred, pos);
    IF v_named IS NOT NULL THEN
        RAISE EXCEPTION 'the batch is refused: an owner with no account to charge'
            USING ERRCODE = 'OB112', DETAIL = v_named;
    END IF;
    RETURN v_chosen;
END
$$;
