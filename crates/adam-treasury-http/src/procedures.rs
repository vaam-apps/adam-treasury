//! The procedure bodies of `schema/treasury.cstack`.
//!
//! The generated router has authenticated the caller, checked the procedure's `@allow` and validated the
//! arguments before a body runs. A read forwards to its `query` block, which checks its own `@allow` again and runs
//! the SQL. A write calls the ledger's PostgreSQL function through [`PgLedger`] (agent guide, rule 12), or the
//! payment provider and then the ledger (ADR 0003); no rule of the ledger is written here.

use std::sync::Arc;

use adam_treasury_core::{
    AccountId, AccountLabel, AllowedPolicy, Amount, Budget, BudgetId, BudgetLedger,
    BudgetReference, CreditId, CreditSource, CreditTarget, Credited, CurrencyCode, CurrencyNumber,
    IdempotencyKey, LabelNumber, LedgerConfig, MemberId, NewAccount, OwnerId, PaymentProvider,
    PaymentRequest, PaymentTarget, PriceBook, Resolution, ReturnUrls, Settled, TopUp, TopUpLedger,
    settle_payment, settle_refund,
};
use adam_treasury_core::{LedgerError, Refusal, Rule};
use cratestack::{BigInt, CratestackContext, CratestackError};

use crate::errors::{invalid, ledger, payment, settle};
use crate::generated::cratestack_schema::{
    AccountOpened, BudgetSet, Cratestack, CreditBooked, Done, MismatchField, MismatchedTopUp,
    MismatchedTopUpPage, OperatorCreditSource, PriceListLoaded, Settlement, TopUpResolution,
    TopUpResolved, TopUpStarted, procedures, queries,
};
use crate::intake;
use crate::time::{date_time, timestamp};

/// Counts a `getAllowed` or `getBudgetAllowed` verdict by the check that decided it and the mode (the deployer's comparison) that check
/// ran under. `refused` is the ledger's own word (`debt_limit`, `balance`, `member_cap`, `budget_cap`,
/// `budget_member_cap`); anything else is `other`, so no value of the database becomes a label. An allowed answer has no deciding check: `none`.
fn verdict(allowed: bool, refused: Option<&str>, policy: AllowedPolicy) {
    let (check, mode) = match (allowed, refused) {
        (true, _) => ("none", "none"),
        (false, Some("debt_limit")) => ("debt_limit", policy.debt_limit.as_str()),
        (false, Some("balance")) => ("balance", policy.balance.as_str()),
        (false, Some("member_cap")) => ("member_cap", policy.member_cap.as_str()),
        (false, Some("budget_cap")) => ("budget_cap", policy.budget_cap.as_str()),
        (false, Some("budget_member_cap")) => ("budget_member_cap", policy.budget_cap.as_str()),
        (false, _) => ("other", "none"),
    };
    adam_treasury_metrics::global().add(
        adam_treasury_metrics::Counter::AllowedChecks,
        &[
            ("check", check),
            ("mode", mode),
            ("verdict", if allowed { "allowed" } else { "refused" }),
        ],
        1,
    );
}

/// How many open mismatches `listMismatchedTopUps` answers when the caller gives no `limit` (ADR 0019).
const MISMATCH_PAGE: i64 = 50;

/// What the procedures call: the ledger (in the service, [`PgLedger`](adam_treasury_pg::PgLedger)), and the
/// payment provider when one is configured; and the deployer's policy for `getAllowed`.
pub struct Services<L, P> {
    /// The ledger.
    pub ledger: L,
    /// The payment provider, or `None`: top-ups and reconciliation then answer `503`.
    pub provider: Option<P>,
    /// How `getAllowed` compares its numbers (the service's configuration file). A caller cannot choose it.
    pub allowed: AllowedPolicy,
    /// The currencies and labels the deployer named (the service's configuration file): the API speaks their ISO
    /// codes and names, the database holds their numbers, and the procedures that read through SQL map between the
    /// two here (ADR 0013).
    pub config: LedgerConfig,
}

impl<L, P> Services<L, P> {
    /// A currency code as the text of its number, for a query; `"0"`, which no currency has, for a code the
    /// configuration does not list or that is no code, so the query finds nothing, as it always did for an unknown
    /// currency.
    fn currency_text(&self, code: &str) -> String {
        CurrencyCode::new(code)
            .ok()
            .and_then(|code| self.config.currency_number(&code))
            .map_or(0, |number| number.get())
            .to_string()
    }

    /// What the SQL reads take as their `config` argument.
    fn config_json(&self) -> String {
        self.config.to_json()
    }

    /// The ISO code of a currency given as the text of its number.
    fn currency_name(&self, number: &str) -> Result<String, CratestackError> {
        number
            .parse::<i16>()
            .ok()
            .and_then(CurrencyNumber::from_smallint)
            .and_then(|number| self.config.currency_code(number))
            .map(|code| code.as_str().to_owned())
            .ok_or_else(|| {
                crate::errors::of_class(
                    adam_treasury_core::ErrorClass::Internal,
                    "a currency number the configuration does not list".to_owned(),
                )
            })
    }

    /// The name of a label given as the text of its number.
    fn label_name(&self, number: &str) -> Result<String, CratestackError> {
        number
            .parse::<i16>()
            .ok()
            .and_then(LabelNumber::from_smallint)
            .and_then(|number| self.config.label_name(number))
            .map(|name| name.as_str().to_owned())
            .ok_or_else(|| {
                crate::errors::of_class(
                    adam_treasury_core::ErrorClass::Internal,
                    "a label number the configuration does not list".to_owned(),
                )
            })
    }
}

/// The procedure registry.
pub struct Procedures<L, P>(pub Arc<Services<L, P>>);

impl<L, P> Clone for Procedures<L, P> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

fn owner(value: &str) -> Result<OwnerId, CratestackError> {
    OwnerId::new(value).map_err(|e| invalid("owner", &e))
}

fn currency(value: &str) -> Result<CurrencyCode, CratestackError> {
    CurrencyCode::new(value).map_err(|e| invalid("currency", &e))
}

fn label(value: &str) -> Result<AccountLabel, CratestackError> {
    AccountLabel::new(value).map_err(|e| invalid("label", &e))
}

fn micros(value: BigInt, field: &str) -> Result<Amount, CratestackError> {
    Amount::from_micros(value.get()).map_err(|e| invalid(field, &e))
}

fn booked(credited: Credited) -> CreditBooked {
    CreditBooked {
        accountId: credited.account.into_string(),
        transaction: credited.transaction,
        replayed: credited.replayed,
        repaidMicros: BigInt::new(credited.repaid.micros()),
        debtAddedMicros: BigInt::new(credited.debt_added.micros()),
    }
}

pub(crate) fn settlement(settled: &Settled) -> Settlement {
    let credited = match settled {
        Settled::Credited(credited) | Settled::Reversed(credited) => Some(credited),
        _ => None,
    };
    Settlement {
        outcome: settled.as_str().to_owned(),
        accountId: credited.map(|c| c.account.as_str().to_owned()),
        transaction: credited.map(|c| c.transaction.clone()),
        replayed: credited.is_some_and(|c| c.replayed),
    }
}

impl<L, P> Procedures<L, P> {
    fn provider(&self) -> Result<&P, CratestackError> {
        self.0.provider.as_ref().ok_or_else(|| {
            CratestackError::Unavailable("no payment provider is configured".to_owned())
        })
    }
}

impl<L, P> procedures::ProcedureRegistry for Procedures<L, P>
where
    L: PriceBook + TopUpLedger + BudgetLedger + 'static,
    P: PaymentProvider + 'static,
{
    async fn get_balance(
        &self,
        db: &Cratestack,
        ctx: &CratestackContext,
        args: procedures::get_balance::Args,
        _authorized: procedures::get_balance::Authorized,
    ) -> Result<procedures::get_balance::Output, CratestackError> {
        let code = args.args.currency;
        let query = queries::balance_rows::Args {
            owner: args.args.owner,
            currency: self.0.currency_text(&code),
            config: self.0.config_json(),
        };
        let mut rows = db.queries().balance_rows(&query, ctx).await?;
        for row in &mut rows {
            row.label = self.0.label_name(&row.label)?;
            row.currency.clone_from(&code);
        }
        Ok(rows)
    }

    async fn get_allowed(
        &self,
        db: &Cratestack,
        ctx: &CratestackContext,
        args: procedures::get_allowed::Args,
        _authorized: procedures::get_allowed::Authorized,
    ) -> Result<procedures::get_allowed::Output, CratestackError> {
        let policy = self.0.allowed;
        let given = args.args.currency;
        let query = queries::allowed_row::Args {
            owner: args.args.owner,
            // The empty string: the ledger chooses the currency (ADR 0017).
            currency: given
                .as_deref()
                .map_or_else(String::new, |code| self.0.currency_text(code)),
            member: args.args.member,
            debtLimitMode: policy.debt_limit.as_str().to_owned(),
            balanceMode: policy.balance.as_str().to_owned(),
            memberCapMode: policy.member_cap.as_str().to_owned(),
            config: self.0.config_json(),
        };
        let mut row = db.queries().allowed_row(&query, ctx).await?;
        row.currency = match given {
            // As given, whether or not the configuration lists it, as the answer always was for a given currency.
            Some(code) => Some(code),
            // Chosen: the owner has an account, so the number is listed; with none, nothing was chosen.
            None => match row.currency.as_deref() {
                Some(number) => Some(self.0.currency_name(number)?),
                None => {
                    return Err(ledger(&LedgerError::Refused(Refusal::new(
                        Rule::UnknownAccount,
                    ))));
                }
            },
        };
        verdict(row.allowed, row.refused.as_deref(), policy);
        Ok(row)
    }

    async fn get_budget_allowed(
        &self,
        db: &Cratestack,
        ctx: &CratestackContext,
        args: procedures::get_budget_allowed::Args,
        _authorized: procedures::get_budget_allowed::Authorized,
    ) -> Result<procedures::get_budget_allowed::Output, CratestackError> {
        let policy = self.0.allowed;
        let args = args.args;
        let query = queries::budget_allowed_row::Args {
            budget: args.budget,
            owner: args.owner,
            currency: self.0.currency_text(&args.currency),
            revision: args.revision,
            reference: args.reference,
            member: args.member,
            debtLimitMode: policy.debt_limit.as_str().to_owned(),
            balanceMode: policy.balance.as_str().to_owned(),
            memberCapMode: policy.member_cap.as_str().to_owned(),
            budgetCapMode: policy.budget_cap.as_str().to_owned(),
        };
        let row = db.queries().budget_allowed_row(&query, ctx).await?;
        verdict(row.allowed, row.refused.as_deref(), policy);
        Ok(row)
    }

    async fn get_budget_usage(
        &self,
        db: &Cratestack,
        ctx: &CratestackContext,
        args: procedures::get_budget_usage::Args,
        _authorized: procedures::get_budget_usage::Authorized,
    ) -> Result<procedures::get_budget_usage::Output, CratestackError> {
        let args = queries::budget_usage_rows::Args {
            budget: args.args.budget,
            owner: args.args.owner,
            currency: self.0.currency_text(&args.args.currency),
            year: args.args.year,
            month: args.args.month,
        };
        db.queries().budget_usage_rows(&args, ctx).await
    }

    async fn list_credits(
        &self,
        db: &Cratestack,
        ctx: &CratestackContext,
        args: procedures::list_credits::Args,
        _authorized: procedures::list_credits::Authorized,
    ) -> Result<procedures::list_credits::Output, CratestackError> {
        let args = queries::credit_rows::Args {
            owner: args.args.owner,
            currency: self.0.currency_text(&args.args.currency),
        };
        let mut rows = db.queries().credit_rows(&args, ctx).await?;
        for row in &mut rows {
            row.label = self.0.label_name(&row.label)?;
        }
        Ok(rows)
    }

    async fn get_statement(
        &self,
        db: &Cratestack,
        ctx: &CratestackContext,
        args: procedures::get_statement::Args,
        _authorized: procedures::get_statement::Authorized,
    ) -> Result<procedures::get_statement::Output, CratestackError> {
        let args = queries::statement_lines::Args {
            owner: args.args.owner,
            currency: self.0.currency_text(&args.args.currency),
            year: args.args.year,
            month: args.args.month,
        };
        db.queries().statement_lines(&args, ctx).await
    }

    async fn get_usage_series(
        &self,
        db: &Cratestack,
        ctx: &CratestackContext,
        args: procedures::get_usage_series::Args,
        _authorized: procedures::get_usage_series::Authorized,
    ) -> Result<procedures::get_usage_series::Output, CratestackError> {
        let args = queries::usage_days::Args {
            owner: args.args.owner,
            currency: self.0.currency_text(&args.args.currency),
            fromTime: args.args.fromTime,
            toTime: args.args.toTime,
        };
        db.queries().usage_days(&args, ctx).await
    }

    async fn list_mismatched_top_ups(
        &self,
        db: &Cratestack,
        ctx: &CratestackContext,
        args: procedures::list_mismatched_top_ups::Args,
        _authorized: procedures::list_mismatched_top_ups::Authorized,
    ) -> Result<procedures::list_mismatched_top_ups::Output, CratestackError> {
        let args = args.args;
        let limit = args.limit.unwrap_or(MISMATCH_PAGE);
        // The cursor is the `o_cursor` of a row this procedure answered: microseconds, a colon, a payment id.
        let (after_micros, after_payment) = match args.after.as_deref() {
            None => (String::new(), String::new()),
            Some(cursor) => {
                let bad = || {
                    crate::errors::of_class(
                        adam_treasury_core::ErrorClass::Invalid,
                        "after: not a cursor this procedure answered".to_owned(),
                    )
                };
                let (micros, payment) = cursor.split_once(':').ok_or_else(bad)?;
                micros.parse::<i64>().map_err(|_| bad())?;
                CreditId::new(payment).map_err(|_| bad())?;
                (micros.to_owned(), payment.to_owned())
            }
        };
        let time = |at: Option<&cratestack::chrono::DateTime<cratestack::chrono::Utc>>,
                    field: &str| match at {
            None => Ok(String::new()),
            Some(at) => timestamp(at, field).map(|t| t.to_rfc3339_micros()),
        };
        let query = queries::mismatched_top_up_rows::Args {
            field: args.field.map_or_else(String::new, |field| {
                match field {
                    MismatchField::owner => "owner",
                    MismatchField::label => "label",
                    MismatchField::currency => "currency",
                    MismatchField::amount => "amount",
                    MismatchField::unrecorded => "unrecorded",
                }
                .to_owned()
            }),
            owner: match args.owner {
                None => String::new(),
                Some(owner) => OwnerId::new(owner.as_str())
                    .map_err(|e| invalid("owner", &e))?
                    .as_str()
                    .to_owned(),
            },
            fromTime: time(args.fromTime.as_ref(), "fromTime")?,
            toTime: time(args.toTime.as_ref(), "toTime")?,
            afterMicros: after_micros,
            afterPayment: after_payment,
            // One more than a page: whether it comes back says whether a next page exists.
            limit: limit + 1,
        };
        let mut rows = db.queries().mismatched_top_up_rows(&query, ctx).await?;
        let page = usize::try_from(limit).unwrap_or(usize::MAX);
        let next = if rows.len() > page {
            rows.truncate(page);
            rows.last().map(|row| row.cursor.clone())
        } else {
            None
        };
        let items = rows
            .into_iter()
            .map(|row| {
                Ok(MismatchedTopUp {
                    currency: self.0.currency_name(&row.currency)?,
                    label: self.0.label_name(&row.label)?,
                    payment: row.payment,
                    owner: row.owner,
                    amountMicros: row.amountMicros,
                    field: row.field,
                    recorded: row.recorded,
                    createdAt: row.createdAt,
                    lastReadAt: row.lastReadAt,
                })
            })
            .collect::<Result<Vec<_>, CratestackError>>()?;
        Ok(MismatchedTopUpPage { items, next })
    }

    async fn open_account(
        &self,
        _db: &Cratestack,
        _ctx: &CratestackContext,
        args: procedures::open_account::Args,
        _authorized: procedures::open_account::Authorized,
    ) -> Result<procedures::open_account::Output, CratestackError> {
        let args = args.args;
        let account = NewAccount {
            id: AccountId::new(args.accountId.as_str()).map_err(|e| invalid("accountId", &e))?,
            owner: owner(&args.owner)?,
            currency: currency(&args.currency)?,
            label: label(&args.label)?,
        };
        let opened = self
            .0
            .ledger
            .open_account(&account)
            .await
            .map_err(|e| ledger(&e))?;
        Ok(AccountOpened {
            accountId: account.id.into_string(),
            replayed: opened.replayed,
        })
    }

    async fn grant_credit(
        &self,
        _db: &Cratestack,
        _ctx: &CratestackContext,
        args: procedures::grant_credit::Args,
        _authorized: procedures::grant_credit::Authorized,
    ) -> Result<procedures::grant_credit::Output, CratestackError> {
        let args = args.args;
        // A payment credit is not on offer here: it comes only from the payment provider (ADR 0003).
        let source = match args.source {
            OperatorCreditSource::promotion => CreditSource::Promotion,
            OperatorCreditSource::adjustment => CreditSource::Adjustment,
        };
        let credit = adam_treasury_core::Credit {
            source,
            id: CreditId::new(args.creditId.as_str()).map_err(|e| invalid("creditId", &e))?,
            to: CreditTarget::Label {
                owner: owner(&args.owner)?,
                currency: currency(&args.currency)?,
                label: label(&args.label)?,
            },
            amount: micros(args.amountMicros, "amountMicros")?,
            expires_at: args
                .expiresAt
                .as_ref()
                .map(|at| timestamp(at, "expiresAt"))
                .transpose()?,
        };
        let credited = self
            .0
            .ledger
            .credit(&credit)
            .await
            .map_err(|e| ledger(&e))?;
        Ok(booked(credited))
    }

    async fn record_usage(
        &self,
        _db: &Cratestack,
        _ctx: &CratestackContext,
        args: procedures::record_usage::Args,
        _authorized: procedures::record_usage::Authorized,
    ) -> Result<procedures::record_usage::Output, CratestackError> {
        let events = intake::events(&args.args)?;
        let report = self
            .0
            .ledger
            .intake(&events)
            .await
            .map_err(|e| ledger(&e))?;
        Ok(intake::answer(&report))
    }

    async fn record_raw_usage(
        &self,
        _db: &Cratestack,
        _ctx: &CratestackContext,
        args: procedures::record_raw_usage::Args,
        _authorized: procedures::record_raw_usage::Authorized,
    ) -> Result<procedures::record_raw_usage::Output, CratestackError> {
        let events = intake::raw_events(&args.args)?;
        let report = self
            .0
            .ledger
            .intake_raw(&events)
            .await
            .map_err(|e| ledger(&e))?;
        Ok(intake::answer(&report))
    }

    async fn set_debt_limit(
        &self,
        _db: &Cratestack,
        _ctx: &CratestackContext,
        args: procedures::set_debt_limit::Args,
        _authorized: procedures::set_debt_limit::Authorized,
    ) -> Result<procedures::set_debt_limit::Output, CratestackError> {
        let args = args.args;
        let limit = args
            .limitMicros
            .map(|m| micros(m, "limitMicros"))
            .transpose()?;
        self.0
            .ledger
            .set_debt_limit(&owner(&args.owner)?, &currency(&args.currency)?, limit)
            .await
            .map_err(|e| ledger(&e))?;
        Ok(Done { done: true })
    }

    async fn set_member_cap(
        &self,
        _db: &Cratestack,
        _ctx: &CratestackContext,
        args: procedures::set_member_cap::Args,
        _authorized: procedures::set_member_cap::Authorized,
    ) -> Result<procedures::set_member_cap::Output, CratestackError> {
        let args = args.args;
        let member = MemberId::new(args.member.as_str()).map_err(|e| invalid("member", &e))?;
        let cap = args.capMicros.map(|m| micros(m, "capMicros")).transpose()?;
        self.0
            .ledger
            .set_member_cap(
                &owner(&args.owner)?,
                &currency(&args.currency)?,
                &member,
                cap,
            )
            .await
            .map_err(|e| ledger(&e))?;
        Ok(Done { done: true })
    }

    async fn set_budget(
        &self,
        _db: &Cratestack,
        _ctx: &CratestackContext,
        args: procedures::set_budget::Args,
        _authorized: procedures::set_budget::Authorized,
    ) -> Result<procedures::set_budget::Output, CratestackError> {
        let args = args.args;
        let budget = Budget {
            id: BudgetId::new(args.budget.as_str()).map_err(|e| invalid("budget", &e))?,
            owner: owner(&args.owner)?,
            currency: currency(&args.currency)?,
            revision: args.revision.get(),
            cap: micros(args.capMicros, "capMicros")?,
            member_cap: args
                .memberCapMicros
                .map(|cap| micros(cap, "memberCapMicros"))
                .transpose()?,
            reference: BudgetReference::new(args.reference.as_str())
                .map_err(|e| invalid("reference", &e))?,
        };
        if budget.revision < 1 {
            return Err(CratestackError::Validation(
                "revision: at least 1".to_owned(),
            ));
        }
        let replayed = self
            .0
            .ledger
            .set_budget(&budget)
            .await
            .map_err(|e| ledger(&e))?;
        Ok(BudgetSet { replayed })
    }

    async fn load_price_list(
        &self,
        _db: &Cratestack,
        _ctx: &CratestackContext,
        args: procedures::load_price_list::Args,
        _authorized: procedures::load_price_list::Authorized,
    ) -> Result<procedures::load_price_list::Output, CratestackError> {
        let loaded = self
            .0
            .ledger
            .load_price_list(&args.args.yaml)
            .await
            .map_err(|e| ledger(&e))?;
        Ok(PriceListLoaded {
            version: loaded.version.as_str().to_owned(),
            effectiveFrom: date_time(loaded.effective_from).ok_or_else(|| {
                CratestackError::Internal("a version's time is out of range".to_owned())
            })?,
            contentHash: loaded.content_hash,
            replayed: loaded.replayed,
        })
    }

    async fn start_top_up(
        &self,
        _db: &Cratestack,
        _ctx: &CratestackContext,
        args: procedures::start_top_up::Args,
        _authorized: procedures::start_top_up::Authorized,
    ) -> Result<procedures::start_top_up::Output, CratestackError> {
        let provider = self.provider()?;
        let args = args.args;
        let request = PaymentRequest {
            idempotency_key: IdempotencyKey::new(args.key.as_str()).ok_or_else(|| {
                CratestackError::Validation(
                    "key: it holds a character a key does not allow".to_owned(),
                )
            })?,
            to: PaymentTarget {
                owner: owner(&args.owner)?,
                label: label(&args.label)?,
            },
            currency: currency(&args.currency)?,
            amount: micros(args.amountMicros, "amountMicros")?,
            return_to: ReturnUrls {
                success: args.successUrl,
                cancel: args.cancelUrl,
            },
        };
        // The account is checked before the provider is asked, so a typo in the owner or the label leaves no payment
        // intent at the provider. The record below checks it again (in SQL, in the commit that records it).
        let at = self.0.ledger.now().await.map_err(|e| ledger(&e))?;
        let balance = self
            .0
            .ledger
            .balance(&request.to.owner, &request.currency, at)
            .await
            .map_err(|e| ledger(&e))?;
        if !balance.accounts.iter().any(|a| a.label == request.to.label) {
            return Err(ledger(&LedgerError::Refused(Refusal::new(
                Rule::UnknownAccount,
            ))));
        }
        let created = provider
            .create_payment(&request)
            .await
            .map_err(|e| payment(&e))?;
        // Recorded before the payer is sent away (ADR 0003, amended 2026-11-28): what the provider reports back is
        // compared with it. A retry with the same key gets the same payment and records it as a replay. If recording
        // fails the payer is not sent: the caller retries, and the payment is the same one.
        self.0
            .ledger
            .record_top_up(&TopUp {
                payment: created.payment.clone(),
                key: request.idempotency_key.clone(),
                to: request.to.clone(),
                currency: request.currency.clone(),
                amount: request.amount,
            })
            .await
            .map_err(|e| ledger(&e))?;
        Ok(TopUpStarted {
            payment: created.payment.into_string(),
            status: created.status.as_str().to_owned(),
            checkoutId: created.checkout.id,
            checkoutUrl: created.checkout.url,
        })
    }

    async fn reconcile_payment(
        &self,
        _db: &Cratestack,
        _ctx: &CratestackContext,
        args: procedures::reconcile_payment::Args,
        _authorized: procedures::reconcile_payment::Authorized,
    ) -> Result<procedures::reconcile_payment::Output, CratestackError> {
        let provider = self.provider()?;
        let id = CreditId::new(args.args.id.as_str()).map_err(|e| invalid("id", &e))?;
        let settled = settle_payment(&self.0.ledger, provider, &id)
            .await
            .map_err(|e| settle(&e))?;
        Ok(settlement(&settled))
    }

    async fn resolve_top_up(
        &self,
        _db: &Cratestack,
        ctx: &CratestackContext,
        args: procedures::resolve_top_up::Args,
        _authorized: procedures::resolve_top_up::Authorized,
    ) -> Result<procedures::resolve_top_up::Output, CratestackError> {
        let payment =
            CreditId::new(args.args.payment.as_str()).map_err(|e| invalid("payment", &e))?;
        let resolution = match args.args.outcome {
            TopUpResolution::credit_recorded => Resolution::CreditRecorded,
            TopUpResolution::dismiss => Resolution::Dismiss,
        };
        // Who decided is the caller's verified subject; a token without one cannot resolve.
        let Some(subject) = ctx.subject() else {
            return Err(crate::errors::of_class(
                adam_treasury_core::ErrorClass::Invalid,
                "subject: the token carries no subject to record".to_owned(),
            ));
        };
        let by = OwnerId::new(subject.as_ref()).map_err(|e| invalid("subject", &e))?;
        // Crediting the recorded terms books money: only for a payment the provider reports succeeded. A payer who
        // altered the terms and never paid leaves a mismatch an operator may dismiss, never credit.
        if resolution == Resolution::CreditRecorded {
            let view = self
                .provider()?
                .read_payment(&payment)
                .await
                .map_err(|e| crate::errors::payment(&e))?;
            if view.status != adam_treasury_core::PaymentStatus::Succeeded {
                return Err(crate::errors::of_class(
                    adam_treasury_core::ErrorClass::Conflict,
                    "payment: the provider does not report it succeeded; it can only be dismissed"
                        .to_owned(),
                ));
            }
        }
        let resolved = self
            .0
            .ledger
            .resolve_top_up(&payment, resolution, &by)
            .await
            .map_err(|e| ledger(&e))?;
        Ok(TopUpResolved {
            outcome: resolved.resolution.as_str().to_owned(),
            field: resolved.field.as_str().to_owned(),
            accountId: resolved
                .credited
                .as_ref()
                .map(|c| c.account.as_str().to_owned()),
            transaction: resolved.credited.as_ref().map(|c| c.transaction.clone()),
            replayed: resolved.replayed,
        })
    }

    async fn reconcile_refund(
        &self,
        _db: &Cratestack,
        _ctx: &CratestackContext,
        args: procedures::reconcile_refund::Args,
        _authorized: procedures::reconcile_refund::Authorized,
    ) -> Result<procedures::reconcile_refund::Output, CratestackError> {
        let provider = self.provider()?;
        let id = CreditId::new(args.args.id.as_str()).map_err(|e| invalid("id", &e))?;
        let settled = settle_refund(&self.0.ledger, provider, &id)
            .await
            .map_err(|e| settle(&e))?;
        Ok(settlement(&settled))
    }
}
