-- A lot's `remaining` changes on every draw. The partial index `ob_lot_open` (`WHERE remaining > 0`) reads `remaining` in
-- its predicate, so PostgreSQL treats the column as indexed and no update of a lot can be heap-only (HOT). Every draw then
-- wrote a new row version and a new entry in each of the table's five indexes, and no pass could prune them before it
-- committed. With one owner, a drain pass of 500 events updated the one lot 500 times, and each update walked the
-- entries of the versions before it: the pass touched about 620 buffers per event (benchmark of 2026-12-10, TRE-15).
--
-- The index becomes a plain index on `account_id`, named `ob_lot_account`, so an update stays on
-- the heap page while the page has room. No query changes and no result changes: every reader already filters `remaining > 0`
-- itself. The cost is that exhausted lots stay in the index until the lot is deleted, and lots are never deleted. A lot
-- is a few hundred bytes, and an owner has a few of them per month, so the index stays small beside `ob_entry`.
--
-- `fillfactor` 70 leaves room on a page for the new versions of the updates of one pass, which a HOT update needs. It
-- applies to the pages written from now on. The benchmark's buffers per event over three runs: 138 to 185 with it,
-- 138 to 420 without it.
DROP INDEX ob_lot_open;
CREATE INDEX ob_lot_account ON ob_lot (account_id);
ALTER TABLE ob_lot SET (fillfactor = 70);
