#!/usr/bin/env python3
"""Generates deploy/dashboards/adam-treasury-queue.json (and the chart's copy). Standard library only.

Run `python3 tools/dashboards/queue_dashboard.py`; CI runs `tools/dashboards/generate.sh` and fails on any difference.
Every metric is the Prometheus name of an instrument of the service (crates/adam-treasury-metrics); a test
(crates/adam-treasury-telemetry/tests/dashboards.rs) holds each query to that list.
"""

import thresholds
from lib import dashboard, row, stat, timeseries, write

PANELS = [
    row('The queue', y=0),
    stat(
        'Backlog',
        'Usage events received and not yet decided. Climbs when the drain is behind or stopped.',
        (0, 1, 6, 5),
        ['max(treasury_queue_backlog{job=~"$job"})'],
        unit='short',
        steps=thresholds.steps('queue_backlog'),
    ),
    stat(
        'Oldest event age',
        'How long the oldest undecided event has waited: what a producer would feel as lag.',
        (6, 1, 6, 5),
        ['max(treasury_queue_oldest_age_seconds{job=~"$job"})'],
        unit='s',
        steps=thresholds.steps('queue_oldest_age_seconds'),
    ),
    stat(
        'Drain lag',
        'Seconds since a drain pass last succeeded. It grows when the drain fails or does not run, even with an empty queue.',
        (12, 1, 6, 5),
        ['max(treasury_drain_lag_seconds{job=~"$job"})'],
        unit='s',
        steps=thresholds.steps('drain_lag_seconds'),
    ),
    stat(
        'Drain error ratio',
        'The share of drain passes that failed, over the range.',
        (18, 1, 6, 5),
        ['sum(rate(treasury_drain_runs_total{job=~"$job",result="error"}[$__rate_interval])) / sum(rate(treasury_drain_runs_total{job=~"$job"}[$__rate_interval]))'],
        unit='percentunit',
        steps=thresholds.steps('drain_error_ratio'),
    ),
    timeseries(
        'Backlog and oldest age',
        "The queue's size and the age of its oldest event, over time.",
        (0, 6, 12, 8),
        [('max(treasury_queue_backlog{job=~"$job"})', 'backlog'), ('max(treasury_queue_oldest_age_seconds{job=~"$job"})', 'oldest age (s)')],
        unit='short', fill=10, stacking='none',
    ),
    timeseries(
        'Drain lag over time',
        'Seconds since the last successful drain pass.',
        (12, 6, 12, 8),
        [('max(treasury_drain_lag_seconds{job=~"$job"})', 'lag')],
        unit='s', fill=10, stacking='none',
    ),
    row('Events', y=14),
    timeseries(
        'Events at intake by result and reason',
        'Events per second at intake: accepted, replayed, or refused by the rule (too_old, too_far_ahead, unpriced_meter, ...).',
        (0, 15, 12, 8),
        ['sum by (result, reason) (rate(treasury_intake_events_total{job=~"$job"}[$__rate_interval]))'],
        unit='ops', fill=40, stacking='normal',
    ),
    timeseries(
        'Events decided by the drain',
        'Events per second the drain applied or refused (limit, unknown_account, id_reused, no_price).',
        (12, 15, 12, 8),
        ['sum by (outcome, reason) (rate(treasury_drain_events_total{job=~"$job"}[$__rate_interval]))'],
        unit='ops', fill=40, stacking='normal',
    ),
    timeseries(
        'Drain duration (p50, p95)',
        'How long one drain pass takes.',
        (0, 23, 12, 8),
        [('histogram_quantile(0.50, sum by (le) (rate(treasury_drain_duration_seconds_bucket{job=~"$job"}[$__rate_interval])))', 'p50'), ('histogram_quantile(0.95, sum by (le) (rate(treasury_drain_duration_seconds_bucket{job=~"$job"}[$__rate_interval])))', 'p95')],
        unit='s', fill=10, stacking='none',
    ),
    timeseries(
        'Drain passes by result',
        'Drain passes per second, ok and error.',
        (12, 23, 12, 8),
        ['sum by (result) (rate(treasury_drain_runs_total{job=~"$job"}[$__rate_interval]))'],
        unit='ops', fill=10, stacking='none',
    ),
    row('PostgreSQL', y=31),
    timeseries(
        'Connection pool',
        "Connections idle and in use, against the pool's maximum: a pool at its maximum makes requests wait.",
        (0, 32, 12, 8),
        ['sum by (state) (db_client_connection_count{job=~"$job"})', ('sum(db_client_connection_max{job=~"$job"})', 'max')],
        unit='short', fill=10, stacking='none',
    ),
    stat(
        'Pool in use',
        "The share of the pool's connections in use now.",
        (12, 32, 6, 8),
        ['sum(db_client_connection_count{job=~"$job",state="used"}) / sum(db_client_connection_max{job=~"$job"})'],
        unit='percentunit',
        steps=thresholds.steps('pool_used_ratio'), minimum=0,
    ),
    timeseries(
        'Database operations per second',
        "Calls per second to the ledger's database operations.",
        (18, 32, 6, 8),
        ['sum by (operation) (rate(db_client_operation_duration_seconds_count{job=~"$job"}[$__rate_interval]))'],
        unit='ops', fill=10, stacking='none',
    ),
    timeseries(
        'Database p95 latency by operation',
        'The 95th percentile of each database operation: a slow PostgreSQL shows here first.',
        (0, 40, 12, 8),
        ['histogram_quantile(0.95, sum by (le, operation) (rate(db_client_operation_duration_seconds_bucket{job=~"$job"}[$__rate_interval])))'],
        unit='s', fill=10, stacking='none',
    ),
    row('Payments', y=48),
    stat(
        'Payment mismatches (1 h)',
        'Payments read back that differ from the top-up recorded for them, over the last hour. Colours are the alert thresholds.',
        (0, 49, 6, 8),
        ['sum((treasury_payments_mismatches_total{job=~"$job"} unless treasury_payments_mismatches_total{job=~"$job"} offset 1h) or increase(treasury_payments_mismatches_total{job=~"$job"}[1h]))'],
        unit='short', decimals=0,
        steps=thresholds.steps('payment_mismatches'), minimum=0,
    ),
    timeseries(
        'Payment mismatches by field',
        'Increase of mismatching payments by the field that differed: owner, label, currency, amount or unrecorded.',
        (6, 49, 18, 8),
        ['sum by (field) (increase(treasury_payments_mismatches_total{job=~"$job"}[$__interval]))'],
        unit='short', fill=40, stacking='normal',
    ),
    timeseries(
        'Top-ups reconciled by outcome',
        'Pending top-ups the reconciler read back per second: credited, replayed, pending, not_ours, canceled, mismatch or error.',
        (0, 57, 12, 8),
        ['sum by (outcome) (rate(treasury_topups_reconciled_total{job=~"$job"}[$__rate_interval]))'],
        unit='ops', fill=40, stacking='normal',
    ),
    stat(
        'Expired top-ups (1 h)',
        'Pending top-ups moved to expired in the last hour. Colours are the alert thresholds.',
        (12, 57, 6, 8),
        ['sum((treasury_topups_expired_total{job=~"$job"} unless treasury_topups_expired_total{job=~"$job"} offset 1h) or increase(treasury_topups_expired_total{job=~"$job"}[1h]))'],
        unit='short', decimals=0,
        steps=thresholds.steps('topups_expired'), minimum=0,
    ),
    timeseries(
        'Expired top-ups over time',
        'Increase of top-ups the reconciler stopped reading because they were older than its stop_after.',
        (18, 57, 6, 8),
        ['sum(increase(treasury_topups_expired_total{job=~"$job"}[$__interval]))'],
        unit='short', fill=10, stacking='none',
    ),
    timeseries(
        'Resolved top-ups by outcome',
        'Increase of mismatched top-ups an operator resolved, by outcome (credit_recorded or dismiss) and result '
        '(resolved: this call took the decision; replayed: it was already taken).',
        (0, 65, 12, 8),
        ['sum by (outcome, result) (increase(treasury_topups_resolved_total{job=~"$job"}[$__interval]))'],
        unit='short', fill=40, stacking='normal',
    ),
    row('The price book file', y=73),
    stat(
        'Price book file not loaded (1 h)',
        'Tries to load the price book from its file that a rule refused or that could not read the file, over the last hour. Colours are the alert thresholds.',
        (0, 74, 6, 8),
        ['sum((treasury_price_book_loads_total{job=~"$job",outcome=~"refused|unreadable"} unless treasury_price_book_loads_total{job=~"$job",outcome=~"refused|unreadable"} offset 1h) or increase(treasury_price_book_loads_total{job=~"$job",outcome=~"refused|unreadable"}[1h]))'],
        unit='short', decimals=0,
        steps=thresholds.steps('price_book_not_loaded'), minimum=0,
    ),
    timeseries(
        'Price book loads by outcome',
        'Tries to load the price book from its file over each rate window, by outcome: loaded, replayed, refused, '
        'unreadable or failed.',
        (6, 74, 18, 8),
        ['sum by (outcome) (increase(treasury_price_book_loads_total{job=~"$job"}[$__rate_interval]))'],
        unit='short', fill=40, stacking='normal',
    ),
]

if __name__ == "__main__":
    write(
        "adam-treasury-queue",
        dashboard(
            uid="adam-treasury-queue",
            title="adam-treasury: queue, drain and database",
            description="The usage queue, the drain that decides it, the ledger postings and PostgreSQL. Panels are described in deploy/dashboards/README.md.",
            panels=PANELS,
        ),
    )
