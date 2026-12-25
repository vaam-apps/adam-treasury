//! Budgets: one owner pays for what several members spend on one thing, up to an amount a month (ADR 0020).
//!
//! The rules are PostgreSQL's (`ob_set_budget`, `ob_budget_allowed`, `ob_budget_usage`; agent guide, rule 12). A usage
//! event names its budget ([`UsageEvent::budget`](crate::UsageEvent::budget),
//! [`RawEvent::budget`](crate::RawEvent::budget)) and is debited from its owner like any other.

use std::future::Future;

use crate::amount::Amount;
use crate::id::{BudgetId, BudgetReference, CurrencyCode, MemberId, OwnerId};
use crate::refusal::LedgerError;
use crate::store::{AllowedPolicy, LedgerStore, NotAllowed};
use crate::time::{Timestamp, UtcMonth};

/// A budget's terms at one revision.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Budget {
    /// The caller-given id.
    pub id: BudgetId,
    /// Who pays. A higher revision may name another owner.
    pub owner: OwnerId,
    /// The currency of the caps, and of the accounts its usage draws.
    pub currency: CurrencyCode,
    /// Grows with each change; the highest wins. The store refuses one below 1.
    pub revision: i64,
    /// The cap a UTC month for everybody together. Zero ends the budget.
    pub cap: Amount,
    /// The cap a UTC month for each member, if there is one.
    pub member_cap: Option<Amount>,
    /// What the owner's consent is proved with.
    pub reference: BudgetReference,
}

/// Which budget a caller asks about, as it believes the ledger has it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BudgetQuestion {
    /// The budget.
    pub id: BudgetId,
    /// Who pays.
    pub owner: OwnerId,
    /// Its currency.
    pub currency: CurrencyCode,
    /// The revision the caller knows.
    pub revision: i64,
    /// The reference the caller knows.
    pub reference: BudgetReference,
    /// Who wants to spend.
    pub member: MemberId,
}

/// Why [`BudgetAllowed`] says no, in the order the checks run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BudgetRefused {
    /// The ledger has no such budget, or an older revision of it: set it, and ask again.
    Unset,
    /// The ledger holds a higher revision, or this one with another owner, currency or reference.
    Superseded,
    /// The owner has no account in the currency.
    UnknownAccount,
    /// The budget's usage this month reached its cap, or its cap is zero.
    Cap,
    /// The member's part of it reached the cap for each member.
    MemberCap,
    /// One of the owner's own checks refused ([`LedgerStore::allowed`]).
    Owner(NotAllowed),
}

impl BudgetRefused {
    /// The reason's stable name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unset => "budget_unset",
            Self::Superseded => "budget_superseded",
            Self::UnknownAccount => "unknown_account",
            Self::Cap => "budget_cap",
            Self::MemberCap => "budget_member_cap",
            Self::Owner(check) => check.as_str(),
        }
    }

    /// The reason of a stable name.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Unset,
            Self::Superseded,
            Self::UnknownAccount,
            Self::Cap,
            Self::MemberCap,
            Self::Owner(NotAllowed::DebtLimit),
            Self::Owner(NotAllowed::Balance),
            Self::Owner(NotAllowed::MemberCap),
        ]
        .into_iter()
        .find(|reason| reason.as_str() == name)
    }
}

/// May the member spend on the budget now, and what was spent this month.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BudgetAllowed {
    /// Why not, or `None` when allowed.
    pub refused: Option<BudgetRefused>,
    /// The budget's applied usage in the UTC month, debited from the owner asked about.
    pub spent: Amount,
    /// Its cap; `None` for a budget the caller does not know the terms of.
    pub cap: Option<Amount>,
    /// The member's part of `spent`.
    pub member_spent: Amount,
    /// The cap for each member, if there is one.
    pub member_cap: Option<Amount>,
}

/// The budgets of a ledger (ADR 0020).
pub trait BudgetLedger: LedgerStore {
    /// Sets a budget, once per revision. `Ok(true)` for a replay of the revision kept with the same terms. A lower
    /// revision, or the same one with other terms, is refused
    /// ([`Rule::BudgetRevision`](crate::Rule::BudgetRevision)).
    fn set_budget(&self, budget: &Budget)
    -> impl Future<Output = Result<bool, LedgerError>> + Send;

    /// Whether the member may spend on the budget at `at`: the budget's checks, then the owner's own.
    fn budget_allowed(
        &self,
        question: &BudgetQuestion,
        at: Timestamp,
        policy: AllowedPolicy,
    ) -> impl Future<Output = Result<BudgetAllowed, LedgerError>> + Send;

    /// What each member spent on the budget in `month`, debited from `owner`, most first.
    fn budget_usage(
        &self,
        budget: &BudgetId,
        owner: &OwnerId,
        currency: &CurrencyCode,
        month: UtcMonth,
    ) -> impl Future<Output = Result<Vec<(MemberId, Amount)>, LedgerError>> + Send;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_reads_back_from_its_name() {
        for name in [
            "budget_unset",
            "budget_superseded",
            "unknown_account",
            "budget_cap",
            "budget_member_cap",
            "debt_limit",
            "balance",
            "member_cap",
        ] {
            assert_eq!(
                BudgetRefused::parse(name).map(BudgetRefused::as_str),
                Some(name)
            );
        }
        assert_eq!(BudgetRefused::parse("other"), None);
    }
}
