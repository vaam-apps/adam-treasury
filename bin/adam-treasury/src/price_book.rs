//! The price book from a mounted file (`price_book` in the configuration file): `serve` reads the file at start and
//! every `price_book.every`, and loads its content when it changed since the last content it tried.
//!
//! The load is the API's own: [`PriceBook::load_price_list`], so the file and `loadPriceList` both go through
//! `ob_load_price_list`, which is once-only by content hash (ADR 0004). The file adds no rule and no second way to
//! write a version. What this module decides is only *when* to call it, from the class of the answer (agent guide,
//! rule 9):
//!
//! - the content the file held the last time it was tried, unchanged: nothing is called;
//! - a new version, or one already loaded (`replayed`, after a restart or on a second replica): the content is
//!   remembered;
//! - refused by a rule (class `invalid` or `conflict`, such as `back_dated`): the content is remembered and not tried
//!   again until the file changes, because the same list gets the same answer. The version in force stays;
//! - the store failed (class `unavailable` or `internal`): the content is not remembered, so the next tick tries it
//!   again;
//! - the file is missing, larger than [`MAX_PRICE_BOOK_BYTES`] or not UTF-8: nothing is called, and the next tick
//!   reads it again.
//!
//! Nothing here holds a price or the file's content in a message: an outcome names a version, a time, a class, a rule
//! and a position in the list.

use std::future::Future;
use std::io::Read as _;
use std::path::Path;

use adam_treasury_core::{
    Classify, ErrorClass, LedgerError, ListPosition, Loaded, PriceBook, Rule,
};
use adam_treasury_telemetry::{Counter, Metrics};

/// The largest price book file read: 1 MiB, the most `loadPriceList` takes (`PriceListInput.yaml`, at most 1 048 576
/// characters). So a file the service loads can also be loaded by hand, and the reverse. That is a few thousand
/// prices, sixteen times the configuration file's cap. A larger file is not read past the cap, and not loaded.
pub const MAX_PRICE_BOOK_BYTES: u64 = 1024 * 1024;

/// Why the file could not be read. The next tick reads it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// There is no file at the path.
    Missing,
    /// The file is larger than [`MAX_PRICE_BOOK_BYTES`].
    TooLarge,
    /// The file is not UTF-8 text.
    NotUtf8,
    /// Any other failure to open or read it (permissions, a directory, an I/O error).
    Failed,
}

impl Unreadable {
    /// What happened, in fixed text.
    pub const fn describe(self) -> &'static str {
        match self {
            Self::Missing => "there is no file at the path",
            Self::TooLarge => "the file is larger than 1 MiB, the most loadPriceList takes",
            Self::NotUtf8 => "the file is not UTF-8 text",
            Self::Failed => "the file could not be opened or read",
        }
    }
}

/// Reads the file at `path`, at most [`MAX_PRICE_BOOK_BYTES`]. Blocking: `serve` runs it on the blocking pool.
pub fn read(path: &Path) -> Result<String, Unreadable> {
    let file = std::fs::File::open(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => Unreadable::Missing,
        _ => Unreadable::Failed,
    })?;
    let mut bytes = Vec::new();
    // One byte past the cap tells a file at the cap from a larger one, without reading the rest.
    file.take(MAX_PRICE_BOOK_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Unreadable::Failed)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_PRICE_BOOK_BYTES {
        return Err(Unreadable::TooLarge);
    }
    String::from_utf8(bytes).map_err(|_| Unreadable::NotUtf8)
}

/// The one call the watch makes: load a YAML price list. Every [`PriceBook`] is one; a test passes a fake.
pub trait Loader {
    /// [`PriceBook::load_price_list`].
    fn load(&self, yaml: &str) -> impl Future<Output = Result<Loaded, LedgerError>> + Send;
}

impl<T: PriceBook + Sync> Loader for T {
    fn load(&self, yaml: &str) -> impl Future<Output = Result<Loaded, LedgerError>> + Send {
        self.load_price_list(yaml)
    }
}

/// A rule's refusal of the file's list: what the log names. No value of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// `invalid` or `conflict`.
    pub class: ErrorClass,
    /// The rule, such as [`Rule::BackDated`]; `None` for a store error of a permanent class.
    pub rule: Option<Rule>,
    /// Where in the list, when the refusal names it.
    pub position: Option<ListPosition>,
}

/// What one tick did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The file holds the content tried last: nothing was called.
    Unchanged,
    /// The content is a new version.
    Loaded(Loaded),
    /// The content is a version already loaded (a restart, or another replica loaded it first).
    Replayed(Loaded),
    /// A rule refused the content. It is not tried again until the file changes.
    Refused(Refused),
    /// The file could not be read. The next tick reads it again.
    Unreadable(Unreadable),
    /// The store did not answer (`unavailable`) or failed (`internal`). The next tick tries the content again.
    Failed(ErrorClass),
}

impl Outcome {
    /// The `outcome` label of `treasury.price_book.loads`; `None` for a tick that called nothing.
    pub const fn label(&self) -> Option<&'static str> {
        match self {
            Self::Unchanged => None,
            Self::Loaded(_) => Some("loaded"),
            Self::Replayed(_) => Some("replayed"),
            Self::Refused(_) => Some("refused"),
            Self::Unreadable(_) => Some("unreadable"),
            Self::Failed(_) => Some("failed"),
        }
    }

    /// Counts the outcome in `treasury.price_book.loads`, once per tick that did something.
    pub fn count(&self, metrics: &Metrics) {
        if let Some(outcome) = self.label() {
            metrics.add(Counter::PriceBookLoads, &[("outcome", outcome)], 1);
        }
    }
}

/// The state of the watch: the content it last tried and will not try again. Owned by its one task, so it needs no
/// lock.
#[derive(Debug, Default)]
pub struct Watch {
    tried: Option<String>,
}

impl Watch {
    /// One tick: `read` is what reading the file gave. Calls `book` only for content it has not settled yet.
    pub async fn tick(&mut self, read: Result<String, Unreadable>, book: &impl Loader) -> Outcome {
        let content = match read {
            Ok(content) => content,
            Err(why) => return Outcome::Unreadable(why),
        };
        if self.tried.as_deref() == Some(content.as_str()) {
            return Outcome::Unchanged;
        }
        match book.load(&content).await {
            Ok(loaded) => {
                self.tried = Some(content);
                if loaded.replayed {
                    Outcome::Replayed(loaded)
                } else {
                    Outcome::Loaded(loaded)
                }
            }
            Err(error) => match error.class() {
                // The same list gets the same answer: wait for the file to change.
                class @ (ErrorClass::Invalid | ErrorClass::Conflict) => {
                    self.tried = Some(content);
                    Outcome::Refused(Refused {
                        class,
                        rule: error.rule(),
                        position: error.refusal().and_then(|r| r.position()).cloned(),
                    })
                }
                // Not the list's fault: the next tick tries it again.
                class @ (ErrorClass::Unavailable | ErrorClass::Internal) => Outcome::Failed(class),
            },
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use adam_treasury_cell::Cell;
    use adam_treasury_core::{PriceVersionId, Refusal, Timestamp};

    use super::*;

    /// A price book in memory that answers by the list's first line: `refuse` is refused `back_dated` at line 1,
    /// `conflict` is refused `version_conflict`, `down` is a store that does not answer, `bug` an internal fault;
    /// anything else is a version, new the first time its content is seen and replayed after. It records every call.
    #[derive(Default)]
    struct FakeBook {
        calls: Cell<Vec<String>>,
        versions: Cell<Vec<String>>,
    }

    impl FakeBook {
        fn calls(&self) -> usize {
            self.calls.with(|calls| calls.len())
        }
    }

    fn store_error(class: ErrorClass) -> LedgerError {
        LedgerError::Store {
            class,
            source: Box::new(std::io::Error::other("fake")),
        }
    }

    impl Loader for FakeBook {
        fn load(&self, yaml: &str) -> impl Future<Output = Result<Loaded, LedgerError>> + Send {
            self.calls.with(|calls| calls.push(yaml.to_owned()));
            let answer = match yaml.lines().next().unwrap_or_default() {
                "refuse" => Err(LedgerError::Refused(Refusal::at(
                    Rule::BackDated,
                    ListPosition::with_key(1, 17, "effective_from").unwrap(),
                ))),
                "conflict" => Err(Rule::VersionConflict.into()),
                "down" => Err(store_error(ErrorClass::Unavailable)),
                "bug" => Err(store_error(ErrorClass::Internal)),
                _ => {
                    let (n, replayed) = self.versions.with(|versions| {
                        match versions.iter().position(|v| v == yaml) {
                            Some(n) => (n, true),
                            None => {
                                versions.push(yaml.to_owned());
                                (versions.len() - 1, false)
                            }
                        }
                    });
                    Ok(Loaded {
                        version: PriceVersionId::new(format!("00000000-0000-4000-8000-{n:012}"))
                            .unwrap(),
                        effective_from: Timestamp::from_unix_micros(1_800_000_000_000_000).unwrap(),
                        content_hash: format!("{n:064}"),
                        replayed,
                    })
                }
            };
            std::future::ready(answer)
        }
    }

    const LIST_A: &str =
        "effective_from: \"2027-01-01T00:00:00Z\"\nmeters: [{name: tokens.input}]\n";
    const LIST_B: &str =
        "effective_from: \"2027-02-01T00:00:00Z\"\nmeters: [{name: tokens.input}]\n";

    fn ok(text: &str) -> Result<String, Unreadable> {
        Ok(text.to_owned())
    }

    #[tokio::test]
    async fn the_same_content_twice_is_loaded_once() {
        let book = FakeBook::default();
        let mut watch = Watch::default();
        assert!(matches!(
            watch.tick(ok(LIST_A), &book).await,
            Outcome::Loaded(_)
        ));
        assert_eq!(watch.tick(ok(LIST_A), &book).await, Outcome::Unchanged);
        assert_eq!(watch.tick(ok(LIST_A), &book).await, Outcome::Unchanged);
        assert_eq!(book.calls(), 1, "unchanged content calls nothing");
    }

    #[tokio::test]
    async fn changed_content_is_loaded_again_and_content_already_in_the_store_is_a_replay() {
        let book = FakeBook::default();
        let mut watch = Watch::default();
        let first = watch.tick(ok(LIST_A), &book).await;
        let Outcome::Loaded(a) = first else {
            panic!("{first:?}")
        };
        assert!(matches!(
            watch.tick(ok(LIST_B), &book).await,
            Outcome::Loaded(_)
        ));
        assert_eq!(book.calls(), 2, "a change is a second call");
        // Back to A: the store has it, so the same version is answered as a replay.
        assert_eq!(
            watch.tick(ok(LIST_A), &book).await,
            Outcome::Replayed(Loaded {
                replayed: true,
                ..a
            })
        );
        assert_eq!(book.calls(), 3);
        // A restart (a new watch) on a file the store already holds: one call, a replay, then quiet.
        let mut restarted = Watch::default();
        assert!(matches!(
            restarted.tick(ok(LIST_A), &book).await,
            Outcome::Replayed(_)
        ));
        assert_eq!(restarted.tick(ok(LIST_A), &book).await, Outcome::Unchanged);
        assert_eq!(book.calls(), 4);
    }

    #[tokio::test]
    async fn a_refused_list_is_counted_and_not_tried_again_until_the_file_changes() {
        let book = FakeBook::default();
        let metrics = Metrics::new();
        let mut watch = Watch::default();
        let refused = format!("refuse\n{LIST_A}");
        let outcome = watch.tick(ok(&refused), &book).await;
        outcome.count(&metrics);
        assert_eq!(
            outcome,
            Outcome::Refused(Refused {
                class: ErrorClass::Invalid,
                rule: Some(Rule::BackDated),
                position: ListPosition::with_key(1, 17, "effective_from"),
            })
        );
        for _ in 0..3 {
            let again = watch.tick(ok(&refused), &book).await;
            again.count(&metrics);
            assert_eq!(again, Outcome::Unchanged);
        }
        assert_eq!(book.calls(), 1, "the same list is not tried again");
        let refused_count = |m: &Metrics| {
            m.snapshot()
                .counter(Counter::PriceBookLoads, Some(&[("outcome", "refused")]))
        };
        assert_eq!(refused_count(&metrics), 1, "counted once");
        // A conflict is permanent too.
        let conflict = watch.tick(ok("conflict\n"), &book).await;
        assert!(matches!(
            conflict,
            Outcome::Refused(Refused {
                class: ErrorClass::Conflict,
                rule: Some(Rule::VersionConflict),
                position: None
            })
        ));
        assert_eq!(
            watch.tick(ok("conflict\n"), &book).await,
            Outcome::Unchanged
        );
        // The file changes: it is tried, and loads.
        let loaded = watch.tick(ok(LIST_B), &book).await;
        loaded.count(&metrics);
        assert!(matches!(loaded, Outcome::Loaded(_)));
        assert_eq!(book.calls(), 3);
        let snapshot = metrics.snapshot();
        assert_eq!(
            snapshot.counter(Counter::PriceBookLoads, Some(&[("outcome", "loaded")])),
            1
        );
        assert_eq!(snapshot.counter(Counter::PriceBookLoads, None), 2);
    }

    #[tokio::test]
    async fn a_store_that_fails_is_tried_again_at_the_next_tick() {
        let book = FakeBook::default();
        let mut watch = Watch::default();
        for _ in 0..3 {
            assert_eq!(
                watch.tick(ok("down\n"), &book).await,
                Outcome::Failed(ErrorClass::Unavailable)
            );
        }
        assert_eq!(book.calls(), 3, "each tick tries the content again");
        assert_eq!(
            watch.tick(ok("bug\n"), &book).await,
            Outcome::Failed(ErrorClass::Internal)
        );
        assert_eq!(
            watch.tick(ok("bug\n"), &book).await,
            Outcome::Failed(ErrorClass::Internal)
        );
        assert_eq!(book.calls(), 5);
        // A failure leaves the last settled content as it was: A loaded, then a failure, then A again is quiet.
        let mut watch = Watch::default();
        assert!(matches!(
            watch.tick(ok(LIST_A), &book).await,
            Outcome::Loaded(_)
        ));
        assert!(matches!(
            watch.tick(ok("down\n"), &book).await,
            Outcome::Failed(_)
        ));
        assert_eq!(watch.tick(ok(LIST_A), &book).await, Outcome::Unchanged);
    }

    #[tokio::test]
    async fn an_unreadable_file_calls_nothing_is_counted_and_is_read_again() {
        let book = FakeBook::default();
        let metrics = Metrics::new();
        let mut watch = Watch::default();
        let missing = std::env::temp_dir().join(format!(
            "ob-price-book-missing-{}/list.yaml",
            std::process::id()
        ));
        for _ in 0..2 {
            let outcome = watch.tick(read(&missing), &book).await;
            outcome.count(&metrics);
            assert_eq!(outcome, Outcome::Unreadable(Unreadable::Missing));
        }
        assert_eq!(book.calls(), 0);
        assert_eq!(
            metrics
                .snapshot()
                .counter(Counter::PriceBookLoads, Some(&[("outcome", "unreadable")])),
            2,
            "every tick that cannot read the file counts"
        );
        // Unchanged calls nothing and counts nothing.
        let _ = watch.tick(ok(LIST_A), &book).await;
        let unchanged = watch.tick(ok(LIST_A), &book).await;
        assert_eq!(unchanged.label(), None);
    }

    #[test]
    fn the_file_is_read_whole_up_to_the_cap_and_refused_past_it_or_when_not_text() {
        let dir = std::env::temp_dir().join(format!("ob-price-book-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list = dir.join("list.yaml");
        std::fs::write(&list, LIST_A).unwrap();
        assert_eq!(read(&list).unwrap(), LIST_A);
        let at_cap = dir.join("at-cap.yaml");
        std::fs::write(
            &at_cap,
            "#".repeat(usize::try_from(MAX_PRICE_BOOK_BYTES).unwrap()),
        )
        .unwrap();
        assert_eq!(
            read(&at_cap).unwrap().len(),
            usize::try_from(MAX_PRICE_BOOK_BYTES).unwrap()
        );
        let big = dir.join("big.yaml");
        std::fs::write(
            &big,
            "#".repeat(usize::try_from(MAX_PRICE_BOOK_BYTES).unwrap() + 1),
        )
        .unwrap();
        assert_eq!(read(&big), Err(Unreadable::TooLarge));
        let binary = dir.join("binary.yaml");
        std::fs::write(&binary, [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(read(&binary), Err(Unreadable::NotUtf8));
        assert_eq!(read(&dir.join("nothing.yaml")), Err(Unreadable::Missing));
        assert_eq!(read(&dir), Err(Unreadable::Failed), "a directory");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
