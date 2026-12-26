-- Budgets (ADR 0020): an owner lets several members spend on one purse, such as a shared project, up to an amount a month.
--
-- A budget is named by a caller-given id. It holds the owner who pays, a currency, a cap a month for everybody together,
-- an optional cap a month for each member, a revision that only grows, and a reference: opaque text the caller proves the
-- owner's consent with, for example the digest of a statement the owner signed. The ledger compares the reference and
-- never reads it.
--
-- A usage event may name a budget. It is debited from its owner exactly as any other event; the budget only says which
-- cap it counts against. Usage is booked past a cap as it is past a debt limit ("Always book as debt", ADR 0001,
-- amended): a cap refuses new calls through `ob_budget_allowed`.
--
-- Months are UTC. What counts against a cap is what this budget's *current owner* was debited: when a budget moves to
-- another owner, the new owner starts at zero and what was spent stays with the old one.

-- The two `ALTER TABLE`s below stop reads too, so waiting for them behind a long transaction would stop everybody. Better to
-- give up and be run again.
SET LOCAL lock_timeout = '5s';

CREATE TABLE ob_budget (
    budget     text PRIMARY KEY,
    owner      text NOT NULL,
    currency   smallint NOT NULL,
    revision   bigint NOT NULL,
    cap        bigint NOT NULL,
    member_cap bigint,
    reference  text NOT NULL,
    set_at     timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT ob_budget_budget CHECK (ob_is_id(budget, 128)),
    CONSTRAINT ob_budget_owner CHECK (ob_is_id(owner, 255)),
    CONSTRAINT ob_budget_reference CHECK (ob_is_id(reference, 128)),
    CONSTRAINT ob_budget_revision CHECK (revision >= 1),
    CONSTRAINT ob_budget_caps CHECK (cap >= 0 AND (member_cap IS NULL OR member_cap >= 0))
);

-- Both nullable with no default, so the rows already there stay as they are. No foreign key to `ob_budget`: usage that
-- happened is booked whatever became of its budget.
-- The check is validated by the next migration, which does not stop reads while it looks at the rows.
ALTER TABLE ob_usage_event ADD COLUMN budget text;
ALTER TABLE ob_usage_event
    ADD CONSTRAINT ob_usage_event_budget CHECK (budget IS NULL OR ob_is_id(budget, 128)) NOT VALID;
ALTER TABLE ob_event_outcome ADD COLUMN budget text;

-- The guards, again, with the budget among the columns that never change. Trigger functions: `plpgsql`.
CREATE OR REPLACE FUNCTION ob_usage_event_guard() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP <> 'UPDATE'
       OR OLD.state <> 'received'
       OR NEW.state = 'received'
       OR (NEW.event_id, NEW.occurred_on, NEW.occurred_at, NEW.owner, NEW.currency, NEW.member, NEW.amount,
           NEW.payload_hash, NEW.received_at, NEW.meter, NEW.quantity, NEW.dimensions, NEW.price_version, NEW.budget)
          IS DISTINCT FROM
          (OLD.event_id, OLD.occurred_on, OLD.occurred_at, OLD.owner, OLD.currency, OLD.member, OLD.amount,
           OLD.payload_hash, OLD.received_at, OLD.meter, OLD.quantity, OLD.dimensions, OLD.price_version, OLD.budget) THEN
        RAISE EXCEPTION 'ob_usage_event: only a received event moves to its final state; % refused', TG_OP
            USING ERRCODE = 'OB901';
    END IF;
    RETURN NEW;
END
$$;

CREATE OR REPLACE FUNCTION ob_event_outcome_guard() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP <> 'UPDATE'
       OR OLD.state <> 'pending'
       OR NEW.state = 'pending'
       OR (NEW.event_id, NEW.occurred_on, NEW.occurred_at, NEW.owner, NEW.currency, NEW.member, NEW.amount,
           NEW.meter, NEW.quantity, NEW.dimensions, NEW.price_version, NEW.budget)
          IS DISTINCT FROM
          (OLD.event_id, OLD.occurred_on, OLD.occurred_at, OLD.owner, OLD.currency, OLD.member, OLD.amount,
           OLD.meter, OLD.quantity, OLD.dimensions, OLD.price_version, OLD.budget) THEN
        RAISE EXCEPTION 'ob_event_outcome: only a pending outcome is decided; % refused', TG_OP
            USING ERRCODE = 'OB901';
    END IF;
    RETURN NEW;
END
$$;

-- The payload hash of an event that names a budget: SHA-256 over the hash of the event without it and the budget's id.
-- An event with none keeps the hash it always had, so a replay across this migration is a replay. The same id and day
-- sent with another budget, or with none, is a conflict. Plain SQL.
CREATE FUNCTION ob_budget_hash(p_budget text, p_hash bytea) RETURNS bytea
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    RETURN CASE WHEN p_budget IS NULL THEN p_hash
                ELSE sha256(p_hash || convert_to(p_budget, 'UTF8')) END;

-- Intake, again: the batch carries a budget per event, NULL for none. The rules are those of `…20261130000001`. The
-- argument is last and may be left out, so the release before this one keeps taking usage in while it is replaced.
DROP FUNCTION ob_intake(text[], text[], smallint[], text[], bigint[], bigint[], text[], bigint[], integer[], text[],
                        text[], integer, bigint, jsonb);
DROP FUNCTION ob_intake_rows(text[], text[], text[], text[], bigint[], bigint[], text[], bigint[], jsonb[], uuid[]);

CREATE FUNCTION ob_intake_rows(p_event_ids text[], p_owners text[], p_currencies text[], p_members text[],
                               p_amounts bigint[], p_occurred_micros bigint[], p_meters text[],
                               p_quantities bigint[], p_dimensions jsonb[], p_versions uuid[],
                               p_budgets text[])
    RETURNS TABLE (i_position bigint, i_event_id text, i_owner text, i_currency text, i_member text,
                   i_amount bigint, i_occurred_at timestamptz, i_meter text, i_quantity bigint,
                   i_dimensions jsonb, i_version uuid, i_payload_hash bytea,
                   i_budget text)
    LANGUAGE sql STABLE
BEGIN ATOMIC
    SELECT t.pos, t.event_id, t.owner, t.currency, t.member, t.amount, ob_ts(t.occurred_micros), t.meter,
           t.quantity, t.dimensions, t.version,
           ob_budget_hash(t.budget, CASE WHEN t.meter IS NULL
                THEN ob_payload_hash(t.owner, t.currency, t.member, t.amount, ob_ts(t.occurred_micros))
                ELSE ob_raw_payload_hash(t.owner, t.currency, t.member, t.meter, t.quantity, t.dimensions,
                                         ob_ts(t.occurred_micros))
           END),
           t.budget
    FROM unnest(p_event_ids, p_owners, p_currencies, p_members, p_amounts, p_occurred_micros, p_meters,
                p_quantities, p_dimensions, p_versions, p_budgets)
         WITH ORDINALITY AS t(event_id, owner, currency, member, amount, occurred_micros, meter, quantity,
                              dimensions, version, budget, pos);
END;

CREATE FUNCTION ob_intake(p_event_ids text[], p_owners text[], p_currencies smallint[], p_members text[], p_amounts bigint[], p_occurred_micros bigint[], p_meters text[], p_quantities bigint[], p_dimension_of integer[], p_dimension_keys text[], p_dimension_values text[], p_window_days integer, p_skew_micros bigint, p_config jsonb, p_budgets text[] DEFAULT NULL)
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
       OR cardinality(p_budgets) <> cardinality(p_event_ids)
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
                              p_meters, p_quantities, v_dimensions, v_versions, p_budgets) r
          WHERE r.i_amount < 0 GROUP BY r.i_event_id) n;
    IF v_named IS NOT NULL THEN
        RAISE EXCEPTION 'the batch is refused: a negative amount' USING ERRCODE = 'OB102', DETAIL = v_named;
    END IF;

    SELECT string_agg(n.i_event_id, ' ' ORDER BY n.first_position) INTO v_named
    FROM (SELECT r.i_event_id, min(r.i_position) AS first_position
          FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                              p_meters, p_quantities, v_dimensions, v_versions, p_budgets) r
          WHERE r.i_quantity < 0 GROUP BY r.i_event_id) n;
    IF v_named IS NOT NULL THEN
        RAISE EXCEPTION 'the batch is refused: a negative quantity' USING ERRCODE = 'OB109', DETAIL = v_named;
    END IF;

    SELECT string_agg(n.i_event_id, ' ' ORDER BY n.first_position) INTO v_named
    FROM (SELECT r.i_event_id, min(r.i_position) AS first_position
          FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                              p_meters, p_quantities, v_dimensions, v_versions, p_budgets) r
          GROUP BY r.i_event_id HAVING count(DISTINCT r.i_payload_hash) > 1) n;
    IF v_named IS NOT NULL THEN
        RAISE EXCEPTION 'the batch is refused: a repeat that differs from its first copy'
            USING ERRCODE = 'OB103', DETAIL = v_named;
    END IF;

    SELECT string_agg(n.i_event_id, ' ' ORDER BY n.first_position) INTO v_named
    FROM (SELECT r.i_event_id, min(r.i_position) AS first_position
          FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                              p_meters, p_quantities, v_dimensions, v_versions, p_budgets) r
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
                              p_meters, p_quantities, v_dimensions, v_versions, p_budgets) r
          WHERE ob_utc_day(r.i_occurred_at) < ob_utc_day(now()) - (p_window_days - 1)
          GROUP BY r.i_event_id) n;
    IF v_named IS NOT NULL THEN
        RAISE EXCEPTION 'the batch is refused: an event before the window' USING ERRCODE = 'OB105', DETAIL = v_named;
    END IF;

    -- ...and no later than now plus the skew allowance.
    SELECT string_agg(n.i_event_id, ' ' ORDER BY n.first_position) INTO v_named
    FROM (SELECT r.i_event_id, min(r.i_position) AS first_position
          FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                              p_meters, p_quantities, v_dimensions, v_versions, p_budgets) r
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
                                  p_meters, p_quantities, v_dimensions, v_versions, p_budgets) r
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
                              p_meters, p_quantities, v_dimensions, v_versions, p_budgets) r
          WHERE (r.i_owner, r.i_currency) IN (
              SELECT d.i_owner, d.i_currency
              FROM (SELECT DISTINCT u.i_event_id, u.i_owner, u.i_currency, u.i_amount
                    FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts,
                                        p_occurred_micros, p_meters, p_quantities, v_dimensions, v_versions, p_budgets) u) d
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
                            p_meters, p_quantities, v_dimensions, v_versions, p_budgets) r
        ORDER BY r.i_event_id, r.i_position
    ), written AS (
        INSERT INTO ob_usage_event AS e
            (event_id, occurred_on, occurred_at, owner, currency, member, amount, payload_hash, meter, quantity,
             dimensions, price_version, budget)
        SELECT b.i_event_id, ob_utc_day(b.i_occurred_at), b.i_occurred_at, b.i_owner, p_currencies[b.i_position], b.i_member,
               b.i_amount, b.i_payload_hash, b.i_meter, b.i_quantity, b.i_dimensions, b.i_version, b.i_budget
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
                            p_meters, p_quantities, v_dimensions, v_versions, p_budgets) r
        JOIN unnest(v_ids, v_inserted) AS w(event_id, inserted) ON w.event_id = r.i_event_id
        JOIN (SELECT u.i_event_id, min(u.i_position) AS first_position
              FROM ob_intake_rows(p_event_ids, p_owners, v_codes, p_members, v_amounts, p_occurred_micros,
                                  p_meters, p_quantities, v_dimensions, v_versions, p_budgets) u
              GROUP BY u.i_event_id) f ON f.i_event_id = r.i_event_id
        ORDER BY r.i_position;
END
$$;

-- The drain, again: the outcome keeps the budget. Nothing else changes.
CREATE OR REPLACE FUNCTION ob_drain(p_limit integer, p_config jsonb)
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
                                      meter, quantity, dimensions, price_version, budget)
        SELECT e.event_id, e.occurred_on, e.occurred_at, e.owner, e.currency, e.member, e.amount, 'pending',
               e.meter, e.quantity, e.dimensions, e.price_version, e.budget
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
-- Sets a budget, once per revision. A higher revision replaces every term, the owner included. The same revision with
-- the same terms is a replay (true) and changes nothing. A lower revision, or the same one with other terms, is refused:
-- a former cap or a former owner cannot come back. `plpgsql`: it raises OB003, OB009 and OB015.
CREATE FUNCTION ob_set_budget(p_budget text, p_owner text, p_currency smallint, p_revision bigint, p_cap bigint,
                              p_member_cap bigint, p_reference text, p_config jsonb) RETURNS boolean
    LANGUAGE plpgsql AS $$
BEGIN
    IF ob_currency_code(p_config, p_currency) IS NULL THEN
        RAISE EXCEPTION 'a currency the operator has not named' USING ERRCODE = 'OB003';
    END IF;
    IF p_cap < 0 OR p_member_cap < 0 THEN
        RAISE EXCEPTION 'a cap cannot be negative' USING ERRCODE = 'OB009';
    END IF;
    INSERT INTO ob_budget AS b (budget, owner, currency, revision, cap, member_cap, reference)
        VALUES (p_budget, p_owner, p_currency, p_revision, p_cap, p_member_cap, p_reference)
        ON CONFLICT (budget) DO UPDATE
            SET owner = excluded.owner, currency = excluded.currency, revision = excluded.revision,
                cap = excluded.cap, member_cap = excluded.member_cap, reference = excluded.reference, set_at = now()
            WHERE b.revision < excluded.revision;
    IF FOUND THEN
        RETURN false;
    END IF;
    -- The conflicting row is locked by the statement above, so what is read here is what refused it.
    IF EXISTS (SELECT 1 FROM ob_budget b
               WHERE b.budget = p_budget AND b.revision = p_revision AND b.owner = p_owner
                 AND b.currency = p_currency AND b.cap = p_cap AND b.member_cap IS NOT DISTINCT FROM p_member_cap
                 AND b.reference = p_reference) THEN
        RETURN true;
    END IF;
    RAISE EXCEPTION 'the budget is already at this revision with other terms, or at a higher one'
        USING ERRCODE = 'OB015';
END
$$;

-- May `p_member` spend on the budget at `p_at_micros`? The caller names the owner, currency, revision and reference it
-- believes the budget has. In this order:
--
-- - `budget_unset`: the ledger has no such budget, or an older revision of it. The caller sets it and asks again;
-- - `budget_superseded`: the ledger holds a higher revision, or this one with another owner, currency or reference;
-- - `unknown_account`: the owner has no account in the currency, so nothing could be debited;
-- - `budget_cap`: the budget's applied usage this month against its cap, as `p_budget_cap` compares them. A cap of zero
--   ends a budget: it refuses whatever the mode;
-- - `budget_member_cap`: the member's part of it against the budget's cap for each member, compared the same way;
-- - then the owner's own checks, those of `ob_allowed`: `debt_limit`, `balance`, `member_cap`.
--
-- The numbers are the budget's; both caps are NULL when the budget is unset or superseded, so no caller reads the terms
-- of a budget it does not know. Plain SQL.
CREATE FUNCTION ob_budget_allowed(p_budget text, p_owner text, p_currency smallint, p_revision bigint, p_reference text,
                                  p_member text, p_at_micros bigint, p_debt_limit ob_comparison,
                                  p_balance ob_comparison, p_member_cap ob_comparison, p_budget_cap ob_comparison)
    RETURNS TABLE (o_refused text, o_spent bigint, o_cap bigint, o_member_spent bigint, o_member_cap bigint)
    LANGUAGE sql STABLE
BEGIN ATOMIC
    WITH named AS MATERIALIZED (
        SELECT p_budget_cap AS mode,
               CASE WHEN b.revision IS NULL OR b.revision < p_revision THEN 'budget_unset'
                    WHEN b.revision > p_revision OR b.owner <> p_owner OR b.currency <> p_currency
                         OR b.reference <> p_reference THEN 'budget_superseded'
               END AS problem,
               b.cap, b.member_cap
        FROM (SELECT 1) one LEFT JOIN ob_budget b ON b.budget = p_budget
    ), spent AS MATERIALIZED (
        SELECT coalesce(sum(o.amount), 0) AS everybody,
               coalesce(sum(o.amount) FILTER (WHERE o.member = p_member), 0) AS member
        FROM ob_event_outcome o
        WHERE o.state = 'applied' AND o.budget IS NOT NULL AND o.budget = p_budget AND o.owner = p_owner
          AND o.currency = p_currency
          AND o.occurred_at >= date_trunc('month', ob_ts(p_at_micros), 'UTC')
          AND o.occurred_at < date_trunc('month', ob_ts(p_at_micros), 'UTC') + interval '1 month'
    )
    SELECT CASE WHEN n.problem IS NOT NULL THEN n.problem
                WHEN NOT EXISTS (SELECT 1 FROM ob_account a WHERE a.owner = p_owner AND a.currency = p_currency)
                    THEN 'unknown_account'
                WHEN n.cap = 0 OR ob_reached(n.mode, s.everybody, n.cap) THEN 'budget_cap'
                WHEN ob_reached(n.mode, s.member, n.member_cap) THEN 'budget_member_cap'
                ELSE a.o_refused
           END,
           ob_clamp(s.everybody),
           CASE WHEN n.problem IS NULL THEN n.cap END,
           ob_clamp(s.member),
           CASE WHEN n.problem IS NULL THEN n.member_cap END
    FROM named n CROSS JOIN spent s
    CROSS JOIN LATERAL ob_allowed(p_owner, p_currency, p_member, p_at_micros, p_debt_limit, p_balance, p_member_cap) a;
END;

-- What each member spent on a budget in a UTC month, debited from `p_owner`, most first. Plain SQL.
CREATE FUNCTION ob_budget_usage(p_budget text, p_owner text, p_currency smallint, p_year integer, p_month integer)
    RETURNS TABLE (o_member text, o_amount bigint)
    LANGUAGE sql STABLE
BEGIN ATOMIC
    SELECT o.member, ob_clamp(sum(o.amount))
    FROM ob_event_outcome o
    WHERE o.state = 'applied' AND o.budget IS NOT NULL AND o.budget = p_budget AND o.owner = p_owner
      AND o.currency = p_currency
      AND o.occurred_at >= make_date(p_year, p_month, 1)::timestamp AT TIME ZONE 'UTC'
      AND o.occurred_at < (make_date(p_year, p_month, 1) + interval '1 month') AT TIME ZONE 'UTC'
    GROUP BY o.member
    ORDER BY sum(o.amount) DESC, o.member;
END;
