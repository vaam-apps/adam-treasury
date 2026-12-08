#!/usr/bin/env python3
"""Generates the alert rules (deploy/alerts/treasury.rules.yaml, and the chart's copy) and their promtool unit tests
(tools/dashboards/tests/alerts.test.yaml). Standard library only.

  python3 tools/dashboards/alerts.py                          the defaults of thresholds.toml
  python3 tools/dashboards/alerts.py --thresholds mine.toml   a deployer's partial file over the defaults
  python3 tools/dashboards/alerts.py --out DIR                write the rules (and the tests) to DIR alone

Every signal has a warning and a critical alert over the same query as the stat panel beside it. The warning alert
fires in the band from `warning` up to `critical`; the critical one from `critical`. Every metric is the Prometheus
name of an instrument of the service; crates/adam-treasury-telemetry/tests/alerts.rs holds each expression to that list.
"""

import argparse
import json
import sys
from pathlib import Path

import thresholds

ROOT = Path(__file__).resolve().parents[2]
RULES_NAME = "treasury.rules.yaml"
HTTP = "http_server_request_duration_seconds_count"
JOB = "adam-treasury"
INCREASE_WINDOW = "1h"  # the range of the `increase` signals; their summaries say "the last hour"
INCREASE_TEST_MINUTES = 20  # a test evaluates an `increase` signal this long after its counter starts

# name -> what the signal is. `ratio` signals are `part / total`, `gauge` signals are one metric's max.
# `numerator` and `rest` are the series a unit test feeds: the part, and the remainder of the total.
SIGNALS = {
    "http_5xx_ratio": {
        "alert": "TreasuryHttp5xx",
        "kind": "ratio",
        "numerator": (HTTP, 'status="5xx"'),
        "rest": (HTTP, 'status="2xx"'),
        "total": HTTP,
        "summary": "{} of requests answer 5xx",
        "meaning": "The service answers 5xx to more than {pct} of its requests over the window: a bug, PostgreSQL unavailable, or a deploy gone wrong.",
        "unit": "percent",
    },
    "http_4xx_ratio": {
        "alert": "TreasuryHttp4xx",
        "kind": "ratio",
        "numerator": (HTTP, 'status="4xx"'),
        "rest": (HTTP, 'status="2xx"'),
        "total": HTTP,
        "summary": "{} of requests are refused with 4xx",
        "meaning": "More than {pct} of requests are refused with 4xx over the window: a producer sending bad requests, or a credential or issuer problem.",
        "unit": "percent",
    },
    "allowed_refused_ratio": {
        "alert": "TreasuryAllowedRefused",
        "kind": "ratio",
        "numerator": ("treasury_allowed_checks_total", 'verdict="refused"'),
        "rest": ("treasury_allowed_checks_total", 'verdict="allowed"'),
        "total": "treasury_allowed_checks_total",
        "summary": "{} of getAllowed answers refuse",
        "meaning": "More than {pct} of getAllowed answers refuse over the window: usage is being stopped (debt limit, balance or member cap).",
        "unit": "percent",
    },
    "http_p99_seconds": {
        "alert": "TreasuryHttpP99",
        "kind": "latency",
        "metric": "http_server_request_duration_seconds_bucket",
        "summary": "p99 of {} is {} s or more",
        "meaning": "The 99th percentile of the request duration of {route} is {value} s or more over the window. The requirement (the owner's, 2026-11-28; ADR 0009) is that every route answers in under a second, p99, measured on the server. One alert per route and procedure; a route with a handful of requests in the window has a noisy p99, which is why `for` is long.",
        "unit": "seconds",
    },
    "queue_backlog": {
        "alert": "TreasuryQueueBacklog",
        "kind": "gauge",
        "metric": "treasury_queue_backlog",
        "summary": "the usage queue holds {} undecided events",
        "meaning": "More than {value} usage events are received and not decided: the drain is behind or stopped.",
        "unit": "events",
    },
    "queue_oldest_age_seconds": {
        "alert": "TreasuryQueueOldestAge",
        "kind": "gauge",
        "metric": "treasury_queue_oldest_age_seconds",
        "summary": "the oldest undecided event has waited {}",
        "meaning": "The oldest undecided usage event has waited more than {value} seconds: what a producer feels as lag.",
        "unit": "seconds",
    },
    "drain_lag_seconds": {
        "alert": "TreasuryDrainLag",
        "kind": "gauge",
        "metric": "treasury_drain_lag_seconds",
        "summary": "no drain pass has succeeded for {}",
        "meaning": "No drain pass has succeeded for more than {value} seconds, even with an empty queue: the drain fails or has stopped while the service still reports. A service that reports nothing is TreasuryNotReportingCritical.",
        "unit": "seconds",
    },
    "drain_error_ratio": {
        "alert": "TreasuryDrainErrors",
        "kind": "ratio",
        "numerator": ("treasury_drain_runs_total", 'result="error"'),
        "rest": ("treasury_drain_runs_total", 'result="ok"'),
        "total": "treasury_drain_runs_total",
        "summary": "{} of drain passes fail",
        "meaning": "More than {pct} of drain passes fail over the window.",
        "unit": "percent",
    },
    "payment_mismatches": {
        "alert": "TreasuryPaymentMismatches",
        "kind": "increase",
        "metric": "treasury_payments_mismatches_total",
        "summary": "{} or more payments read back differ from their top-up in the last hour",
        "meaning": "At least {value} payments read back from the payment provider differ from the top-up recorded for them over the last hour (owner, label, currency or amount): read the `field` label on the payments panel, then resolve each with `resolveTopUp`. Runbook: docs/resolve-a-payment-mismatch.md.",
        "unit": "payments",
    },
    "topups_expired": {
        "alert": "TreasuryTopUpsExpired",
        "kind": "increase",
        "metric": "treasury_topups_expired_total",
        "summary": "{} or more pending top-ups expired in the last hour",
        "meaning": "At least {value} pending top-ups were older than the reconciler's stop_after over the last hour and are no longer read back: webhooks may be lost. A late webhook or reconcilePayment still settles them.",
        "unit": "top-ups",
    },
    "price_book_not_loaded": {
        "alert": "TreasuryPriceBookNotLoaded",
        "kind": "increase",
        "metric": "treasury_price_book_loads_total",
        # Only these outcomes; a unit test feeds the first one.
        "matcher": 'outcome=~"refused|unreadable"',
        "test_labels": 'outcome="refused"',
        "summary": "the price book file was refused or unreadable {} or more times in the last hour",
        "meaning": "Over the last hour, loading the price book from its file (price_book.file) failed at least {value} times: a rule refused the list, or the file was missing, too large or not text. The version in force stays and the service keeps serving. Read the service's log for the rule, then fix the file.",
        "unit": "loads",
    },
    "pool_used_ratio": {
        "alert": "TreasuryPoolSaturated",
        "kind": "pool",
        "summary": "{} of the connection pool is in use",
        "meaning": "More than {pct} of the connection pool is in use: requests wait for a connection.",
        "unit": "percent",
    },
}


# The probes are not the API: a route's p99 is the API's, and `procedure` tells the procedures of `/v1/$procs/{name}`
# apart (a closed set of names, "unknown" for any other, and empty for the other routes), so a slow one is not hidden
# by the fast ones sharing its route.
LATENCY_GROUP = "le, job, route, procedure"
LATENCY_ROUTES = 'route!~"/healthz|/readyz"'
LATENCY_ROUTE = "{{ $labels.route }}{{ if $labels.procedure }} ({{ $labels.procedure }}){{ end }}"


def expression(signal, window):
    """The PromQL value of a signal, per `job`."""
    spec = SIGNALS[signal]
    if spec["kind"] == "latency":
        return (
            f"histogram_quantile(0.99, sum by ({LATENCY_GROUP}) "
            f"(rate({spec['metric']}{{{LATENCY_ROUTES}}}[{window}])))"
        )
    if spec["kind"] == "ratio":
        name, matcher = spec["numerator"]
        return (
            f"sum by (job) (rate({name}{{{matcher}}}[{window}])) / sum by (job) (rate({spec['total']}[{window}]))"
        )
    if spec["kind"] == "gauge":
        return f"max by (job) ({spec['metric']})"
    if spec["kind"] == "increase":
        # A counter has no series until its first add, so `increase` alone reads a series that starts at N as 0. The
        # left branch is the series with no sample an hour ago (a new one): its value is what it has counted so far.
        m = spec["metric"] + (f"{{{spec['matcher']}}}" if "matcher" in spec else "")
        return f"sum by (job) (({m} unless {m} offset {INCREASE_WINDOW}) or increase({m}[{INCREASE_WINDOW}]))"
    return 'sum by (job) (db_client_connection_count{state="used"}) / sum by (job) (db_client_connection_max)'


def number(value):
    return format(value, "g") if isinstance(value, float) else str(value)


def percent(value):
    return f"{number(round(value * 100, 6))}%"


def texts(signal, level, value, labels=None):
    """The summary and the description of an alert. A latency alert names its route through a template of the rule;
    `labels` (a unit test's) is the route and procedure the template is expanded with."""
    spec = SIGNALS[signal]
    if spec["kind"] == "latency":
        route = LATENCY_ROUTE
        if labels is not None:
            route = labels["route"] + (f" ({labels['procedure']})" if labels.get("procedure") else "")
        summary = f"{level}: " + spec["summary"].format(route, number(value))
        description = spec["meaning"].format(route=route, value=number(value)) + " See deploy/alerts/README.md."
        return summary, description
    shown = number(value) if spec["kind"] in ("gauge", "increase") else percent(value)
    summary = f"{level}: " + spec["summary"].format(shown)
    description = spec["meaning"].format(pct=shown, value=number(value)) + " See deploy/alerts/README.md."
    return summary, description


def rules(config):
    window = config["window"]
    out = []
    for signal, spec in SIGNALS.items():
        keys = config["signals"][signal]
        value = expression(signal, window)
        for level in ("warning", "critical"):
            if level == "warning":
                expr = f"({value}) >= {number(keys['warning'])} and ({value}) < {number(keys['critical'])}"
            else:
                expr = f"({value}) >= {number(keys['critical'])}"
            summary, description = texts(signal, level, keys[level])
            out.append(
                {
                    "alert": spec["alert"] + level.capitalize(),
                    "expr": expr,
                    "for": keys["for"],
                    "labels": {"severity": level},
                    "annotations": {"summary": summary, "description": description},
                }
            )
    return out


# The route and procedure of the series a latency unit test feeds, and so of the alerts it expects.
LATENCY_TEST_LABELS = {"route": "/v1/$procs/{name}", "procedure": "getStatement"}

ABSENT_METRIC = "treasury_drain_lag_seconds"
ABSENT_ALERT = "TreasuryNotReportingCritical"


def absent_rule(config):
    """The alert no signal can be: the service reports nothing, so no expression above has a series to compare."""
    window, hold = config["absence"]["window"], config["absence"]["for"]
    return {
        "alert": ABSENT_ALERT,
        "expr": f"absent_over_time({ABSENT_METRIC}[{window}])",
        "for": hold,
        "labels": {"severity": "critical"},
        "annotations": {
            "summary": f"critical: the service has reported no metrics for {window}",
            "description": f"{ABSENT_METRIC}, which a running service always reports, has had no sample for {window}: the service is down, its export or the Collector is broken, or the scrape is. Assumes one job per Prometheus. See deploy/alerts/README.md.",
        },
    }


def all_rules(config):
    return rules(config) + [absent_rule(config)]


def render_rules(config):
    lines = [
        "# Generated by tools/dashboards/alerts.py from tools/dashboards/thresholds.toml: edit those, never this file.",
        "# Each signal has a warning alert (from `warning` up to `critical`) and a critical alert. deploy/alerts/README.md",
        "# says what each means.",
        "groups:",
        "  - name: adam-treasury",
        "    rules:",
    ]
    for rule in all_rules(config):
        lines.append(f"      - alert: {rule['alert']}")
        lines.append(f"        expr: {json.dumps(rule['expr'])}")
        lines.append(f"        for: {rule['for']}")
        lines.append("        labels:")
        lines.append(f"          severity: {rule['labels']['severity']}")
        lines.append("        annotations:")
        for key, text in rule["annotations"].items():
            lines.append(f"          {key}: {json.dumps(text)}")
    return "\n".join(lines) + "\n"


def series(spec, ratio):
    """Input series (promtool syntax) for one job whose signal sits at `ratio` of its unit (a plain value for gauges)."""
    job = lambda extra: f'job="{{job}}"' + (f",{extra}" if extra else "")  # noqa: E731
    if spec["kind"] == "ratio":
        num_name, num_matcher = spec["numerator"]
        rest_name, rest_matcher = spec["rest"]
        return [
            (f"{num_name}{{{job(num_matcher)}}}", f"0+{number(round(ratio * 100, 9))}x40"),
            (f"{rest_name}{{{job(rest_matcher)}}}", f"0+{number(round((1 - ratio) * 100, 9))}x40"),
        ]
    if spec["kind"] == "gauge":
        return [(f"{spec['metric']}{{{job('')}}}", f"{number(ratio)}x40")]
    if spec["kind"] == "increase":
        # A real counter never exports a 0 sample: it appears, at its first add, with a value (here after 5 minutes).
        return [(f"{spec['metric']}{{{job(spec.get('test_labels', ''))}}}", f"_x5 {number(ratio)}x35")]
    if spec["kind"] == "latency":
        # A histogram whose 99th percentile is `ratio` seconds: 98 of every 100 requests are at or under `ratio / 2`
        # and the other two are at or under `ratio * 1.5`; the 99th is halfway through the second bucket, which is
        # `ratio` by the linear interpolation. Counters, a minute apart.
        route = f'route="{LATENCY_TEST_LABELS["route"]}",procedure="{LATENCY_TEST_LABELS["procedure"]}"'
        return [
            (f"{spec['metric']}{{{job(route + ',le=' + chr(34) + bound + chr(34))}}}", f"0+{per}x40")
            for bound, per in ((number(ratio / 2), 98), (number(ratio * 1.5), 100), ("+Inf", 100))
        ]
    return [
        (f'db_client_connection_count{{{job("state=" + chr(34) + "used" + chr(34))}}}', f"{number(round(ratio * 100, 9))}x40"),
        (f"db_client_connection_max{{{job('')}}}", "100x40"),
    ]


def extra_labels(spec):
    """The labels besides `job` an alert of this kind carries, as the unit tests' series have them."""
    return LATENCY_TEST_LABELS if spec["kind"] == "latency" else None


def labels_lines(spec):
    labels = extra_labels(spec) or {}
    return [f"              {name}: {json.dumps(value)}" for name, value in labels.items()]


def render_tests(config):
    """A promtool test per signal: three jobs below, in the warning band and above critical."""
    lines = [
        "# Generated by tools/dashboards/alerts.py: edit that, never this file. `promtool test rules` runs it.",
        "# Per signal, three jobs: under the warning (nothing fires), in the warning band, and above critical.",
        "rule_files:",
        f"  - ../../../deploy/alerts/{RULES_NAME}",
        "evaluation_interval: 1m",
        "tests:",
    ]
    for signal, spec in SIGNALS.items():
        keys = config["signals"][signal]
        warning, critical = keys["warning"], keys["critical"]
        high = critical * 1.5 if spec["kind"] in ("gauge", "increase", "latency") else min(critical * 1.5, (critical + 1) / 2)
        cases = {"low": warning / 2, "band": (warning + critical) / 2, "high": high}
        lines.append(f"  - name: {signal}")
        lines.append("    interval: 1m")
        lines.append("    input_series:")
        for job, ratio in cases.items():
            for name, values in series(spec, ratio):
                lines.append(f"      - series: {json.dumps(name.replace('{job}', job))}")
                lines.append(f"        values: {json.dumps(values)}")
        lines.append("    alert_rule_test:")
        for_minutes = int(keys["for"][:-1])
        window_minutes = int(config["window"][:-1])
        eval_minutes = for_minutes + window_minutes + 4
        if spec["kind"] == "increase":
            eval_minutes = INCREASE_TEST_MINUTES + for_minutes
        if not (keys["for"].endswith("m") and config["window"].endswith("m")) or eval_minutes > 38:
            sys.exit(f"{signal}: `for` and window must be minutes and short for the generated tests")
        for level, job in (("warning", "band"), ("critical", "high")):
            summary, description = texts(signal, level, keys[level], extra_labels(spec))
            lines.append(f"      - eval_time: {eval_minutes}m")
            lines.append(f"        alertname: {SIGNALS[signal]['alert']}{level.capitalize()}")
            lines.append("        exp_alerts:")
            lines.append("          - exp_labels:")
            lines.append(f"              severity: {level}")
            lines.append(f"              job: {job}")
            lines += labels_lines(spec)
            lines.append("            exp_annotations:")
            lines.append(f"              summary: {json.dumps(summary)}")
            lines.append(f"              description: {json.dumps(description)}")
    for signal, spec in SIGNALS.items():
        keys = config["signals"][signal]
        for_minutes = int(keys["for"][:-1])
        eval_minutes = INCREASE_TEST_MINUTES + for_minutes if spec["kind"] == "increase" else for_minutes + int(config["window"][:-1]) + 4
        alert = spec["alert"]
        # Inside the warning band the critical alert stays silent.
        band = (keys["warning"] + keys["critical"]) / 2
        lines += [f"  - name: {signal}_critical_silent_in_band", "    interval: 1m", "    input_series:"]
        for name, values in series(spec, band):
            lines += [f"      - series: {json.dumps(name.replace('{job}', 'band'))}", f"        values: {json.dumps(values)}"]
        lines += [
            "    alert_rule_test:",
            f"      - eval_time: {eval_minutes}m",
            f"        alertname: {alert}Critical",
            "        exp_alerts: []",
        ]
        if spec["kind"] in ("gauge", "increase"):
            # The critical value itself is critical (inclusive), and the warning alert is then silent.
            summary, description = texts(signal, "critical", keys["critical"])
            lines += [f"  - name: {signal}_critical_inclusive", "    interval: 1m", "    input_series:"]
            for name, values in series(spec, keys["critical"]):
                lines += [f"      - series: {json.dumps(name.replace('{job}', 'edge'))}", f"        values: {json.dumps(values)}"]
            lines += [
                "    alert_rule_test:",
                f"      - eval_time: {eval_minutes}m",
                f"        alertname: {alert}Critical",
                "        exp_alerts:",
                "          - exp_labels:",
                "              severity: critical",
                "              job: edge",
                "            exp_annotations:",
                f"              summary: {json.dumps(summary)}",
                f"              description: {json.dumps(description)}",
                f"      - eval_time: {eval_minutes}m",
                f"        alertname: {alert}Warning",
                "        exp_alerts: []",
            ]
        if spec["kind"] == "increase":
            # The first event of a counter that did not exist before: it must read as its value, not as 0.
            first = {"payment_mismatches": 1, "topups_expired": 7}.get(signal, keys["warning"])
            summary, description = texts(signal, "warning", keys["warning"])
            first_labels = 'job="first"' + (f",{spec['test_labels']}" if "test_labels" in spec else "")
            lines += [
                f"  - name: {signal}_first_event",
                "    interval: 1m",
                "    input_series:",
                f"      - series: {json.dumps(spec['metric'] + '{' + first_labels + '}')}",
                f"        values: {json.dumps('_x10 ' + str(first) + 'x30')}",
                "    alert_rule_test:",
                f"      - eval_time: 20m",
                f"        alertname: {alert}Warning",
                "        exp_alerts:",
                "          - exp_labels:",
                "              severity: warning",
                "              job: first",
                "            exp_annotations:",
                f"              summary: {json.dumps(summary)}",
                f"              description: {json.dumps(description)}",
            ]
    window = int(config["absence"]["window"][:-1])
    hold = int(config["absence"]["for"][:-1])
    if not (config["absence"]["window"].endswith("m") and config["absence"]["for"].endswith("m")):
        sys.exit("absence: `window` and `for` must be minutes for the generated tests")
    rule = absent_rule(config)
    # The metric reports for 5 minutes and then stops; the alert is pending for `for` once a whole window is empty.
    lines += [
        "  - name: not_reporting",
        "    interval: 1m",
        "    input_series:",
        f"      - series: {json.dumps(ABSENT_METRIC + '{job=\"' + JOB + '\"}')}",
        '        values: "1 1 1 1 1 _x60"',
        "    alert_rule_test:",
        "      - eval_time: 4m",
        f"        alertname: {ABSENT_ALERT}",
        "        exp_alerts: []",
        f"      - eval_time: {5 + window + hold + 2}m",
        f"        alertname: {ABSENT_ALERT}",
        "        exp_alerts:",
        "          - exp_labels:",
        "              severity: critical",
        "            exp_annotations:",
        f"              summary: {json.dumps(rule['annotations']['summary'])}",
        f"              description: {json.dumps(rule['annotations']['description'])}",
    ]
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--thresholds", help="a partial thresholds file laid over the defaults")
    parser.add_argument("--out", help="write the rules here alone (and no tests, and no chart copy)")
    args = parser.parse_args()
    try:
        config = thresholds.load(args.thresholds)
    except (thresholds.Refused, OSError) as error:
        sys.exit(f"thresholds: {error}")
    text = render_rules(config)
    if args.out:
        out = Path(args.out)
        out.mkdir(parents=True, exist_ok=True)
        (out / RULES_NAME).write_text(text, encoding="utf-8")
        return
    for directory in (ROOT / "deploy" / "alerts", ROOT / "deploy" / "adam-treasury" / "alerts"):
        directory.mkdir(parents=True, exist_ok=True)
        (directory / RULES_NAME).write_text(text, encoding="utf-8")
    tests = ROOT / "tools" / "dashboards" / "tests"
    tests.mkdir(parents=True, exist_ok=True)
    (tests / "alerts.test.yaml").write_text(render_tests(config), encoding="utf-8")


if __name__ == "__main__":
    main()
