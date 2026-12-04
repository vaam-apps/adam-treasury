-- Currencies and labels are numbers in the database; the names live in the deployer's configuration file (ADR 0013).
--
-- Until now the operator named the currencies and labels through an API call, `configure`, which wrote the tables
-- `ob_currency`, `ob_label` and `ob_lot_order`. This migration removes the three tables and the function that wrote
-- them. A currency becomes a small integer (`smallint`, 1 to 32767) on every row that names one, and so does an account
-- label. Which number means which ISO 4217 code, which number means which label, the order the debit draws accounts in
-- and the order it draws lots in are the configuration file's. The service never writes them to the database.
--
-- **How a rule that needs a name still lives in SQL (agent guide, rule 12).** A function that must know what a number
-- means, or the draw order, takes the configuration as an argument, `p_config jsonb`, and reads it with the helpers
-- below. The Rust store passes the same value on every call. Nothing is hidden in a session setting, so a function
-- stays a pure function of its arguments and the tables, and a transaction-mode pooler cannot hand it another
-- session's state. The shape of `p_config`:
--
--     {"currencies": {"1": "EUR", "2": "USD"},          number to ISO 4217 code
--      "labels":     [2, 1],                             label numbers, first drawn first
--      "lots":       [{"kind": "allowance", "soonest": true}, ...]}   lot kinds, first drawn first
--
-- Number 0 is never assigned: the store sends 0 for a name the configuration does not list, so such a request finds no
-- account and no configured currency, and is refused by the same rules as before.
--
-- **Rows that exist.** Each text column is converted with the number the configuration gives its code. The service
-- hands the mapping to this migration as two session settings, `openbilling.currencies` (`EUR=1,USD=2`) and
-- `openbilling.labels` (`main=1,promo=2`), which `ob_migrate_number` reads. A table with no rows needs neither. A code
-- the settings do not number stops the migration, naming the code, and the transaction rolls back whole.
--
-- The price book keeps the ISO code as text: a price list is the operator's document, sealed by a content hash over
-- its codes (ADR 0004), and nothing there is a row of money. A function that rates an event turns its currency number
-- into the code with `ob_currency_code`. The payload hash of an event is also over the code, so an event sent before
-- this migration and again after it has the same hash.

-- ---------------------------------------------------------------------------------------------------------------
-- Reading the configuration. Plain SQL: SQL-standard bodies.

-- The ISO code of a currency number; NULL when the configuration does not list the number.
CREATE FUNCTION ob_currency_code(p_config jsonb, p_currency smallint) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    RETURN (p_config -> 'currencies') ->> p_currency::text;

-- Whether the configuration lists the ISO code.
CREATE FUNCTION ob_currency_listed(p_config jsonb, p_code text) RETURNS boolean
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    RETURN EXISTS (SELECT 1 FROM jsonb_each_text(p_config -> 'currencies') c WHERE c.value = p_code);

-- Whether the configuration lists the label number.
CREATE FUNCTION ob_label_listed(p_config jsonb, p_label smallint) RETURNS boolean
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    RETURN coalesce((p_config -> 'labels') @> to_jsonb(p_label), false);

-- A label's place in the draw order, 1 first; NULL when the configuration does not list it.
CREATE FUNCTION ob_label_rank(p_config jsonb, p_label smallint) RETURNS integer
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    RETURN (SELECT t.place::integer
            FROM jsonb_array_elements(p_config -> 'labels') WITH ORDINALITY AS t(label, place)
            WHERE t.label = to_jsonb(p_label));

-- A lot kind's place in the draw order, 1 first, and whether its lots go soonest expiry first.
CREATE FUNCTION ob_lot_rank(p_config jsonb, p_kind text) RETURNS integer
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    RETURN (SELECT t.place::integer
            FROM jsonb_array_elements(p_config -> 'lots') WITH ORDINALITY AS t(lot, place)
            WHERE t.lot ->> 'kind' = p_kind);

CREATE FUNCTION ob_lot_soonest(p_config jsonb, p_kind text) RETURNS boolean
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    RETURN coalesce((SELECT (t.lot ->> 'soonest')::boolean
                     FROM jsonb_array_elements(p_config -> 'lots') AS t(lot)
                     WHERE t.lot ->> 'kind' = p_kind), false);

-- ---------------------------------------------------------------------------------------------------------------
-- Converting what exists. A temporary helper: dropped at the end of this file. `plpgsql`: it raises OB905.

CREATE FUNCTION ob_migrate_number(p_setting text, p_name text) RETURNS smallint
    LANGUAGE plpgsql STABLE AS $$
DECLARE
    v_pair text;
BEGIN
    FOREACH v_pair IN ARRAY string_to_array(coalesce(current_setting('openbilling.' || p_setting, true), ''), ',')
    LOOP
        IF split_part(v_pair, '=', 1) = p_name THEN
            RETURN split_part(v_pair, '=', 2)::smallint;
        END IF;
    END LOOP;
    RAISE EXCEPTION 'the database holds % "%" and the configuration gives it no number (session setting openbilling.%)',
        CASE p_setting WHEN 'currencies' THEN 'the currency' ELSE 'the label' END, p_name, p_setting
        USING ERRCODE = 'OB905';
END
$$;

-- ---------------------------------------------------------------------------------------------------------------
-- Out with what used the old tables and the old types. A function with an SQL-standard body depends on the columns
-- it names, so none can stay while a column changes type.

DROP FUNCTION ob_configure(text[], text[], text[], boolean[]);
DROP FUNCTION ob_open_account(text, text, text, text);
DROP FUNCTION ob_set_debt_limit(text, text, bigint);
DROP FUNCTION ob_set_member_cap(text, text, text, bigint);
DROP FUNCTION ob_draw(uuid, text, text, text, bigint);
DROP FUNCTION ob_add_debt(uuid, text, text, bigint);
DROP FUNCTION ob_repay_from_lot(uuid, uuid);
DROP FUNCTION ob_credit(text, text, text, text, text, text, bigint, bigint);
DROP FUNCTION ob_intake(text[], text[], text[], text[], bigint[], bigint[], text[], bigint[], integer[], text[], text[],
                        integer, bigint);
DROP FUNCTION ob_drain(integer);
DROP FUNCTION ob_balance_of(text, text, bigint);
DROP FUNCTION ob_allowed(text, text, text, bigint, ob_comparison, ob_comparison, ob_comparison);
DROP FUNCTION ob_lots_of(text);
DROP FUNCTION ob_daily_usage(text, text);
DROP FUNCTION ob_rate(text, text, bigint, text[], text[], bigint);
DROP FUNCTION ob_load_price_list(text, integer[], text[], text[], integer[], integer[], integer[], text[], text[],
                                 text[], bigint[], bigint[], integer[], integer[], integer[], text[], text[]);
DROP FUNCTION ob_record_top_up(text, text, text, text, text, bigint);
DROP FUNCTION ob_settle_top_up(text, text, text, text, text, bigint, text);
DROP FUNCTION ob_resolve_top_up(text, text, text);

DROP VIEW ob_past_debt_limit;
DROP VIEW ob_debt_drift;

-- The three tables, with the foreign keys that point at them.
DROP TABLE ob_currency CASCADE;
DROP TABLE ob_label CASCADE;
DROP TABLE ob_lot_order CASCADE;

-- The price book keeps the code as text, and the table that checked it is gone: its alphabet is checked here.
ALTER TABLE ob_price
    ADD CONSTRAINT ob_price_currency CHECK (ob_in_alphabet(currency, 16, 'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789'));

-- ---------------------------------------------------------------------------------------------------------------
-- The columns. Every one that names a currency or a label becomes a number.

ALTER TABLE ob_entry DROP CONSTRAINT ob_entry_txn_id_currency_fkey;
ALTER TABLE ob_top_up DROP CONSTRAINT ob_top_up_currency, DROP CONSTRAINT ob_top_up_label;

ALTER TABLE ob_account
    ALTER COLUMN currency TYPE smallint USING ob_migrate_number('currencies', currency),
    ALTER COLUMN label TYPE smallint USING ob_migrate_number('labels', label),
    ADD CONSTRAINT ob_account_currency CHECK (currency > 0),
    ADD CONSTRAINT ob_account_label CHECK (label > 0);
ALTER TABLE ob_balance
    ALTER COLUMN currency TYPE smallint USING ob_migrate_number('currencies', currency),
    ADD CONSTRAINT ob_balance_currency CHECK (currency > 0);
ALTER TABLE ob_member_cap
    ALTER COLUMN currency TYPE smallint USING ob_migrate_number('currencies', currency),
    ADD CONSTRAINT ob_member_cap_currency CHECK (currency > 0);
ALTER TABLE ob_txn
    ALTER COLUMN currency TYPE smallint USING ob_migrate_number('currencies', currency),
    ADD CONSTRAINT ob_txn_currency CHECK (currency > 0);
ALTER TABLE ob_entry
    ALTER COLUMN currency TYPE smallint USING ob_migrate_number('currencies', currency),
    ADD CONSTRAINT ob_entry_currency CHECK (currency > 0),
    ADD CONSTRAINT ob_entry_txn_id_currency_fkey FOREIGN KEY (txn_id, currency) REFERENCES ob_txn (txn_id, currency);
ALTER TABLE ob_usage_event
    ALTER COLUMN currency TYPE smallint USING ob_migrate_number('currencies', currency),
    ADD CONSTRAINT ob_usage_event_currency CHECK (currency > 0);
ALTER TABLE ob_event_outcome
    ALTER COLUMN currency TYPE smallint USING ob_migrate_number('currencies', currency),
    ADD CONSTRAINT ob_event_outcome_currency CHECK (currency > 0);
ALTER TABLE ob_top_up
    ALTER COLUMN currency TYPE smallint USING ob_migrate_number('currencies', currency),
    ALTER COLUMN label TYPE smallint USING ob_migrate_number('labels', label),
    ADD CONSTRAINT ob_top_up_currency CHECK (currency > 0),
    ADD CONSTRAINT ob_top_up_label CHECK (label > 0);

DROP FUNCTION ob_migrate_number(text, text);

-- ---------------------------------------------------------------------------------------------------------------
-- The flag views, again, over the new type.

CREATE VIEW ob_past_debt_limit AS
    SELECT b.owner, b.currency, b.debt, b.debt_limit
    FROM ob_balance b
    WHERE b.debt_limit IS NOT NULL AND b.debt > b.debt_limit;

CREATE VIEW ob_debt_drift AS
    SELECT b.owner, b.currency, b.debt, coalesce(-sum(e.amount), 0) AS from_entries
    FROM ob_balance b
    LEFT JOIN ob_entry e ON e.book = 'debt' AND e.owner = b.owner AND e.currency = b.currency
    GROUP BY b.owner, b.currency, b.debt
    HAVING b.debt <> coalesce(-sum(e.amount), 0);

-- ---------------------------------------------------------------------------------------------------------------
-- What the database holds that the configuration does not list. The service reads it at start and refuses to run when
-- it returns a row (fail closed): a number never changes meaning and is never reused, so a number in use that the
-- file dropped is a mistake. It looks at what holds money or terms: accounts, balances, member caps, top-ups and the
-- events not yet decided. Plain SQL.
CREATE FUNCTION ob_config_gaps(p_config jsonb) RETURNS TABLE (o_kind text, o_number integer)
    LANGUAGE sql STABLE
BEGIN ATOMIC
    SELECT 'currency', n.number::integer
    FROM (SELECT a.currency AS number FROM ob_account a
          UNION SELECT b.currency FROM ob_balance b
          UNION SELECT m.currency FROM ob_member_cap m
          UNION SELECT t.currency FROM ob_top_up t
          UNION SELECT e.currency FROM ob_usage_event e WHERE e.state = 'received') n
    WHERE ob_currency_code(p_config, n.number) IS NULL
    UNION ALL
    SELECT 'label', n.number::integer
    FROM (SELECT a.label AS number FROM ob_account a
          UNION SELECT t.label FROM ob_top_up t) n
    WHERE NOT ob_label_listed(p_config, n.number)
    ORDER BY 1, 2;
END;

-- ---------------------------------------------------------------------------------------------------------------
-- Accounts. `plpgsql`: it raises OB003, OB006 and OB008, and turns the unique violation of (owner, currency, label)
-- into OB008.

CREATE FUNCTION ob_open_account(p_account_id text, p_owner text, p_currency smallint, p_label smallint,
                                p_config jsonb) RETURNS boolean
    LANGUAGE plpgsql AS $$
DECLARE
    v_inserted boolean;
    v_owner    text;
    v_currency smallint;
    v_label    smallint;
BEGIN
    IF ob_currency_code(p_config, p_currency) IS NULL THEN
        RAISE EXCEPTION 'a currency the operator has not named' USING ERRCODE = 'OB003';
    END IF;
    IF NOT ob_label_listed(p_config, p_label) THEN
        RAISE EXCEPTION 'a label the operator has not configured' USING ERRCODE = 'OB006';
    END IF;
    BEGIN
        INSERT INTO ob_account AS a (account_id, owner, currency, label)
            VALUES (p_account_id, p_owner, p_currency, p_label)
            ON CONFLICT (account_id) DO SELECT
            RETURNING old.account_id IS NULL, new.owner, new.currency, new.label
            INTO v_inserted, v_owner, v_currency, v_label;
    EXCEPTION WHEN unique_violation THEN
        RAISE EXCEPTION 'the owner already has an account with this currency and label' USING ERRCODE = 'OB008';
    END;
    IF NOT v_inserted AND (v_owner, v_currency, v_label) IS DISTINCT FROM (p_owner, p_currency, p_label) THEN
        RAISE EXCEPTION 'the account id is taken with other terms' USING ERRCODE = 'OB008';
    END IF;
    INSERT INTO ob_balance (owner, currency) VALUES (p_owner, p_currency) ON CONFLICT (owner, currency) DO NOTHING;
    RETURN NOT v_inserted;
END
$$;

-- `plpgsql`: it raises OB009 and OB002.
CREATE FUNCTION ob_set_debt_limit(p_owner text, p_currency smallint, p_limit bigint) RETURNS void
    LANGUAGE plpgsql AS $$
BEGIN
    IF p_limit < 0 THEN
        RAISE EXCEPTION 'a debt limit cannot be negative' USING ERRCODE = 'OB009';
    END IF;
    UPDATE ob_balance b SET debt_limit = p_limit WHERE b.owner = p_owner AND b.currency = p_currency;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'no account for this owner and currency' USING ERRCODE = 'OB002';
    END IF;
END
$$;

-- `plpgsql`: it raises OB003 and OB009, and either removes or writes.
CREATE FUNCTION ob_set_member_cap(p_owner text, p_currency smallint, p_member text, p_cap bigint, p_config jsonb)
    RETURNS void
    LANGUAGE plpgsql AS $$
BEGIN
    IF ob_currency_code(p_config, p_currency) IS NULL THEN
        RAISE EXCEPTION 'a currency the operator has not named' USING ERRCODE = 'OB003';
    END IF;
    IF p_cap < 0 THEN
        RAISE EXCEPTION 'a cap cannot be negative' USING ERRCODE = 'OB009';
    END IF;
    IF p_cap IS NULL THEN
        DELETE FROM ob_member_cap m WHERE m.owner = p_owner AND m.currency = p_currency AND m.member = p_member;
    ELSE
        INSERT INTO ob_member_cap (owner, currency, member, cap) VALUES (p_owner, p_currency, p_member, p_cap)
            ON CONFLICT (owner, currency, member) DO UPDATE SET cap = excluded.cap;
    END IF;
END
$$;

-- ---------------------------------------------------------------------------------------------------------------
-- Drawing and debt. Plain SQL, as before (migration `…0004`); the draw order is `p_config`'s now.

-- Draws `p_amount` from the owner's drawable lots in the currency (of one account, when `p_account_id` is given),
-- in draw order: the account's label place, then the lot kind's place, then soonest expiry first (no expiry last) for
-- a kind ordered so, then oldest. Writes a lot entry per draw. Returns what it took.
CREATE FUNCTION ob_draw(p_txn uuid, p_owner text, p_currency smallint, p_account_id text, p_amount bigint,
                        p_config jsonb)
    RETURNS bigint
    LANGUAGE sql
BEGIN ATOMIC
    WITH ordered AS (
        SELECT l.lot_id, l.account_id, l.remaining,
               sum(l.remaining) OVER (
                   ORDER BY ob_label_rank(p_config, a.label), a.account_id, ob_lot_rank(p_config, l.kind),
                            CASE WHEN ob_lot_soonest(p_config, l.kind) THEN l.expires_at END NULLS LAST,
                            l.opened_at, l.lot_id
                   ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) - l.remaining AS drawn_before
        FROM ob_lot l
        JOIN ob_account a ON a.account_id = l.account_id
        WHERE a.owner = p_owner
          AND a.currency = p_currency
          AND (p_account_id IS NULL OR a.account_id = p_account_id)
          AND l.remaining > 0
          AND (l.not_before IS NULL OR l.not_before <= now())
          AND (l.expires_at IS NULL OR l.expires_at > now())
    ), plan AS (
        SELECT ordered.lot_id, ordered.account_id,
               least(ordered.remaining::numeric, p_amount - ordered.drawn_before)::bigint AS take
        FROM ordered
        WHERE ordered.drawn_before < p_amount
    ), drawn AS (
        UPDATE ob_lot SET remaining = ob_lot.remaining - plan.take
        FROM plan
        WHERE ob_lot.lot_id = plan.lot_id
        RETURNING ob_lot.lot_id
    ), entries AS (
        INSERT INTO ob_entry (txn_id, currency, book, owner, account_id, lot_id, amount)
        SELECT p_txn, p_currency, 'lot', p_owner, plan.account_id, plan.lot_id, -plan.take
        FROM plan
        RETURNING ob_entry.entry_id
    )
    SELECT coalesce(sum(plan.take), 0)::bigint FROM plan;
END;

-- Adds `p_amount` (when positive) to the owner's debt in the currency, with its debt entry. A debt past the
-- largest amount fails with 22003.
CREATE FUNCTION ob_add_debt(p_txn uuid, p_owner text, p_currency smallint, p_amount bigint) RETURNS bigint
    LANGUAGE sql
BEGIN ATOMIC
    WITH owed AS (
        UPDATE ob_balance SET debt = ob_balance.debt + p_amount
        WHERE ob_balance.owner = p_owner AND ob_balance.currency = p_currency AND p_amount > 0
        RETURNING ob_balance.debt
    ), entry AS (
        INSERT INTO ob_entry (txn_id, currency, book, owner, amount)
        SELECT p_txn, p_currency, 'debt', p_owner, -p_amount
        WHERE p_amount > 0
        RETURNING ob_entry.entry_id
    )
    SELECT coalesce((SELECT owed.debt FROM owed), 0);
END;

-- New credit repays debt first: takes the owner's debt, up to what the new lot holds, out of the lot, if the lot is
-- drawable now. Returns what it repaid. Unchanged but for the type it reads.
CREATE FUNCTION ob_repay_from_lot(p_txn uuid, p_lot uuid) RETURNS bigint
    LANGUAGE sql
BEGIN ATOMIC
    WITH plan AS (
        SELECT l.lot_id, a.account_id, a.owner, a.currency, least(b.debt, l.remaining) AS repaid
        FROM ob_lot l
        JOIN ob_account a ON a.account_id = l.account_id
        JOIN ob_balance b ON b.owner = a.owner AND b.currency = a.currency
        WHERE l.lot_id = p_lot
          AND b.debt > 0
          AND l.remaining > 0
          AND (l.not_before IS NULL OR l.not_before <= now())
          AND (l.expires_at IS NULL OR l.expires_at > now())
    ), lot AS (
        UPDATE ob_lot SET remaining = ob_lot.remaining - plan.repaid
        FROM plan WHERE ob_lot.lot_id = plan.lot_id
        RETURNING ob_lot.lot_id
    ), balance AS (
        UPDATE ob_balance SET debt = ob_balance.debt - plan.repaid
        FROM plan WHERE ob_balance.owner = plan.owner AND ob_balance.currency = plan.currency
        RETURNING ob_balance.debt
    ), entries AS (
        INSERT INTO ob_entry (txn_id, currency, book, owner, account_id, lot_id, amount)
        SELECT p_txn, plan.currency, 'lot', plan.owner, plan.account_id, plan.lot_id, -plan.repaid FROM plan
        UNION ALL
        SELECT p_txn, plan.currency, 'debt', plan.owner, NULL, NULL, plan.repaid FROM plan
        RETURNING ob_entry.entry_id
    )
    SELECT coalesce((SELECT plan.repaid FROM plan), 0);
END;

-- ---------------------------------------------------------------------------------------------------------------
-- Credits (ADR 0002). `plpgsql`: it branches on the source and on a replay, and raises OB009, OB002 and OB001.
-- The account is given by id, or by owner, currency and label (numbers now). `p_config` is for the draw of a
-- negative adjustment.

CREATE FUNCTION ob_credit(p_source text, p_credit_id text, p_account_id text, p_owner text, p_currency smallint,
                          p_label smallint, p_amount bigint, p_expires_micros bigint, p_config jsonb)
    RETURNS TABLE (o_account_id text, o_txn_id uuid, o_replayed boolean, o_repaid bigint, o_debt_added bigint)
    LANGUAGE plpgsql AS $$
DECLARE
    v_account         ob_account%ROWTYPE;
    v_expires         timestamptz := ob_ts(p_expires_micros);
    v_txn             uuid := uuidv7();
    v_inserted        boolean;
    v_stored_account  text;
    v_stored_amount   bigint;
    v_stored_expires  timestamptz;
    v_stored_txn      uuid;
    v_lot             uuid;
    v_taken           bigint;
BEGIN
    IF p_source IS NULL OR p_source NOT IN ('payment', 'promotion', 'adjustment')
       OR p_amount IS NULL OR p_amount = (-9223372036854775807 - 1)
       OR (p_source = 'adjustment' AND p_amount = 0)
       OR (p_source <> 'adjustment' AND p_amount <= 0)
       OR (p_amount < 0 AND p_expires_micros IS NOT NULL) THEN
        RAISE EXCEPTION 'the amount or expiry does not fit the credit''s source' USING ERRCODE = 'OB009';
    END IF;
    IF p_account_id IS NOT NULL THEN
        SELECT a.* INTO v_account FROM ob_account a WHERE a.account_id = p_account_id;
    ELSE
        SELECT a.* INTO v_account FROM ob_account a
        WHERE a.owner = p_owner AND a.currency = p_currency AND a.label = p_label;
    END IF;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'no such account' USING ERRCODE = 'OB002';
    END IF;
    -- The owner's lock, before anything is read for the decision.
    PERFORM 1 FROM ob_balance b WHERE b.owner = v_account.owner AND b.currency = v_account.currency FOR UPDATE;

    -- Once-only by (source, id): insert, or return the row already there (ADR 0001, A1 and A2).
    INSERT INTO ob_credit AS c (source, credit_id, account_id, amount, expires_at, txn_id)
        VALUES (p_source, p_credit_id, v_account.account_id, p_amount, v_expires, v_txn)
        ON CONFLICT (source, credit_id) DO SELECT
        RETURNING old.credit_id IS NULL, new.account_id, new.amount, new.expires_at, new.txn_id
        INTO v_inserted, v_stored_account, v_stored_amount, v_stored_expires, v_stored_txn;
    IF NOT v_inserted THEN
        IF v_stored_account = v_account.account_id AND v_stored_amount = p_amount
           AND v_stored_expires IS NOT DISTINCT FROM v_expires THEN
            RETURN QUERY SELECT v_account.account_id, v_stored_txn, true, 0::bigint, 0::bigint;
            RETURN;
        END IF;
        RAISE EXCEPTION 'the credit id was already booked with other terms' USING ERRCODE = 'OB001';
    END IF;

    INSERT INTO ob_txn (txn_id, kind, currency) VALUES (v_txn, 'credit', v_account.currency);
    IF p_amount > 0 THEN
        INSERT INTO ob_lot (account_id, kind, source, credit_id, amount, remaining, expires_at, txn_id)
            VALUES (v_account.account_id, p_source, p_source, p_credit_id, p_amount, p_amount, v_expires, v_txn)
            RETURNING lot_id INTO v_lot;
        INSERT INTO ob_entry (txn_id, currency, book, owner, account_id, lot_id, amount) VALUES
            (v_txn, v_account.currency, 'lot', v_account.owner, v_account.account_id, v_lot, p_amount),
            (v_txn, v_account.currency, p_source, NULL, NULL, NULL, -p_amount);
        RETURN QUERY SELECT v_account.account_id, v_txn, false, ob_repay_from_lot(v_txn, v_lot), 0::bigint;
        RETURN;
    END IF;

    -- A negative adjustment takes credit from this account's lots in lot order; what they lack is debt.
    v_taken := ob_draw(v_txn, v_account.owner, v_account.currency, v_account.account_id, -p_amount, p_config);
    PERFORM ob_add_debt(v_txn, v_account.owner, v_account.currency, -p_amount - v_taken);
    INSERT INTO ob_entry (txn_id, currency, book, owner, account_id, lot_id, amount)
        VALUES (v_txn, v_account.currency, 'adjustment', NULL, NULL, NULL, -p_amount);
    RETURN QUERY SELECT v_account.account_id, v_txn, false, 0::bigint, -p_amount - v_taken;
END
$$;

-- ---------------------------------------------------------------------------------------------------------------
-- Reads. Plain SQL. They return numbers; the store turns them into names with the configuration.

-- An owner's accounts in a currency, in draw order, with what their drawable lots hold at `p_at_micros`, and the
-- owner's debt. No row when the owner has no account in the currency.
CREATE FUNCTION ob_balance_of(p_owner text, p_currency smallint, p_at_micros bigint, p_config jsonb)
    RETURNS TABLE (o_account_id text, o_label smallint, o_available bigint, o_debt bigint)
    LANGUAGE sql STABLE
BEGIN ATOMIC
    SELECT a.account_id, a.label,
           ob_clamp(coalesce((SELECT sum(l.remaining) FROM ob_lot l
                              WHERE l.account_id = a.account_id AND l.remaining > 0
                                AND (l.not_before IS NULL OR l.not_before <= ob_ts(p_at_micros))
                                AND (l.expires_at IS NULL OR l.expires_at > ob_ts(p_at_micros))), 0)),
           b.debt
    FROM ob_account a
    JOIN ob_balance b ON b.owner = a.owner AND b.currency = a.currency
    WHERE a.owner = p_owner AND a.currency = p_currency
    ORDER BY ob_label_rank(p_config, a.label), a.account_id;
END;

-- An account's lots, in draw order, drawable or not. Months and days as days since the epoch, times as
-- microseconds.
CREATE FUNCTION ob_lots_of(p_account_id text, p_config jsonb)
    RETURNS TABLE (o_kind text, o_credit_id text, o_month_day integer, o_amount bigint, o_remaining bigint,
                   o_expires_micros bigint)
    LANGUAGE sql STABLE
BEGIN ATOMIC
    SELECT l.kind, l.credit_id, ob_day(l.allowance_month), l.amount, l.remaining, ob_micros(l.expires_at)
    FROM ob_lot l
    WHERE l.account_id = p_account_id
    ORDER BY ob_lot_rank(p_config, l.kind),
             CASE WHEN ob_lot_soonest(p_config, l.kind) THEN l.expires_at END NULLS LAST, l.opened_at, l.lot_id;
END;

-- An owner's applied usage in a currency, per UTC day of occurrence, oldest first: the statement's daily lines.
CREATE FUNCTION ob_daily_usage(p_owner text, p_currency smallint)
    RETURNS TABLE (o_day integer, o_amount bigint)
    LANGUAGE sql STABLE
BEGIN ATOMIC
    SELECT ob_day(o.occurred_on), ob_clamp(sum(o.amount))
    FROM ob_event_outcome o
    WHERE o.state = 'applied' AND o.owner = p_owner AND o.currency = p_currency
    GROUP BY o.occurred_on
    ORDER BY o.occurred_on;
END;


-- ---------------------------------------------------------------------------------------------------------------
-- The monthly allowance and the reversal keep their bodies: they read `ob_account`'s columns, which keep their names,
-- and call the functions above by the types of those columns.

-- ---------------------------------------------------------------------------------------------------------------
-- Intake (ADR 0001, points 1 to 9; ADR 0004), again. The batch names currencies by number. The payload hash and the
-- price book name them by code, so the function turns each number into its code first; a number the configuration
-- does not list has no code, and the batch is refused `unknown_currency` (OB107), as it was for a code the operator
-- had not named. The rules are those of migration `…0006`, unchanged.

CREATE FUNCTION ob_intake(p_event_ids text[], p_owners text[], p_currencies smallint[], p_members text[], p_amounts bigint[], p_occurred_micros bigint[], p_meters text[], p_quantities bigint[], p_dimension_of integer[], p_dimension_keys text[], p_dimension_values text[], p_window_days integer, p_skew_micros bigint, p_config jsonb)
 RETURNS TABLE(o_event_id text, o_answer text)
 LANGUAGE plpgsql AS $$
DECLARE
    v_named      text;
    v_ids        text[];
    v_inserted   boolean[];
    v_conflicts  text;
    v_dimensions jsonb[];
    v_amounts    bigint[] := p_amounts;
    v_versions   uuid[];
    v_rated      record;
    v_codes      text[];
BEGIN
    IF coalesce(cardinality(p_event_ids), 0) > 1000 THEN
        RAISE EXCEPTION 'the batch holds more than 1000 events' USING ERRCODE = 'OB101';
    END IF;
    IF p_window_days < 1 OR p_skew_micros < 0
       OR cardinality(p_owners) <> cardinality(p_event_ids) OR cardinality(p_currencies) <> cardinality(p_event_ids)
       OR cardinality(p_members) <> cardinality(p_event_ids) OR cardinality(p_amounts) <> cardinality(p_event_ids)
       OR cardinality(p_occurred_micros) <> cardinality(p_event_ids)
       OR cardinality(p_meters) <> cardinality(p_event_ids) OR cardinality(p_quantities) <> cardinality(p_event_ids)
       OR cardinality(p_dimension_keys) IS DISTINCT FROM cardinality(p_dimension_of)
       OR cardinality(p_dimension_values) IS DISTINCT FROM cardinality(p_dimension_of)
       -- A row is priced or raw, never both nor neither; only a raw row has dimensions.
       OR EXISTS (SELECT 1 FROM unnest(p_amounts, p_meters, p_quantities) AS r(amount, meter, quantity)
                  WHERE (r.amount IS NULL) = (r.meter IS NULL) OR (r.meter IS NULL) <> (r.quantity IS NULL))
       OR EXISTS (SELECT 1 FROM unnest(p_dimension_of) AS d(of)
                  WHERE d.of IS NULL OR d.of < 1 OR d.of > cardinality(p_event_ids) OR p_meters[d.of] IS NULL) THEN
        RAISE EXCEPTION 'malformed intake call' USING ERRCODE = '22023';
    END IF;
    IF coalesce(cardinality(p_event_ids), 0) = 0 THEN
        RETURN;
    END IF;

    -- The batch names currencies by number; the payload hash and the price book name them by code. A number the
    -- configuration does not list has no code (NULL), and the check for it below refuses the batch.
    SELECT array_agg(ob_currency_code(p_config, c.number) ORDER BY c.pos) INTO v_codes
    FROM unnest(p_currencies) WITH ORDINALITY AS c(number, pos);

    -- Each raw row's dimensions as one object (a key given twice raises 22030: a malformed call).
    SELECT array_agg(CASE WHEN t.meter IS NOT NULL THEN coalesce(d.dimensions, '{}'::jsonb) END ORDER BY t.pos),
           array_agg(NULL::uuid ORDER BY t.pos)
    INTO v_dimensions, v_versions
    FROM unnest(p_meters) WITH ORDINALITY AS t(meter, pos)
    LEFT JOIN (SELECT k.of, jsonb_object_agg_unique(k.key, k.value) AS dimensions
               FROM unnest(p_dimension_of, p_dimension_keys, p_dimension_values) AS k(of, key, value)
               GROUP BY k.of) d ON d.of = t.pos;

    SELECT string_agg(n.i_event_id, ' ' ORDER BY n.first_position) INTO v_named
    FROM (SELECT r.i_event_id, min(r.i_position) AS first_position
          FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                              p_meters, p_quantities, v_dimensions, v_versions) r
          WHERE r.i_amount < 0 GROUP BY r.i_event_id) n;
    IF v_named IS NOT NULL THEN
        RAISE EXCEPTION 'the batch is refused: a negative amount' USING ERRCODE = 'OB102', DETAIL = v_named;
    END IF;

    SELECT string_agg(n.i_event_id, ' ' ORDER BY n.first_position) INTO v_named
    FROM (SELECT r.i_event_id, min(r.i_position) AS first_position
          FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                              p_meters, p_quantities, v_dimensions, v_versions) r
          WHERE r.i_quantity < 0 GROUP BY r.i_event_id) n;
    IF v_named IS NOT NULL THEN
        RAISE EXCEPTION 'the batch is refused: a negative quantity' USING ERRCODE = 'OB109', DETAIL = v_named;
    END IF;

    SELECT string_agg(n.i_event_id, ' ' ORDER BY n.first_position) INTO v_named
    FROM (SELECT r.i_event_id, min(r.i_position) AS first_position
          FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                              p_meters, p_quantities, v_dimensions, v_versions) r
          GROUP BY r.i_event_id HAVING count(DISTINCT r.i_payload_hash) > 1) n;
    IF v_named IS NOT NULL THEN
        RAISE EXCEPTION 'the batch is refused: a repeat that differs from its first copy'
            USING ERRCODE = 'OB103', DETAIL = v_named;
    END IF;

    SELECT string_agg(n.i_event_id, ' ' ORDER BY n.first_position) INTO v_named
    FROM (SELECT r.i_event_id, min(r.i_position) AS first_position
          FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                              p_meters, p_quantities, v_dimensions, v_versions) r
          WHERE r.i_currency IS NULL
          GROUP BY r.i_event_id) n;
    IF v_named IS NOT NULL THEN
        RAISE EXCEPTION 'the batch is refused: a currency the operator has not named'
            USING ERRCODE = 'OB107', DETAIL = v_named;
    END IF;

    -- The window: no earlier than the start of the UTC day `p_window_days - 1` days ago.
    SELECT string_agg(n.i_event_id, ' ' ORDER BY n.first_position) INTO v_named
    FROM (SELECT r.i_event_id, min(r.i_position) AS first_position
          FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                              p_meters, p_quantities, v_dimensions, v_versions) r
          WHERE ob_utc_day(r.i_occurred_at) < ob_utc_day(now()) - (p_window_days - 1)
          GROUP BY r.i_event_id) n;
    IF v_named IS NOT NULL THEN
        RAISE EXCEPTION 'the batch is refused: an event before the window' USING ERRCODE = 'OB105', DETAIL = v_named;
    END IF;

    -- ...and no later than now plus the skew allowance.
    SELECT string_agg(n.i_event_id, ' ' ORDER BY n.first_position) INTO v_named
    FROM (SELECT r.i_event_id, min(r.i_position) AS first_position
          FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                              p_meters, p_quantities, v_dimensions, v_versions) r
          WHERE r.i_occurred_at > now() + p_skew_micros * interval '1 microsecond'
          GROUP BY r.i_event_id) n;
    IF v_named IS NOT NULL THEN
        RAISE EXCEPTION 'the batch is refused: an event too far in the future'
            USING ERRCODE = 'OB106', DETAIL = v_named;
    END IF;

    -- Rating. The lock first, then a fresh snapshot sees every version written before it (see the guards above).
    IF EXISTS (SELECT 1 FROM unnest(p_meters) AS m(meter) WHERE m.meter IS NOT NULL) THEN
        LOCK TABLE ob_price_version IN ROW SHARE MODE;
        -- An id is named once, at its first copy: the copies are identical, so they rate alike.
        SELECT string_agg(x.i_event_id, ' ' ORDER BY x.i_position)
                   FILTER (WHERE x.is_first AND x.problem = 'meter') AS meter,
               string_agg(x.i_event_id, ' ' ORDER BY x.i_position)
                   FILTER (WHERE x.is_first AND x.problem = 'dimension') AS dimension,
               string_agg(x.i_event_id, ' ' ORDER BY x.i_position)
                   FILTER (WHERE x.is_first AND x.problem IS NULL AND x.amount > 9223372036854775807) AS overflow,
               array_agg(CASE WHEN x.amount <= 9223372036854775807 THEN x.amount::bigint END
                         ORDER BY x.i_position) AS amounts,
               array_agg(x.version ORDER BY x.i_position) AS versions
        INTO v_rated
        FROM (SELECT r.i_position, r.i_event_id,
                     r.i_position = min(r.i_position) OVER (PARTITION BY r.i_event_id) AS is_first,
                     p.o_problem AS problem, p.o_version AS version,
                     CASE WHEN r.i_meter IS NULL THEN r.i_amount::numeric
                          WHEN p.o_problem IS NULL
                              THEN ob_round_half_even(r.i_quantity::numeric * p.o_price_micros, p.o_per_units)
                     END AS amount
              FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                                  p_meters, p_quantities, v_dimensions, v_versions) r
              LEFT JOIN LATERAL ob_price_of(r.i_currency, r.i_meter, r.i_dimensions, r.i_occurred_at) p
                  ON r.i_meter IS NOT NULL) x;
        IF v_rated.meter IS NOT NULL THEN
            RAISE EXCEPTION 'the batch is refused: a meter with no price in the currency at that time'
                USING ERRCODE = 'OB110', DETAIL = v_rated.meter;
        END IF;
        IF v_rated.dimension IS NOT NULL THEN
            RAISE EXCEPTION 'the batch is refused: a meter with no price for these dimensions'
                USING ERRCODE = 'OB111', DETAIL = v_rated.dimension;
        END IF;
        IF v_rated.overflow IS NOT NULL THEN
            RAISE EXCEPTION 'the batch is refused: amounts that add up past the largest amount'
                USING ERRCODE = 'OB108', DETAIL = v_rated.overflow;
        END IF;
        v_amounts := v_rated.amounts;
        v_versions := v_rated.versions;
    END IF;

    -- Every event of an owner and currency whose distinct events add up past the largest amount.
    SELECT string_agg(n.i_event_id, ' ' ORDER BY n.first_position) INTO v_named
    FROM (SELECT r.i_event_id, min(r.i_position) AS first_position
          FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                              p_meters, p_quantities, v_dimensions, v_versions) r
          WHERE (r.i_owner, r.i_currency) IN (
              SELECT d.i_owner, d.i_currency
              FROM (SELECT DISTINCT u.i_event_id, u.i_owner, u.i_currency, u.i_amount
                    FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts,
                                        p_occurred_micros, p_meters, p_quantities, v_dimensions, v_versions) u) d
              GROUP BY d.i_owner, d.i_currency
              HAVING sum(d.i_amount::numeric) > 9223372036854775807)
          GROUP BY r.i_event_id) n;
    IF v_named IS NOT NULL THEN
        RAISE EXCEPTION 'the batch is refused: amounts that add up past the largest amount'
            USING ERRCODE = 'OB108', DETAIL = v_named;
    END IF;

    -- One statement writes the distinct events, in id order, or returns the rows already there.
    WITH batch AS (
        SELECT DISTINCT ON (r.i_event_id) r.*
        FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                            p_meters, p_quantities, v_dimensions, v_versions) r
        ORDER BY r.i_event_id, r.i_position
    ), written AS (
        INSERT INTO ob_usage_event AS e
            (event_id, occurred_on, occurred_at, owner, currency, member, amount, payload_hash, meter, quantity,
             dimensions, price_version)
        SELECT b.i_event_id, ob_utc_day(b.i_occurred_at), b.i_occurred_at, b.i_owner, p_currencies[b.i_position], b.i_member,
               b.i_amount, b.i_payload_hash, b.i_meter, b.i_quantity, b.i_dimensions, b.i_version
        FROM batch b
        ORDER BY b.i_event_id
        ON CONFLICT (event_id, occurred_on) DO SELECT
        RETURNING new.event_id AS event_id, old.event_id IS NULL AS inserted, new.payload_hash AS stored_hash
    )
    SELECT array_agg(w.event_id), array_agg(w.inserted),
           string_agg(CASE WHEN w.stored_hash <> b.i_payload_hash THEN w.event_id END, ' ' ORDER BY b.i_position)
    INTO v_ids, v_inserted, v_conflicts
    FROM written w JOIN batch b ON b.i_event_id = w.event_id;
    IF v_conflicts IS NOT NULL THEN
        RAISE EXCEPTION 'the batch is refused: an id already recorded for its day with another payload'
            USING ERRCODE = 'OB104', DETAIL = v_conflicts;
    END IF;

    RETURN QUERY
        SELECT r.i_event_id,
               CASE WHEN w.inserted AND r.i_position = f.first_position THEN 'accepted' ELSE 'replayed' END
        FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                            p_meters, p_quantities, v_dimensions, v_versions) r
        JOIN unnest(v_ids, v_inserted) AS w(event_id, inserted) ON w.event_id = r.i_event_id
        JOIN (SELECT u.i_event_id, min(u.i_position) AS first_position
              FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                                  p_meters, p_quantities, v_dimensions, v_versions) u
              GROUP BY u.i_event_id) f ON f.i_event_id = r.i_event_id
        ORDER BY r.i_position;
END
$$;


-- ---------------------------------------------------------------------------------------------------------------
-- The drain (ADR 0001, points 11 to 15, 22 and 23, amended), again: unchanged, but for the draw order it passes on.

CREATE FUNCTION ob_drain(p_limit integer, p_config jsonb)
 RETURNS TABLE(o_event_id text, o_occurred_day integer, o_state text, o_reason text, o_amount bigint, o_price_version uuid)
 LANGUAGE plpgsql AS $$
DECLARE
    v_ids      text[];
    v_days     date[];
    v_won_ids  text[];
    v_won_days date[];
    v_event    record;
    v_debt     bigint;
    v_avail    numeric;
    v_unpaid   numeric;
    v_txn      uuid;
    v_taken    bigint;
BEGIN
    SELECT coalesce(array_agg(t.event_id ORDER BY t.received_at, t.event_id), '{}'),
           coalesce(array_agg(t.occurred_on ORDER BY t.received_at, t.event_id), '{}')
    INTO v_ids, v_days
    FROM (SELECT e.event_id, e.occurred_on, e.received_at
          FROM ob_usage_event e
          WHERE e.state = 'received'
          ORDER BY e.received_at, e.event_id
          LIMIT greatest(p_limit, 0)
          FOR UPDATE SKIP LOCKED) t;
    IF cardinality(v_ids) = 0 THEN
        RETURN;
    END IF;

    WITH claimed AS (
        INSERT INTO ob_event_outcome (event_id, occurred_on, occurred_at, owner, currency, member, amount, state,
                                      meter, quantity, dimensions, price_version)
        SELECT e.event_id, e.occurred_on, e.occurred_at, e.owner, e.currency, e.member, e.amount, 'pending',
               e.meter, e.quantity, e.dimensions, e.price_version
        FROM ob_usage_event e
        JOIN unnest(v_ids, v_days) AS b(event_id, occurred_on)
          ON e.event_id = b.event_id AND e.occurred_on = b.occurred_on
        ORDER BY e.event_id, e.received_at, e.occurred_on
        ON CONFLICT (event_id) DO NOTHING
        RETURNING ob_event_outcome.event_id, ob_event_outcome.occurred_on
    )
    SELECT coalesce(array_agg(c.event_id), '{}'), coalesce(array_agg(c.occurred_on), '{}')
    INTO v_won_ids, v_won_days
    FROM claimed c;

    UPDATE ob_usage_event e SET state = 'refused', refusal = 'id_reused'
    FROM unnest(v_ids, v_days) AS b(event_id, occurred_on)
    WHERE e.event_id = b.event_id AND e.occurred_on = b.occurred_on
      AND NOT EXISTS (SELECT 1 FROM unnest(v_won_ids, v_won_days) AS w(event_id, occurred_on)
                      WHERE w.event_id = b.event_id AND w.occurred_on = b.occurred_on);

    PERFORM 1 FROM ob_balance bl
    WHERE (bl.owner, bl.currency) IN (SELECT o.owner, o.currency FROM ob_event_outcome o
                                      WHERE o.event_id = ANY (v_won_ids))
    ORDER BY bl.owner, bl.currency
    FOR UPDATE;

    FOR v_event IN
        SELECT o.event_id, o.owner, o.currency, o.amount
        FROM ob_event_outcome o
        WHERE o.event_id = ANY (v_won_ids)
        ORDER BY o.owner, o.currency, o.occurred_at, o.event_id
    LOOP
        SELECT bl.debt INTO v_debt
        FROM ob_balance bl WHERE bl.owner = v_event.owner AND bl.currency = v_event.currency;
        IF NOT FOUND THEN
            UPDATE ob_event_outcome o SET state = 'refused', reason = 'unknown_account'
            WHERE o.event_id = v_event.event_id;
            CONTINUE;
        END IF;
        IF v_event.amount = 0 THEN
            UPDATE ob_event_outcome o SET state = 'applied' WHERE o.event_id = v_event.event_id;
            CONTINUE;
        END IF;
        SELECT coalesce(sum(l.remaining), 0) INTO v_avail
        FROM ob_lot l JOIN ob_account a ON a.account_id = l.account_id
        WHERE a.owner = v_event.owner AND a.currency = v_event.currency AND l.remaining > 0
          AND (l.not_before IS NULL OR l.not_before <= now())
          AND (l.expires_at IS NULL OR l.expires_at > now());
        v_unpaid := greatest(v_event.amount - v_avail, 0);
        IF v_debt + v_unpaid > 9223372036854775807 THEN
            UPDATE ob_event_outcome o SET state = 'refused', reason = 'overflow' WHERE o.event_id = v_event.event_id;
            CONTINUE;
        END IF;
        v_txn := uuidv7();
        INSERT INTO ob_txn (txn_id, kind, currency, event_id)
            VALUES (v_txn, 'usage', v_event.currency, v_event.event_id);
        v_taken := ob_draw(v_txn, v_event.owner, v_event.currency, NULL, v_event.amount, p_config);
        PERFORM ob_add_debt(v_txn, v_event.owner, v_event.currency, v_event.amount - v_taken);
        INSERT INTO ob_entry (txn_id, currency, book, owner, account_id, lot_id, amount)
            VALUES (v_txn, v_event.currency, 'revenue', NULL, NULL, NULL, v_event.amount);
        UPDATE ob_event_outcome o SET state = 'applied' WHERE o.event_id = v_event.event_id;
    END LOOP;

    UPDATE ob_usage_event e SET state = o.state, refusal = o.reason
    FROM ob_event_outcome o
    JOIN unnest(v_won_ids, v_won_days) AS w(event_id, occurred_on)
      ON w.event_id = o.event_id AND w.occurred_on = o.occurred_on
    WHERE e.event_id = o.event_id AND e.occurred_on = o.occurred_on;

    RETURN QUERY
        SELECT e.event_id, ob_day(e.occurred_on), e.state, e.refusal, e.amount, e.price_version
        FROM unnest(v_ids, v_days) WITH ORDINALITY AS b(event_id, occurred_on, pos)
        JOIN ob_usage_event e ON e.event_id = b.event_id AND e.occurred_on = b.occurred_on
        ORDER BY b.pos;
END
$$;


-- ---------------------------------------------------------------------------------------------------------------
-- The allowed read (migration `…0008`), again: unchanged, but for the currency's type.

CREATE FUNCTION ob_allowed(p_owner text, p_currency smallint, p_member text, p_at_micros bigint, p_debt_limit ob_comparison, p_balance ob_comparison, p_member_cap ob_comparison)
 RETURNS TABLE(o_refused text, o_balance bigint, o_available bigint, o_debt bigint, o_debt_limit bigint, o_past_limit boolean, o_member_spent bigint, o_member_cap bigint, o_member_remaining bigint)
 LANGUAGE sql STABLE
BEGIN ATOMIC
 SELECT
         CASE
             WHEN ob_reached(ob_allowed.p_debt_limit, (x.debt)::numeric, (x.debt_limit)::numeric) THEN 'debt_limit'::text
             WHEN ob_reached(ob_allowed.p_balance, (x.debt)::numeric, x.available) THEN 'balance'::text
             WHEN ob_reached(ob_allowed.p_member_cap, x.spent, (x.cap)::numeric) THEN 'member_cap'::text
             ELSE NULL::text
         END AS "case",
     ob_clamp((x.available - (x.debt)::numeric)) AS ob_clamp,
     ob_clamp(x.available) AS ob_clamp,
     x.debt,
     x.debt_limit,
     (EXISTS ( SELECT 1
            FROM ob_past_debt_limit p
           WHERE ((p.owner = ob_allowed.p_owner) AND (p.currency = ob_allowed.p_currency)))) AS "exists",
     ob_clamp(x.spent) AS ob_clamp,
     x.cap,
     ob_clamp(((x.cap)::numeric - x.spent)) AS ob_clamp
    FROM ( SELECT COALESCE(( SELECT sum(l.remaining) AS sum
                    FROM (ob_lot l
                      JOIN ob_account a ON ((a.account_id = l.account_id)))
                   WHERE ((a.owner = ob_allowed.p_owner) AND (a.currency = ob_allowed.p_currency) AND (l.remaining > 0) AND ((l.not_before IS NULL) OR (l.not_before <= ob_ts(ob_allowed.p_at_micros))) AND ((l.expires_at IS NULL) OR (l.expires_at > ob_ts(ob_allowed.p_at_micros))))), (0)::numeric) AS available,
             COALESCE(( SELECT b.debt
                    FROM ob_balance b
                   WHERE ((b.owner = ob_allowed.p_owner) AND (b.currency = ob_allowed.p_currency))), (0)::bigint) AS debt,
             ( SELECT b.debt_limit
                    FROM ob_balance b
                   WHERE ((b.owner = ob_allowed.p_owner) AND (b.currency = ob_allowed.p_currency))) AS debt_limit,
             ( SELECT m.cap
                    FROM ob_member_cap m
                   WHERE ((m.owner = ob_allowed.p_owner) AND (m.currency = ob_allowed.p_currency) AND (m.member = ob_allowed.p_member))) AS cap,
             COALESCE(( SELECT sum(o.amount) AS sum
                    FROM ob_event_outcome o
                   WHERE ((o.state = 'applied'::text) AND (o.owner = ob_allowed.p_owner) AND (o.currency = ob_allowed.p_currency) AND (o.member = ob_allowed.p_member) AND (o.occurred_at >= date_trunc('month'::text, ob_ts(ob_allowed.p_at_micros), 'UTC'::text)) AND (o.occurred_at < (date_trunc('month'::text, ob_ts(ob_allowed.p_at_micros), 'UTC'::text) + '1 mon'::interval)))), (0)::numeric) AS spent) x;
END;


-- ---------------------------------------------------------------------------------------------------------------
-- Rating and the price list (ADR 0004), again. A price is of a currency's code, as the sealed list names it; the
-- configuration says which codes the operator named.

CREATE FUNCTION ob_rate(p_currency smallint, p_meter text, p_quantity bigint, p_dimension_keys text[], p_dimension_values text[], p_occurred_micros bigint, p_config jsonb)
 RETURNS TABLE(o_amount bigint, o_version uuid)
 LANGUAGE plpgsql AS $$
DECLARE
    v_price  record;
    v_amount numeric;
BEGIN
    IF p_quantity < 0 THEN
        RAISE EXCEPTION 'a negative quantity' USING ERRCODE = 'OB109';
    END IF;
    IF ob_currency_code(p_config, p_currency) IS NULL THEN
        RAISE EXCEPTION 'a currency the operator has not named' USING ERRCODE = 'OB107';
    END IF;
    SELECT * INTO v_price
    FROM ob_price_of(ob_currency_code(p_config, p_currency), p_meter, ob_dimensions(p_dimension_keys, p_dimension_values),
                     ob_ts(p_occurred_micros));
    IF v_price.o_problem = 'meter' THEN
        RAISE EXCEPTION 'the meter has no price in the currency at that time' USING ERRCODE = 'OB110';
    ELSIF v_price.o_problem = 'dimension' THEN
        RAISE EXCEPTION 'the meter has no price for these dimensions' USING ERRCODE = 'OB111';
    END IF;
    v_amount := ob_round_half_even(p_quantity::numeric * v_price.o_price_micros, v_price.o_per_units);
    IF v_amount > 9223372036854775807 THEN
        RAISE EXCEPTION 'an amount past the largest amount' USING ERRCODE = 'OB108';
    END IF;
    RETURN QUERY SELECT v_amount::bigint, v_price.o_version;
END
$$;


CREATE FUNCTION ob_load_price_list(p_effective_from text, p_top integer[], p_meter_names text[], p_meter_units text[], p_meter_lines integer[], p_meter_columns integer[], p_meter_dimension_of integer[], p_meter_dimensions text[], p_price_meters text[], p_price_currencies text[], p_price_micros bigint[], p_price_per bigint[], p_price_lines integer[], p_price_columns integer[], p_price_dimension_of integer[], p_price_dimension_keys text[], p_price_dimension_values text[], p_config jsonb)
 RETURNS TABLE(o_version_id uuid, o_effective_micros bigint, o_content_hash text, o_replayed boolean)
 LANGUAGE plpgsql AS $$
DECLARE
    v_effective timestamptz;
    v_shape     text := translate(p_effective_from, '0123456789', '9999999999');
    v_code      text;
    v_at        text;
    v_meters    jsonb;
    v_prices    jsonb;
    v_hash      bytea;
    v_version   uuid;
    v_stored    timestamptz;
BEGIN
    IF cardinality(p_top) IS DISTINCT FROM 6
       OR cardinality(p_meter_units) IS DISTINCT FROM cardinality(p_meter_names)
       OR cardinality(p_meter_lines) IS DISTINCT FROM cardinality(p_meter_names)
       OR cardinality(p_meter_columns) IS DISTINCT FROM cardinality(p_meter_names)
       OR cardinality(p_meter_dimensions) IS DISTINCT FROM cardinality(p_meter_dimension_of)
       OR cardinality(p_price_currencies) IS DISTINCT FROM cardinality(p_price_meters)
       OR cardinality(p_price_micros) IS DISTINCT FROM cardinality(p_price_meters)
       OR cardinality(p_price_per) IS DISTINCT FROM cardinality(p_price_meters)
       OR cardinality(p_price_lines) IS DISTINCT FROM cardinality(p_price_meters)
       OR cardinality(p_price_columns) IS DISTINCT FROM cardinality(p_price_meters)
       OR cardinality(p_price_dimension_keys) IS DISTINCT FROM cardinality(p_price_dimension_of)
       OR cardinality(p_price_dimension_values) IS DISTINCT FROM cardinality(p_price_dimension_of)
       OR EXISTS (SELECT 1 FROM unnest(p_meter_dimension_of) i WHERE i IS NULL OR i < 1
                                                                 OR i > cardinality(p_meter_names))
       OR EXISTS (SELECT 1 FROM unnest(p_price_dimension_of) i WHERE i IS NULL OR i < 1
                                                                 OR i > cardinality(p_price_meters)) THEN
        RAISE EXCEPTION 'malformed price list call' USING ERRCODE = '22023';
    END IF;

    -- The time: `YYYY-MM-DDTHH:MM:SS`, an optional fraction of one to six digits, and `Z`. Checked by its shape,
    -- digit for digit, so neither a locale nor the session's time zone nor PostgreSQL's words (`now`, `epoch`) count.
    v_at := p_top[1] || ' ' || p_top[2] || ' effective_from';
    IF p_effective_from IS NULL
       OR NOT (v_shape = '9999-99-99T99:99:99Z' OR v_shape ~ '^9999-99-99T99:99:99\.9{1,6}Z$') THEN
        RAISE EXCEPTION 'the price list is refused: a value outside its form' USING ERRCODE = 'OB201', DETAIL = v_at;
    END IF;
    BEGIN
        v_effective := replace(p_effective_from, 'Z', '+00:00')::timestamptz;
    EXCEPTION WHEN datetime_field_overflow OR invalid_datetime_format THEN
        RAISE EXCEPTION 'the price list is refused: a value outside its form' USING ERRCODE = 'OB201', DETAIL = v_at;
    END;

    -- The meters.
    IF coalesce(cardinality(p_meter_names), 0) NOT BETWEEN 1 AND 1000 THEN
        RAISE EXCEPTION 'the price list is refused: a value outside its form'
            USING ERRCODE = 'OB201', DETAIL = p_top[3] || ' ' || p_top[4] || ' meters';
    END IF;
    SELECT x.at INTO v_at FROM (
        SELECT m.line || ' ' || m.col || ' meters[' || (m.i - 1) || '].name' AS at, m.i, 1 AS field
        FROM unnest(p_meter_names, p_meter_lines, p_meter_columns) WITH ORDINALITY AS m(name, line, col, i)
        WHERE m.name IS NULL OR NOT ob_is_name(m.name)
        UNION ALL
        SELECT m.line || ' ' || m.col || ' meters[' || (m.i - 1) || '].unit', m.i, 2
        FROM unnest(p_meter_units, p_meter_lines, p_meter_columns) WITH ORDINALITY AS m(unit, line, col, i)
        WHERE m.unit IS NOT NULL AND NOT ob_is_name(m.unit)
        UNION ALL
        SELECT p_meter_lines[d.of] || ' ' || p_meter_columns[d.of] || ' meters[' || (d.of - 1) || '].dimensions',
               d.of, 3
        FROM unnest(p_meter_dimension_of) AS d(of)
        GROUP BY d.of HAVING count(*) > 16
        UNION ALL
        SELECT p_meter_lines[d.of] || ' ' || p_meter_columns[d.of] || ' meters[' || (d.of - 1) || '].dimensions['
                   || (d.position - 1) || ']', d.of, 4
        FROM (SELECT e.of, e.name, row_number() OVER (PARTITION BY e.of ORDER BY e.n) AS position
              FROM unnest(p_meter_dimension_of, p_meter_dimensions) WITH ORDINALITY AS e(of, name, n)) d
        WHERE d.name IS NULL OR NOT ob_is_name(d.name)
    ) x ORDER BY x.i, x.field LIMIT 1;
    IF v_at IS NOT NULL THEN
        RAISE EXCEPTION 'the price list is refused: a value outside its form' USING ERRCODE = 'OB201', DETAIL = v_at;
    END IF;

    -- A meter or one of its dimension keys given twice: the later copy is named.
    SELECT x.at INTO v_at FROM (
        SELECT m.line || ' ' || m.col || ' meters[' || (m.i - 1) || '].name' AS at, m.i, 1 AS field
        FROM (SELECT n.line, n.col, n.i, row_number() OVER (PARTITION BY n.name ORDER BY n.i) AS copy
              FROM unnest(p_meter_names, p_meter_lines, p_meter_columns) WITH ORDINALITY AS n(name, line, col, i)) m
        WHERE m.copy > 1
        UNION ALL
        SELECT p_meter_lines[d.of] || ' ' || p_meter_columns[d.of] || ' meters[' || (d.of - 1) || '].dimensions['
                   || (d.position - 1) || ']', d.of, 2
        FROM (SELECT e.of, row_number() OVER (PARTITION BY e.of ORDER BY e.n) AS position,
                     row_number() OVER (PARTITION BY e.of, e.name ORDER BY e.n) AS copy
              FROM unnest(p_meter_dimension_of, p_meter_dimensions) WITH ORDINALITY AS e(of, name, n)) d
        WHERE d.copy > 1
    ) x ORDER BY x.i, x.field LIMIT 1;
    IF v_at IS NOT NULL THEN
        RAISE EXCEPTION 'the price list is refused: a meter, a dimension or a price given twice'
            USING ERRCODE = 'OB202', DETAIL = v_at;
    END IF;

    -- The prices: one to 100000.
    IF coalesce(cardinality(p_price_meters), 0) NOT BETWEEN 1 AND 100000 THEN
        RAISE EXCEPTION 'the price list is refused: a value outside its form'
            USING ERRCODE = 'OB201', DETAIL = p_top[5] || ' ' || p_top[6] || ' prices';
    END IF;

    -- Each price, in order, field by field; the first price that breaks a rule is named, with its first bad field.
    WITH price AS (
        SELECT p.*
        FROM unnest(p_price_meters, p_price_currencies, p_price_micros, p_price_per, p_price_lines, p_price_columns)
             WITH ORDINALITY AS p(meter, currency, micros, per, line, col, i)
    ), given AS (
        SELECT g.of, jsonb_agg(g.key ORDER BY g.key COLLATE "C") AS keys,
               bool_and(g.key IS NOT NULL AND g.value IS NOT NULL AND ob_is_name(g.key) AND ob_is_id(g.value, 128))
                   AND count(*) <= 16 AND count(DISTINCT g.key) = count(*) AS well_formed
        FROM unnest(p_price_dimension_of, p_price_dimension_keys, p_price_dimension_values) AS g(of, key, value)
        GROUP BY g.of
    ), declared AS (
        SELECT m.name, m.i,
               coalesce((SELECT jsonb_agg(d.name ORDER BY d.name COLLATE "C")
                         FROM unnest(p_meter_dimension_of, p_meter_dimensions) AS d(of, name)
                         WHERE d.of = m.i), '[]'::jsonb) AS keys
        FROM unnest(p_meter_names) WITH ORDINALITY AS m(name, i)
    ), problem AS (
        SELECT p.i, f.field, f.code, f.key
        FROM price p
        LEFT JOIN declared m ON m.name = p.meter
        LEFT JOIN given g ON g.of = p.i
        CROSS JOIN LATERAL (VALUES
            (1, 'OB203', 'meter', m.name IS NULL),
            (2, 'OB204', 'currency', p.currency IS NULL
                                     OR NOT ob_currency_listed(p_config, p.currency)),
            (3, 'OB201', 'price_micros', p.micros IS NULL OR p.micros < 0),
            (4, 'OB201', 'per', p.per IS NOT NULL AND p.per < 1),
            (5, 'OB201', 'dimensions', g.of IS NOT NULL AND NOT g.well_formed),
            (6, 'OB203', 'dimensions', m.name IS NOT NULL AND coalesce(g.keys, '[]'::jsonb) <> m.keys)
        ) AS f(field, code, key, broken)
        WHERE f.broken
    )
    SELECT x.code, p.line || ' ' || p.col || ' prices[' || (p.i - 1) || '].' || x.key
    INTO v_code, v_at
    FROM problem x JOIN price p ON p.i = x.i
    ORDER BY x.i, x.field
    LIMIT 1;
    IF v_at IS NOT NULL THEN
        CASE v_code
            WHEN 'OB203' THEN
                RAISE EXCEPTION 'the price list is refused: a price that does not fit its meter'
                    USING ERRCODE = 'OB203', DETAIL = v_at;
            WHEN 'OB204' THEN
                RAISE EXCEPTION 'the price list is refused: a currency the operator has not named'
                    USING ERRCODE = 'OB204', DETAIL = v_at;
            ELSE
                RAISE EXCEPTION 'the price list is refused: a value outside its form'
                    USING ERRCODE = 'OB201', DETAIL = v_at;
        END CASE;
    END IF;

    -- The document, as the hash reads it.
    SELECT coalesce(jsonb_agg(jsonb_build_object(
               'meter', m.name, 'unit', m.unit,
               'dimensions', coalesce((SELECT jsonb_agg(d.name)
                                       FROM unnest(p_meter_dimension_of, p_meter_dimensions) AS d(of, name)
                                       WHERE d.of = m.i), '[]'::jsonb))), '[]'::jsonb)
    INTO v_meters
    FROM unnest(p_meter_names, p_meter_units) WITH ORDINALITY AS m(name, unit, i);
    SELECT jsonb_agg(jsonb_build_object(
               'meter', p.meter, 'currency', p.currency,
               'dimensions', coalesce((SELECT jsonb_object_agg(g.key, g.value)
                                       FROM unnest(p_price_dimension_of, p_price_dimension_keys,
                                                   p_price_dimension_values) AS g(of, key, value)
                                       WHERE g.of = p.i), '{}'::jsonb),
               'price_micros', p.micros, 'per_units', coalesce(p.per, 1)))
    INTO v_prices
    FROM unnest(p_price_meters, p_price_currencies, p_price_micros, p_price_per) WITH ORDINALITY
         AS p(meter, currency, micros, per, i);

    -- A price given twice: same meter, currency and dimensions. The later copy is named.
    SELECT x.line || ' ' || x.col || ' prices[' || (x.i - 1) || ']' INTO v_at
    FROM (SELECT p.i, p_price_lines[p.i] AS line, p_price_columns[p.i] AS col,
                 row_number() OVER (PARTITION BY p.value ->> 'meter', p.value ->> 'currency', p.value -> 'dimensions'
                                    ORDER BY p.i) AS copy
          FROM jsonb_array_elements(v_prices) WITH ORDINALITY AS p(value, i)) x
    WHERE x.copy > 1
    ORDER BY x.i
    LIMIT 1;
    IF v_at IS NOT NULL THEN
        RAISE EXCEPTION 'the price list is refused: a meter, a dimension or a price given twice'
            USING ERRCODE = 'OB202', DETAIL = v_at;
    END IF;

    v_hash := ob_price_content_hash(v_effective, v_meters, v_prices);
    v_at := p_top[1] || ' ' || p_top[2] || ' effective_from';

    -- Under the lock: no intake rates while a version is written, and two loaders take turns.
    LOCK TABLE ob_price_version IN EXCLUSIVE MODE;

    SELECT v.version_id, v.effective_from INTO v_version, v_stored
    FROM ob_price_version v WHERE v.content_hash = v_hash;
    IF FOUND THEN
        RETURN QUERY SELECT v_version, ob_micros(v_stored), encode(v_hash, 'hex'), true;
        RETURN;
    END IF;
    IF ob_price_back_dated(v_effective) THEN
        RAISE EXCEPTION 'the version would take effect before now or before an event already rated'
            USING ERRCODE = 'OB205', DETAIL = v_at;
    END IF;
    IF EXISTS (SELECT 1 FROM ob_price_version v WHERE v.effective_from = v_effective) THEN
        RAISE EXCEPTION 'another version takes effect at the same time' USING ERRCODE = 'OB206', DETAIL = v_at;
    END IF;

    v_version := uuidv7();
    INSERT INTO ob_price_meter (version_id, meter, unit)
        SELECT v_version, m.value ->> 'meter', m.value ->> 'unit' FROM jsonb_array_elements(v_meters) m;
    INSERT INTO ob_price_dimension (version_id, meter, dimension)
        SELECT v_version, m.value ->> 'meter', d.value
        FROM jsonb_array_elements(v_meters) m, jsonb_array_elements_text(m.value -> 'dimensions') d;
    INSERT INTO ob_price (version_id, meter, currency, dimensions, price_micros, per_units)
        SELECT v_version, p.value ->> 'meter', p.value ->> 'currency', p.value -> 'dimensions',
               (p.value ->> 'price_micros')::bigint, (p.value ->> 'per_units')::bigint
        FROM jsonb_array_elements(v_prices) p;
    INSERT INTO ob_price_version (version_id, effective_from, content_hash) VALUES (v_version, v_effective, v_hash);

    RETURN QUERY SELECT v_version, ob_micros(v_effective), encode(v_hash, 'hex'), false;
END
$$;


-- ---------------------------------------------------------------------------------------------------------------
-- Top-ups (ADR 0003), again, over the new types. A payment read back carries the provider's currency and label; the
-- store sends 0 for one the configuration does not list, which never equals a stored number, so it is the same
-- mismatch as before and nothing is stored for it.

CREATE FUNCTION ob_record_top_up(p_payment_id text, p_key text, p_owner text, p_currency smallint, p_label smallint, p_amount bigint)
 RETURNS boolean
 LANGUAGE plpgsql AS $$
DECLARE
    v_inserted boolean;
    v_stored   ob_top_up%ROWTYPE;
BEGIN
    IF p_amount IS NULL OR p_amount <= 0 THEN
        RAISE EXCEPTION 'the amount of a top-up is positive' USING ERRCODE = 'OB009';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM ob_account a
                   WHERE a.owner = p_owner AND a.currency = p_currency AND a.label = p_label) THEN
        RAISE EXCEPTION 'no such account' USING ERRCODE = 'OB002';
    END IF;
    INSERT INTO ob_top_up (payment_id, idem_key, owner, currency, label, amount)
        VALUES (p_payment_id, p_key, p_owner, p_currency, p_label, p_amount)
        ON CONFLICT (payment_id) DO NOTHING
        RETURNING true INTO v_inserted;
    IF v_inserted THEN
        RETURN false;
    END IF;
    SELECT t.* INTO v_stored FROM ob_top_up t WHERE t.payment_id = p_payment_id FOR UPDATE;
    IF v_stored.state = 'mismatched' AND v_stored.mismatch_field = 'unrecorded' AND v_stored.idem_key IS NULL
       AND (v_stored.owner, v_stored.currency, v_stored.label, v_stored.amount)
           IS NOT DISTINCT FROM (p_owner, p_currency, p_label, p_amount) THEN
        UPDATE ob_top_up SET idem_key = p_key, state = 'pending', mismatch_field = NULL, last_read_at = NULL
            WHERE payment_id = p_payment_id;
        RETURN false;
    END IF;
    IF (v_stored.idem_key, v_stored.owner, v_stored.currency, v_stored.label, v_stored.amount)
       IS DISTINCT FROM (p_key, p_owner, p_currency, p_label, p_amount) THEN
        RAISE EXCEPTION 'the payment was already recorded as another top-up' USING ERRCODE = 'OB011';
    END IF;
    RETURN true;
END
$$;


CREATE FUNCTION ob_settle_top_up(p_payment_id text, p_status text, p_owner text, p_currency smallint, p_label smallint, p_amount bigint, p_unrecorded text, p_config jsonb)
 RETURNS TABLE(o_outcome text, o_field text, o_account_id text, o_txn_id uuid, o_replayed boolean, o_repaid bigint, o_debt_added bigint, o_marked boolean)
 LANGUAGE plpgsql AS $$
DECLARE
    v_top      ob_top_up%ROWTYPE;
    v_field    text;
    v_inserted boolean;
    v_fits     boolean;
BEGIN
    IF p_status IS NULL OR p_status NOT IN ('pending', 'succeeded', 'canceled')
       OR p_unrecorded IS NULL OR p_unrecorded NOT IN ('refuse', 'credit') THEN
        RAISE EXCEPTION 'ob_settle_top_up: a status or a policy that is not one' USING ERRCODE = 'OB900';
    END IF;
    SELECT t.* INTO v_top FROM ob_top_up t WHERE t.payment_id = p_payment_id FOR UPDATE;

    IF NOT FOUND THEN
        IF p_status = 'canceled' THEN
            RETURN QUERY SELECT 'canceled', NULL::text, NULL::text, NULL::uuid, false, 0::bigint, 0::bigint, false;
        ELSIF p_status = 'pending' THEN
            RETURN QUERY SELECT 'pending', NULL::text, NULL::text, NULL::uuid, false, 0::bigint, 0::bigint, false;
        ELSIF p_owner IS NULL OR p_label IS NULL THEN
            RETURN QUERY SELECT 'not_ours', NULL::text, NULL::text, NULL::uuid, false, 0::bigint, 0::bigint, false;
        ELSIF p_unrecorded = 'refuse' THEN
            v_fits := ob_is_id(p_payment_id, 255) AND ob_is_id(p_owner, 255) AND p_amount > 0
                      AND p_currency > 0 AND p_label > 0;
            IF v_fits THEN
                INSERT INTO ob_top_up (payment_id, idem_key, owner, currency, label, amount, state, mismatch_field,
                                       last_read_at)
                    VALUES (p_payment_id, NULL, p_owner, p_currency, p_label, p_amount, 'mismatched', 'unrecorded',
                            clock_timestamp())
                    ON CONFLICT (payment_id) DO NOTHING
                    RETURNING true INTO v_inserted;
            END IF;
            -- Another call recorded it first: it is not this call's mark.
            RETURN QUERY SELECT 'mismatch', 'unrecorded', NULL::text, NULL::uuid, false, 0::bigint, 0::bigint,
                                (v_inserted IS NOT NULL OR NOT v_fits);
        ELSE
            RETURN QUERY SELECT 'credited', NULL::text, c.o_account_id, c.o_txn_id, c.o_replayed, c.o_repaid,
                                c.o_debt_added, false
                FROM ob_credit('payment', p_payment_id, NULL, p_owner, p_currency, p_label, p_amount, NULL, p_config) c;
        END IF;
        RETURN;
    END IF;

    IF v_top.state IN ('mismatched', 'resolved_dismissed') THEN
        RETURN QUERY SELECT 'mismatch', v_top.mismatch_field, NULL::text, NULL::uuid, false, 0::bigint, 0::bigint,
                            false;
        RETURN;
    END IF;
    IF v_top.state = 'canceled' THEN
        RETURN QUERY SELECT 'canceled', NULL::text, NULL::text, NULL::uuid, false, 0::bigint, 0::bigint, false;
        RETURN;
    END IF;
    IF v_top.state IN ('credited', 'resolved_credited') THEN
        -- Booked already: the credit of the recorded terms answers again as a replay.
        RETURN QUERY SELECT 'credited', NULL::text, c.o_account_id, c.o_txn_id, c.o_replayed, c.o_repaid,
                            c.o_debt_added, false
            FROM ob_credit('payment', v_top.payment_id, NULL, v_top.owner, v_top.currency, v_top.label,
                           v_top.amount, NULL, p_config) c;
        RETURN;
    END IF;

    -- Pending, or expired (not read any more, but still settled by a webhook or an operator).
    IF p_status = 'canceled' THEN
        UPDATE ob_top_up SET state = 'canceled', last_read_at = clock_timestamp()
            WHERE payment_id = v_top.payment_id;
        RETURN QUERY SELECT 'canceled', NULL::text, NULL::text, NULL::uuid, false, 0::bigint, 0::bigint, false;
        RETURN;
    END IF;
    v_field := CASE
        WHEN p_owner IS DISTINCT FROM v_top.owner THEN 'owner'
        WHEN p_label IS DISTINCT FROM v_top.label THEN 'label'
        WHEN p_currency IS DISTINCT FROM v_top.currency THEN 'currency'
        WHEN p_amount IS DISTINCT FROM v_top.amount THEN 'amount'
    END;
    IF v_field IS NOT NULL THEN
        UPDATE ob_top_up SET state = 'mismatched', mismatch_field = v_field, last_read_at = clock_timestamp()
            WHERE payment_id = v_top.payment_id;
        RETURN QUERY SELECT 'mismatch', v_field, NULL::text, NULL::uuid, false, 0::bigint, 0::bigint, true;
        RETURN;
    END IF;
    IF p_status = 'pending' THEN
        IF v_top.state = 'pending' THEN
            UPDATE ob_top_up SET last_read_at = clock_timestamp() WHERE payment_id = v_top.payment_id;
        END IF;
        RETURN QUERY SELECT 'pending', NULL::text, NULL::text, NULL::uuid, false, 0::bigint, 0::bigint, false;
        RETURN;
    END IF;
    -- Succeeded and agreeing: book the recorded terms.
    RETURN QUERY SELECT 'credited', NULL::text, c.o_account_id, c.o_txn_id, c.o_replayed, c.o_repaid,
                        c.o_debt_added, false
        FROM ob_credit('payment', v_top.payment_id, NULL, v_top.owner, v_top.currency, v_top.label,
                       v_top.amount, NULL, p_config) c;
    UPDATE ob_top_up SET state = 'credited', last_read_at = clock_timestamp() WHERE payment_id = v_top.payment_id;
END
$$;


CREATE FUNCTION ob_resolve_top_up(p_payment_id text, p_outcome text, p_by text, p_config jsonb)
 RETURNS TABLE(o_outcome text, o_field text, o_account_id text, o_txn_id uuid, o_replayed boolean, o_repaid bigint, o_debt_added bigint)
 LANGUAGE plpgsql AS $$
DECLARE
    v_top ob_top_up%ROWTYPE;
BEGIN
    IF p_outcome IS NULL OR p_outcome NOT IN ('credit_recorded', 'dismiss') OR p_by IS NULL
       OR NOT ob_is_id(p_by, 255) THEN
        RAISE EXCEPTION 'ob_resolve_top_up: an outcome or an operator that is not one' USING ERRCODE = 'OB900';
    END IF;
    SELECT t.* INTO v_top FROM ob_top_up t WHERE t.payment_id = p_payment_id FOR UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'no such payment' USING ERRCODE = 'OB007';
    END IF;

    IF v_top.state IN ('resolved_credited', 'resolved_dismissed') THEN
        IF (v_top.state = 'resolved_credited') <> (p_outcome = 'credit_recorded') THEN
            RAISE EXCEPTION 'the top-up was resolved the other way' USING ERRCODE = 'OB013';
        END IF;
        IF v_top.state = 'resolved_credited' THEN
            RETURN QUERY SELECT 'credit_recorded', v_top.mismatch_field, c.o_account_id, c.o_txn_id, c.o_replayed,
                                c.o_repaid, c.o_debt_added
                FROM ob_credit('payment', v_top.payment_id, NULL, v_top.owner, v_top.currency, v_top.label,
                               v_top.amount, NULL, p_config) c;
        ELSE
            RETURN QUERY SELECT 'dismiss', v_top.mismatch_field, NULL::text, NULL::uuid, true, 0::bigint,
                                0::bigint;
        END IF;
        RETURN;
    END IF;
    IF v_top.state <> 'mismatched' THEN
        RAISE EXCEPTION 'the top-up is not mismatched' USING ERRCODE = 'OB012';
    END IF;

    IF p_outcome = 'dismiss' THEN
        UPDATE ob_top_up SET state = 'resolved_dismissed', resolved_at = clock_timestamp(), resolved_by = p_by
            WHERE payment_id = v_top.payment_id;
        RETURN QUERY SELECT 'dismiss', v_top.mismatch_field, NULL::text, NULL::uuid, false, 0::bigint, 0::bigint;
        RETURN;
    END IF;
    IF v_top.idem_key IS NULL THEN
        RAISE EXCEPTION 'no top-up was recorded for the payment: only a dismissal' USING ERRCODE = 'OB014';
    END IF;
    RETURN QUERY SELECT 'credit_recorded', v_top.mismatch_field, c.o_account_id, c.o_txn_id, c.o_replayed,
                        c.o_repaid, c.o_debt_added
        FROM ob_credit('payment', v_top.payment_id, NULL, v_top.owner, v_top.currency, v_top.label,
                       v_top.amount, NULL, p_config) c;
    UPDATE ob_top_up SET state = 'resolved_credited', resolved_at = clock_timestamp(), resolved_by = p_by
        WHERE payment_id = v_top.payment_id;
END
$$;

-- ---------------------------------------------------------------------------------------------------------------
-- What the API's models read (ADR 0003). CrateStack serves `Account` and `UsageOutcome` over their tables; the API
-- speaks ISO codes and label names as text, so these two views show each number as text, and the router turns the
-- text into the name with the configuration (a request's name into its number the same way). The views hold no rule.

CREATE VIEW ob_account_api AS
    SELECT a.account_id, a.owner, a.currency::text AS currency, a.label::text AS label, a.opened_at
    FROM ob_account a;

CREATE VIEW ob_usage_outcome_api AS
    SELECT o.event_id, o.owner, o.currency::text AS currency, o.member, o.amount, o.state, o.reason, o.occurred_at,
           o.decided_at, o.meter, o.quantity, o.dimensions, o.price_version
    FROM ob_event_outcome o;
