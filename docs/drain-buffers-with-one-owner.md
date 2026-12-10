# Drain buffers with one owner

The study of #106 found a cost with one owner. Each `ob_drain` pass touched about 310 000 buffers, about 620 per event.
This page gives the cause and the fix.

The conditions were these. The service was a debug build. There was one owner, with 100 events per call, 16 calls at a
time and a pool of 10. Each run had a fresh database on PostgreSQL 19.0 with its defaults, on the box described above.
The count is `shared_blks_hit + shared_blks_read` of the `ob_drain` call in `pg_stat_statements`, divided by the events.

| Events | Before: buffers per pass | Before: per event | After: per event (runs) |
|---|---|---|---|
| 5 000 | 217 000 | 652 | 178, 178 |
| 20 000 | 231 000 | 657 | 148, 163, 185 |
| 60 000 | 258 000 | 679 | 141, 153 |

The cost did not grow much with the owner's history: 652 to 679 from 5 000 to 60 000 events. It grew with the position of an
event in its pass, and a pass held up to 500 events of one owner.

The cause is the lot row. Every draw lowers `remaining` on it. The partial index `ob_lot_open` (`WHERE remaining > 0`) reads that column
in its predicate, so PostgreSQL could not make the update heap-only. Each of the 500 updates of a pass wrote a new row version
and a new entry in every index of `ob_lot`. Nothing could be pruned before the pass committed. The 500th update walked the
index entries of the 499 versions before it. `auto_explain` showed one `UPDATE ob_lot` with 1 063 buffer hits
and a bitmap scan of `ob_lot_open` that returned 776 entries for one lot. With 100 owners a pass touches each lot only five
times, which is part of why one owner is slower.

The fix is migration `20261210000003`. It replaces the partial index with a plain index on `account_id` and sets `fillfactor` 70 on
`ob_lot`. The updates then stay on the page. No query and no result changes. The test `a_drain_updates_the_lot_in_the_heap_only`
checks the results and that at least 45 of 50 updates in one transaction are heap-only. Without the migration it fails.

What is left is about 140 to 185 buffers per event. It comes from the outcome update, the transaction, the entries, the sum
of drawable credit and the balance check. The spread between runs comes from how many events the passes held. It also
comes from rows that autovacuum had or had not pruned. Without `fillfactor` the same three runs gave 138, 295 and 420, so the
setting is kept. These are buffers, not seconds: a debug build on a shared box did not show a stable change in events/s.
A release build was not measured.

Not measured:

- A heavy owner with several lots.
- A pass interrupted by readers that hold the horizon back.
- The size of `ob_lot_account` after months, when exhausted lots stay in it.

## Related

- [What limits throughput](what-limits-throughput.md)
- [The migrations](migrations.md)
- [The benchmark results](benchmark-results.md)
