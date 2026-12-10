-- `ob_allowed` (migration `…20261203000001`), again: every comparison argument is checked on every call.
--
-- PostgreSQL inlines the function into the caller's query, and the cast of each argument to `ob_comparison` runs
-- only where the body reads it. `ob_reached` reads its mode only when a bound exists, and the `CASE` stops at the
-- first check that refuses. So in `…20261203000001` an unknown mode, or none, for a check that was never reached
-- came back as an answer instead of failing (SQLSTATE 23514 or 23502). The materialized `x` now reads all three
-- modes, so each cast runs once per call, as before `…20261203000001`. The month's sum still runs once.
--
-- `…20261203000001` was never in `MIGRATIONS`, so no database ran it before this release; it stays as it was.

CREATE OR REPLACE FUNCTION ob_allowed(p_owner text, p_currency smallint, p_member text, p_at_micros bigint, p_debt_limit ob_comparison, p_balance ob_comparison, p_member_cap ob_comparison)
 RETURNS TABLE(o_refused text, o_balance bigint, o_available bigint, o_debt bigint, o_debt_limit bigint, o_past_limit boolean, o_member_spent bigint, o_member_cap bigint, o_member_remaining bigint)
 LANGUAGE sql STABLE
BEGIN ATOMIC
 WITH x AS MATERIALIZED (
    SELECT ob_allowed.p_debt_limit AS debt_mode, ob_allowed.p_balance AS balance_mode, ob_allowed.p_member_cap AS cap_mode,
             COALESCE(( SELECT sum(l.remaining) AS sum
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
                   WHERE ((o.state = 'applied'::text) AND (o.owner = ob_allowed.p_owner) AND (o.currency = ob_allowed.p_currency) AND (o.member = ob_allowed.p_member) AND (o.occurred_at >= date_trunc('month'::text, ob_ts(ob_allowed.p_at_micros), 'UTC'::text)) AND (o.occurred_at < (date_trunc('month'::text, ob_ts(ob_allowed.p_at_micros), 'UTC'::text) + '1 mon'::interval)))), (0)::numeric) AS spent
 )
 SELECT
         CASE
             WHEN ob_reached(x.debt_mode, (x.debt)::numeric, (x.debt_limit)::numeric) THEN 'debt_limit'::text
             WHEN ob_reached(x.balance_mode, (x.debt)::numeric, x.available) THEN 'balance'::text
             WHEN ob_reached(x.cap_mode, x.spent, (x.cap)::numeric) THEN 'member_cap'::text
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
    FROM x;
END;

