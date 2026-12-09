# Back up and restore the database

To back up adam-treasury, dump its PostgreSQL database with `pg_dump` in the custom format. To restore it, load the dump
into a new, empty database with `pg_restore`, check the ledger, and point the service at it.

The service keeps all of its state in that one database (the [architecture](architecture/README.md) says why). One dump
holds the ledger, the balances, the price book and the once-only records. [A check in CI](#what-ci-proves) runs
these steps on a stand-in database.

## Before you start

- You need PostgreSQL 19 or later on the server, and `pg_dump`, `pg_restore` and `psql` of version 19 or later. `pg_dump`
  refuses a server newer than itself (*verified 2026-12-08*, [pg_dump](https://www.postgresql.org/docs/current/app-pgdump.html)).
- You need a role that can read every table, and, to restore, a role that can create a database.
- You need the configuration file of the service. A restored database holds currency and label numbers, and the service
  refuses to start when the file does not list them. See [the configuration](configuration.md).
- Decide where the dump may be stored. It holds every owner, account, balance and event of the ledger. Treat it like the
  database. Where it lives and who may read it is your decision, not this repository's.

## What must come back together

The ledger is double-entry. A restore is good only when all of these hold:

- Every ledger transaction has entries that sum to zero (`ob_txn` and `ob_entry`).
- The lot balances and the debts equal the sum of their entries (the views `ob_lot_drift` and `ob_debt_drift` are empty).
- The once-only records are there: `ob_credit` and `ob_reversal` (credits and reversals by their ids), `ob_usage_event`
  and `ob_event_outcome` (events by their ids), and `ob_top_up`. A replay after the restore is then recognised and
  moves no money, as [the ledger page](ledger.md) describes.
- The triggers are there. The append-only triggers of the ledger tables refuse an update or a delete.

One `pg_dump` run reads one snapshot, so these parts come from the same moment. It does not block readers or writers
(*verified 2026-12-08*, [pg_dump](https://www.postgresql.org/docs/current/app-pgdump.html)). Do not dump table by table
(`--table`): a partial dump can split a transaction from its entries.

## Back up

1. Dump the database. The custom format is compressed and lets `pg_restore` pick what to restore (*verified 2026-12-08*,
   same page). `--no-owner` and `--no-privileges` keep roles of this server out of the file.

   ```sh
   pg_dump --format=custom --no-owner --no-privileges --file treasury.dump "$DATABASE_URL"
   ```

2. Check the file is not empty, and list its contents:

   ```sh
   pg_restore --list treasury.dump | head
   ```

3. Store the dump where your policy says. Keep the version of the service next to it. The dump holds the migrations
   that ran. The service of that version, or a later one, can run on it.

The service can keep running during the dump.

## Restore

1. Stop the service that uses the old database, or keep it away from the new one. Two services must never write to
   one ledger from two copies.
2. Create a new, empty database from `template0`, so nothing local is added to it (*verified 2026-12-08*,
   [pg_dump](https://www.postgresql.org/docs/current/app-pgdump.html)):

   ```sh
   psql "$ADMIN_URL" -c "CREATE DATABASE treasury_restored WITH TEMPLATE template0"
   ```

3. Load the dump. `--exit-on-error` stops at the first failure, so a half-restored database is never mistaken for a good
   one:

   ```sh
   pg_restore --no-owner --no-privileges --exit-on-error --dbname "$RESTORED_URL" treasury.dump
   ```

4. Run `ANALYZE`. A dump does not carry the planner's statistics by default (*verified 2026-12-08*,
   [pg_dump](https://www.postgresql.org/docs/current/app-pgdump.html)).

   ```sh
   psql "$RESTORED_URL" -c "ANALYZE"
   ```

Do not restore into the database that holds the data you are replacing. Restore beside it, check, then switch.

## Check the restored database

Run these on the restored database. Each query must return what the comment says.

```sql
-- Transactions that do not balance, or have no entry: 0 rows
SELECT t.txn_id
FROM ob_txn t LEFT JOIN ob_entry e USING (txn_id)
GROUP BY t.txn_id
HAVING count(e.txn_id) = 0 OR sum(e.amount) <> 0;

-- Lots and debts that drifted from their entries: 0 rows each
SELECT * FROM ob_lot_drift;
SELECT * FROM ob_debt_drift;

-- Decided events with no outcome record: 0 rows
SELECT e.event_id FROM ob_usage_event e
WHERE e.state <> 'received'
  AND NOT EXISTS (SELECT 1 FROM ob_event_outcome o WHERE o.event_id = e.event_id);
```

Then compare the restored database with the old one, if you still have it:

1. Row counts of the tables you care about, at least `ob_entry`, `ob_credit`, `ob_usage_event`, `ob_event_outcome`
   and `ob_top_up`. Compare them with the counts taken when the dump started. A dump of a busy database is one
   moment; later rows are not in it.
2. Debts: `SELECT owner, currency, debt FROM ob_balance ORDER BY owner, currency`.
3. Balances: start the service on the restored database and call `getBalance` for a few owners. They must equal the
   balances you read before the backup.

Last, start the service on the restored database. At start it applies migrations that are missing, and it refuses a
database that holds a currency or label number the configuration does not list. Then replay a credit or a usage event
you know the old service booked. The answer must be a replay (`replayed: true` or `replayed: 1`). A changed payload
under the same id must be a conflict (`409`).

## When a step fails

```mermaid
sequenceDiagram
  participant O as Operator
  participant S as Source database
  participant F as Dump file
  participant R as Restored database
  participant V as Service
  O->>S: pg_dump --format=custom
  S-->>F: one snapshot
  O->>R: CREATE DATABASE from template0
  O->>R: pg_restore --exit-on-error
  F-->>R: schema, data, triggers
  O->>R: ledger queries, row counts, debts
  R-->>O: 0 rows of drift, counts equal
  O->>V: start on the restored database
  V->>R: migrate, check the configuration
  O->>V: replay a known credit and event
  V-->>O: recognised, nothing written
```

```mermaid
stateDiagram-v2
  [*] --> Live
  Live --> Dumped: pg_dump
  Dumped --> Live: dump file empty or unreadable
  Dumped --> Restoring: pg_restore into a new database
  Restoring --> Failed: version mismatch, or an error under --exit-on-error
  Failed --> Dumped: drop the new database, fix, retry
  Restoring --> Loaded: restore ends with no error
  Loaded --> Failed: ledger does not balance, drift, or counts differ
  Loaded --> Verified: queries and counts pass
  Verified --> Failed: service refuses it, or a replay is not recognised
  Verified --> Serving: service starts and recognises a replay
  Serving --> [*]
```

| What you see | Cause | What to do |
|---|---|---|
| `pg_dump: error: aborting because of server version mismatch` | The tool is older than the server | Use the tool of the server's major version or later |
| `pg_restore` stops with an error | The target is not empty, a role is missing, or the server is older than 19 | Drop the new database, create it from `template0`, restore again with `--no-owner` on a PostgreSQL 19 server |
| A query of the check returns rows | The dump or the restore lost data | Do not use the database. Drop it and restore again. If it repeats, the dump is bad: take a new one |
| The service refuses to start on a number | The configuration file does not list a currency or label number the database holds | Use the configuration file the old service used |
| A replay is booked again | The once-only tables did not come back | Do not use the database. This is the failure the CI check looks for |

## Point-in-time recovery

A logical dump restores the database to the moment of the dump. Recovery to another moment, such as the minute before an
error, needs continuous archiving of the write-ahead log with a base backup. `pg_dump` cannot take part in it
(*verified 2026-12-08*, [continuous archiving](https://www.postgresql.org/docs/current/continuous-archiving.html)).
Whether and how a deployment archives is the operator's concern, with the platform that runs PostgreSQL. This
repository ships no archiving, and no page here depends on it.

## What CI proves

The job `backup-restore` of `.github/workflows/ci.yml` runs `tools/backup-restore/check.sh` against a PostgreSQL 19
container:

1. It starts the service on a new database, so the service applies the migrations.
2. It books three credits and four usage events through the API. One owner uses more than it holds, so debt is booked.
   It also makes a top-up of 5.00 EUR and refunds 2.00 EUR of it.
   The stand-in of [the end-to-end example](../examples/end-to-end/README.md) takes the payment, so no real provider is called. So `ob_top_up` and `ob_reversal` hold one row each
   before the dump.
3. It dumps the database and restores the dump into a new one. It compares every table (rows and a hash of its
   content), the functions, the triggers and the constraints. It checks that `ob_top_up` and `ob_reversal` are not empty
   and equal the source. It runs the queries above. It checks that a delete on `ob_entry` is refused.
4. It starts the service on the restored database and replays a usage event, a changed usage event, a credit, the top-up's
   payment and the refund. It checks that the ledger tables are unchanged.
5. A second run backs up without the data of `ob_entry`, `ob_top_up` and `ob_reversal`. It passes only when the check notices each.

This proves the steps on a stand-in. It has not run on a real deployment, with its size, its roles, its storage or its
point-in-time recovery. See the [roadmap](../ROADMAP.md).
