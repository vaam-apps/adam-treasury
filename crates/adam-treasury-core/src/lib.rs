//! Pure types and rules of adam-treasury.
//!
//! This crate does no I/O and has no async runtime. It holds the vocabulary of
//! [ADR 0001](https://github.com/vaam-apps/adam-treasury/blob/main/docs/architecture/09-architecture-decisions.md) and
//! [ADR 0002](https://github.com/vaam-apps/adam-treasury/blob/main/docs/architecture/09-architecture-decisions.md)
//! that every other crate shares:
//!
//! - ids: [`EventId`], [`AccountId`], [`OwnerId`], [`MemberId`], [`CreditId`], and the operator's names
//!   [`CurrencyCode`] and [`AccountLabel`];
//! - [`Amount`], money as an integer number of micro-units, and [`Timestamp`], [`UtcDay`] and [`UtcMonth`];
//! - the configuration, which comes from the deployer's file and no API call: [`LedgerConfig`] with its
//!   [`CurrencyEntry`] and [`LabelEntry`] (a currency or a label is a number in the database, ADR 0013), [`LotOrder`],
//!   [`Window`], [`CreditSource`], [`LotKind`];
//! - [`UsageEvent`], [`Credit`], [`Reversal`] and what the ledger answers for them;
//! - [`EventOutcome`] and [`RefusalReason`], what a drain decided about an event;
//! - the storage port, [`LedgerStore`], with [`LedgerError`] and its [`Refusal`]s, and [`AllowedPolicy`] and
//!   [`RefuseWhen`], the deployer's choice of how [`LedgerStore::allowed`] compares;
//! - the partition retention port, [`PartitionRetention`], with [`RetentionMargin`] and [`RetentionReport`]: how long
//!   after the window a usage partition is dropped (ADR 0001, point 10, amended 2026-11-28);
//! - the payment provider port, [`PaymentProvider`] (ADR 0003), with [`PaymentError`], and [`settle_payment`] and
//!   [`settle_refund`], which book what a provider, read back, says succeeded;
//! - top-ups (ADR 0003, amended 2026-11-28): [`TopUp`] and its port [`TopUpLedger`], [`MismatchField`],
//!   [`UnrecordedTopUps`], and [`reconcile_pending`], which reads the pending ones back;
//! - budgets (ADR 0020): [`Budget`] and its port [`BudgetLedger`], what one owner pays for several members, with a cap a
//!   month;
//! - the price book (ADR 0004): [`RawEvent`], [`Quantity`], [`Dimensions`], [`MeterId`], [`Rated`], [`Loaded`],
//!   and its port, [`PriceBook`];
//! - [`Error`], [`ErrorClass`] and [`Classify`], errors that tell a caller what to do.
//!
//! The ledger's rules are not here. They are PostgreSQL's, written once in `adam-treasury-pg`'s migrations (agent
//! guide, rule 12); this crate names what goes in and out of them.

mod amount;
mod budget;
mod config;
mod error;
mod id;
mod outcome;
mod payment;
mod price;
mod refusal;
mod retention;
mod settle;
mod store;
mod time;
mod top_up;
mod usage;

pub use amount::Amount;
pub use budget::{Budget, BudgetAllowed, BudgetLedger, BudgetQuestion, BudgetRefused};
pub use config::{
    ConfigError, CreditSource, CurrencyEntry, CurrencyNumber, LabelEntry, LabelNumber,
    LedgerConfig, LotKind, LotOrder, MAX_EXPONENT, MAX_NUMBER, ReversalKind, Window, WithinKind,
};
pub use error::{Classify, Error, ErrorClass, IdKind, IdProblem};
pub use id::{
    AccountId, AccountLabel, BudgetId, BudgetReference, CreditId, CurrencyCode, DimensionKey,
    DimensionValue, EventId, MAX_CURRENCY_LEN, MAX_ID_LEN, MAX_LABEL_LEN, MAX_NAME_LEN,
    MAX_OWNER_LEN, MemberId, MeterId, OwnerId,
};
pub use outcome::{EventOutcome, RefusalReason};
pub use payment::{
    Checkout, CreatedPayment, IdempotencyKey, MAX_IDEMPOTENCY_KEY_LEN, PaymentError,
    PaymentProvider, PaymentRefusal, PaymentRequest, PaymentStatus, PaymentTarget, PaymentView,
    RefundStatus, RefundView, ReturnUrls, WebhookHeaders, WebhookHint,
};
pub use price::{
    Dimensions, Loaded, PriceBook, PriceVersionId, PriceVersionView, Quantity, Rated, RawEvent,
};
pub use refusal::{LedgerError, ListPosition, NAMED_IN_MESSAGE, Refusal, Rule};
pub use retention::{PartitionRetention, RetentionMargin, RetentionReport};
pub use settle::{SettleError, Settled, settle_hint, settle_payment, settle_refund};
pub use store::{
    AccountBalance, Allowed, AllowedPolicy, Balance, Credit, CreditTarget, Credited, Decided,
    DrainReport, LedgerStore, LotView, NewAccount, NotAllowed, Opened, OutcomeView, RefuseWhen,
    Reversal,
};
pub use time::{Timestamp, UtcDay, UtcMonth};
pub use top_up::{
    MismatchField, ReconcileReport, ReconcileSettings, Resolution, Resolved, TopUp, TopUpLedger,
    TopUpSettled, UnrecordedTopUps, reconcile_pending,
};
pub use usage::{Intake, IntakeReport, UsageEvent};
