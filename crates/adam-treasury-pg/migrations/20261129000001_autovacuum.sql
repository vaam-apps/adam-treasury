-- Autovacuum for the two tables that are written once and then updated once (ANR-1663, ADR 0009).
--
-- An outcome moves once, from pending to final, and a usage event once, from received to final: each update leaves a
-- dead row version behind, and the index-only scans of `…005` need the visibility map that vacuum keeps. PostgreSQL's
-- default (vacuum at 20% of the table dead) lets a table of tens of millions of rows hold millions of dead versions
-- and go many hours with a stale visibility map. Here vacuum runs at 2% (and analyze at 1%), the same on every usage
-- partition, present and future.
--
-- `fillfactor` is left alone on purpose: the update changes `state`, which the partial indexes' predicates read, and
-- PostgreSQL does not make such an update heap-only (HOT), so free space in the page would buy nothing.
--
-- Storage parameters of a partitioned table cannot be set (the parent holds no rows), so the partitions carry them:
-- the ones that exist now are altered, and `ob_prepare_partitions` gives every new one the same.

ALTER TABLE ob_event_outcome SET (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.01);

DO $$
DECLARE
    v_partition regclass;
BEGIN
    FOR v_partition IN
        SELECT inhrelid::regclass FROM pg_inherits WHERE inhparent = 'ob_usage_event'::regclass
    LOOP
        EXECUTE format('ALTER TABLE %s SET (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.01)',
                       v_partition);
    END LOOP;
END
$$;

-- As in `…003`, with the storage parameters on the partition it makes. `plpgsql`: it loops and builds DDL.
CREATE OR REPLACE FUNCTION ob_prepare_partitions(p_window_days integer, p_ahead_days integer) RETURNS integer
    LANGUAGE plpgsql AS $$
DECLARE
    v_today date := ob_utc_day(now());
    v_day   date := ob_utc_day(now()) - (p_window_days - 1);
    v_made  integer := 0;
    v_name  text;
BEGIN
    IF p_window_days < 1 OR p_ahead_days < 0 THEN
        RAISE EXCEPTION 'the window needs a day and the days ahead cannot be negative' USING ERRCODE = '22023';
    END IF;
    WHILE v_day <= v_today + p_ahead_days LOOP
        v_name := 'ob_usage_event_' || to_char(v_day, 'YYYYMMDD');
        IF to_regclass(v_name) IS NULL THEN
            -- Dates as fixed text, never through DateStyle.
            EXECUTE format('CREATE TABLE IF NOT EXISTS %I PARTITION OF ob_usage_event FOR VALUES FROM (%L) TO (%L) '
                           'WITH (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.01)',
                           v_name, to_char(v_day, 'YYYY-MM-DD'), to_char(v_day + 1, 'YYYY-MM-DD'));
            v_made := v_made + 1;
        END IF;
        v_day := v_day + 1;
    END LOOP;
    RETURN v_made;
END
$$;
