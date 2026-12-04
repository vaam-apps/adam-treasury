# Rules of this repository

The twelve rules every change is checked against, in full. The agent guide carries a short form.

1. **PostgreSQL is the only infrastructure.** No broker, no cache in the write path. A notification wakes a worker; the
   table is the truth.
2. **Every write is once-only.** An event, a credit and a debit each have a caller-given id; a replay changes nothing.
3. **Money is integers** in micro-units of the account's currency (10^-6 of its major unit; ADR 0001, amended
   2026-11-27), never a float, never converted between currencies. Time is UTC.
4. **Ports and adapters.** Storage and identity are traits with a conformance testkit; binaries only compose them.
5. **Decisions are ADRs.** The maintainers keep them in their private context repository, numbered in order.
   [Section 9](architecture/09-architecture-decisions.md) lists each one. Change a past decision with a dated
   *Amended* note, never silently.
6. **Mark facts** about third parties *verified* (date and source) or *unverified*.
7. **This repository is public.** No customer, deployment, price list or market of any operator goes in it.
8. **Every crate has a `README.md`** next to its `Cargo.toml` (with `readme = "README.md"` and
   `license = "Apache-2.0"`). Update it in the same change as its public API, environment variables or tests.
9. **Errors carry a class** (`adam_treasury_core::Classify`). Callers decide from the class, never from the variant, and
   an error never holds a secret or the value it refused. `thiserror` in libraries, `anyhow` in binaries.
10. **Tests that need a database skip when `TREASURY_TEST_DATABASE_URL` is unset** and fail instead under
    `TREASURY_TEST_REQUIRE_DB=1` (CI sets it).
11. **PostgreSQL 19 is the minimum.** Use its features rather than workarounds for older versions (ADR 0001, amended
    2026-11-27); the store refuses an older server at connect.
12. **SQL first: the ledger's rules live in PostgreSQL** (ADR 0002).
    - Debit, credit by source, reversal, the drain, the draw order, intake's checks and the reads are functions,
      constraints, triggers and views in `crates/adam-treasury-pg/migrations/`.
    - So are the price book's checks, its content hash, rating and rounding (ADR 0004).
    - Rust keeps the port, the types, the wiring, the YAML parsing and the tests. It never implements a rule a second
      time.
    - Writes and internal operations are functions called as `SELECT … FROM fn($1, …)`. A read that carries no rule is
      a plain parameterized query. Reads for external clients are CrateStack's (the owner's decisions of 2026-11-27).
    - Plain SQL gets a SQL-standard body: `LANGUAGE sql`, `RETURN` or `BEGIN ATOMIC … END`. These are parsed at
      creation, their dependencies are tracked, and they take no polymorphic arguments.
    - `LANGUAGE plpgsql` is for control flow or `RAISE` with a SQLSTATE only, and the function's comment says which.
    - Use functions, not procedures, where the caller needs rows back.
    - Atomicity is the caller's transaction, not `BEGIN ATOMIC`.
    - Custom SQLSTATEs are class `OB`. They are mapped to a refusal or a class in one place,
      `crates/adam-treasury-pg/src/sqlstate.rs`, whose tests hold the table and the migrations to the same codes.
    - Never edit an applied migration: add one.
13. **Only `tokio::sync`** (ADR 0012, the owner's rule, no exceptions). Use no `std::sync` lock, once-cell or channel
    (`Mutex`, `RwLock`, `Condvar`, `Barrier`, `Once`, `OnceLock`, `LazyLock`, `mpsc`, `PoisonError`).
    Use no `parking_lot`, `once_cell::sync` or `lazy_static`.
    Use no `blocking_*` method of tokio's own. This holds in code, tests and test kits.
    `clippy.toml` refuses each. `Arc` and atomics stay.
    - Async code awaits a `tokio::sync::Mutex`.
    - Code with no `await` (a getter, a `Drop`, a stand-in) uses `adam_treasury_cell::Cell`.
    - A static is a `tokio::sync::OnceCell`.
    - `adam-treasury-core` takes no tokio, so it holds no lock: its tests use `thread_local!`.
