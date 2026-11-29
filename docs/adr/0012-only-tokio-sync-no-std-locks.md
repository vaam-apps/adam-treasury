# 0012. Only `tokio::sync`: no lock, once-cell or channel of `std` anywhere

Status: **Accepted** (2026-11-29), by the repository owner, `stephane-segning`.

*Amended 2026-11-29:* `get_or_init` first ran `init` before it stored the value. Threads that arrived together on an empty
cell each ran `init`, and the cell dropped all but one value. A side-effecting `init` ran twice. It now runs `init` at most
once: `OnceCell::get_or_init` over an async block with no await, polled by hand, with `yield_now` while another thread
initialises. The rule that `init` must be idempotent is gone. Source: <https://github.com/vymalo/another-adam-rs/pull/702>.

## Context

The owner, 2026-11-29: *"Ensure no backend uses std's sync:* too. Only tokio"* and, asked about code with no `await`,
*"Everything, no exceptions"*. The owner had the same rule applied the same day to the orchestration layer of the same family
([its ADR 0115](https://github.com/vymalo/another-agentic-system/pull/765)).

The workspace used `std::sync` in these places (*verified 2026-11-29 at `e951ac9`*, by
`git grep -nE 'std::sync::(Mutex|RwLock|OnceLock|mpsc)|PoisonError'`):

| Kind | Where | Sites |
|---|---|---|
| A `Mutex` or `RwLock` read from plain getters and setters | the test issuer of `openbilling-jwt` (2), the metrics registry (1 `Mutex`), the SDK's token (1 `RwLock`), the vpay stand-in (1), the telemetry test collector (1) and a subscriber probe in its tests (1), the end-to-end alert sink (1) | 8 |
| A `Mutex<Option<Instant>>` that rate-limits a call | the notify throttle of `openbilling-pg`, the warning throttle of `openbilling-telemetry` | 2 |
| A `OnceLock` | the registry's recorder, and `global()` | 2 |
| Fakes in a pure crate's tests | `openbilling-core`: a scripted provider and ledger (3 `Mutex`es) | 3 |
| A `std::sync::mpsc` channel | the SIGTERM test of the binary | 1 |

## Decision

1. **No `std::sync` synchronisation primitive** in crates, binaries, tests or test kits: `Mutex`, `RwLock`, `Condvar`,
   `Barrier`, `Once`, `OnceLock`, `LazyLock`, `mpsc`, `PoisonError`; not `parking_lot`, `once_cell::sync` or
   `lazy_static` either. `Arc`, `Weak` and atomics stay: they are not locks. No `blocking_*` method of tokio's own.
2. **The replacement depends on who touches the state.**

   | State | Replacement |
   |---|---|
   | Touched by code with no `await` (a getter, a setter, a `Drop`, a stand-in) | `openbilling_cell::Cell<T>`: a `tokio::sync::watch` channel with no receiver, changed in place with `send_modify`, read with `borrow`. A new leaf crate, `openbilling-cell`, depends on tokio's `sync` feature alone |
   | Held by async code, or `T` is only `Send` | `tokio::sync::Mutex`, awaited (`openbilling-vpay`'s token cache already is) |
   | A counter, a flag | an atomic |
   | A `static` computed once | `tokio::sync::OnceCell`, filled by `openbilling_cell::get_or_init` where there is no `await`; `init` runs at most once (amended 2026-11-29) |
   | A signal to another thread | `tokio::sync::mpsc`, `oneshot`, `watch`, `Notify`; a test thread that waits on one waits inside `Runtime::block_on` |
   | The SDK's bearer token | a `tokio::sync::watch::Sender` used directly: the SDK is published to crates.io, so it cannot depend on the unpublished `openbilling-cell` |

3. **`openbilling-core` takes no tokio.** Its rule is no async runtime, and it holds no lock in its code. Its tests had a
   scripted provider and ledger behind `Mutex`es. They now keep their scripts in `thread_local!` cells. Each test runs
   on its own thread, and the test's `block_on` polls on that thread. A counter is a `std::cell::Cell`. The fakes'
   `Send + Sync` bound is met because the fakes hold no state. The ledger fake resets its thread-local on creation, so a
   test never sees another's script.
4. **`openbilling-metrics` gains one dependency.** It had none. It now depends on `openbilling-cell`, which depends on
   tokio's `sync` feature alone: no runtime, no I/O. Its callers (`openbilling-pg`, `openbilling-http`) already depend on
   tokio. The registry's state is a `Cell`, its recorder and `global()` are `OnceCell`s.
5. **The build refuses a return.** `clippy.toml` lists each type, method and macro under `disallowed-types`,
   `disallowed-methods` and `disallowed-macros`, each with a reason that points here. `cargo clippy ... -D warnings`
   turns a use into an error. *Proven once, 2026-11-29*: a scratch file with a `std::sync::Mutex`, an `OnceLock`,
   `mpsc::channel()` and `blocking_lock()` raised the `disallowed` errors, and the author deleted it.

## Consequences

- **API changes.** `openbilling_vpay::stand_in::Shared` (feature `stand-in`, test code) is `Arc<Cell<Vpay>>`, not
  `Arc<Mutex<Vpay>>`: callers use `read` and `with` instead of `lock().unwrap()`. `openbilling-metrics` gains a
  dependency. No port, no HTTP route and no public item of a published crate changes.
- **A `Cell` is not a `Mutex`.** It needs `T: Send + Sync`. A closure cannot return a borrow of the state. A `with` on the
  same cell from inside its own closure deadlocks, as a second `lock()` would.
- **A panic no longer poisons.** The old code took poisoned locks over; tokio's primitives never poison.
- **Not covered:** locks that third-party crates use inside themselves, and the vendored skills under `.agents/`.

## Alternatives rejected

- A spin loop on `try_lock`, or `blocking_lock` in synchronous code: a hand-made lock, or a blocked runtime thread.
- Keeping `std` locks in tests and test kits because nothing awaits there: the owner said no exceptions.
- `tokio` in `openbilling-core`, even as a dev-dependency, for its tests' fakes: it breaks the crate's "no async" rule.
