//! What the operator configures: the currencies and their numbers, the account labels and their numbers and draw
//! order, the order lots are drawn in within an account, and the intake window (ADR 0001, point 8; ADR 0002; ADR 0013).
//!
//! These are data. The rules that use them (the draw, the window, the checks of a configuration) are written once,
//! in PostgreSQL (agent guide, rule 12).

use std::fmt;

use crate::error::{Classify, Error, ErrorClass};
use crate::id::{AccountLabel, CurrencyCode};

/// Where credit came from (ADR 0002). Closed on purpose: a new source must fail to compile wherever sources are
/// matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CreditSource {
    /// Money paid, keyed by the external payment id. The only source a refund or a chargeback can reverse.
    Payment,
    /// Promotional credit, keyed by a caller-given grant id, usually with an expiry.
    Promotion,
    /// An operator's correction, keyed by a caller-given id. Positive opens a lot; negative takes credit away.
    Adjustment,
}

impl CreditSource {
    /// Every source, in declaration order.
    pub const ALL: [Self; 3] = [Self::Payment, Self::Promotion, Self::Adjustment];

    /// The source's stable name, as the database stores it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Payment => "payment",
            Self::Promotion => "promotion",
            Self::Adjustment => "adjustment",
        }
    }

    /// The kind of lot a positive credit of this source opens.
    #[must_use]
    pub const fn lot_kind(self) -> LotKind {
        match self {
            Self::Payment => LotKind::Payment,
            Self::Promotion => LotKind::Promotion,
            Self::Adjustment => LotKind::Adjustment,
        }
    }

    /// The source of a stored name.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|source| source.as_str() == name)
    }
}

impl fmt::Display for CreditSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a payment is taken back. Both are capped, together, at the payment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReversalKind {
    /// The operator gave the money back.
    Refund,
    /// The payer's bank took it back.
    Chargeback,
}

impl ReversalKind {
    /// The kind's stable name, as the database stores it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Refund => "refund",
            Self::Chargeback => "chargeback",
        }
    }
}

/// A kind of lot: a parcel of credit in one account, drawn by the debit. Closed on purpose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LotKind {
    /// The month's allowance: granted once per account and UTC month, spendable during that month only.
    Allowance,
    /// Opened by a promotion credit.
    Promotion,
    /// Opened by a positive adjustment.
    Adjustment,
    /// Opened by a payment.
    Payment,
}

impl LotKind {
    /// Every kind, in declaration order.
    pub const ALL: [Self; 4] = [
        Self::Allowance,
        Self::Promotion,
        Self::Adjustment,
        Self::Payment,
    ];

    /// The kind's stable name, as the database stores it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allowance => "allowance",
            Self::Promotion => "promotion",
            Self::Adjustment => "adjustment",
            Self::Payment => "payment",
        }
    }

    /// The kind of a stored name.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == name)
    }
}

impl fmt::Display for LotKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The order lots of one kind are drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WithinKind {
    /// The lot that expires first is drawn first; a lot with no expiry comes after every lot with one. Ties: oldest
    /// first.
    SoonestExpiryFirst,
    /// The oldest lot is drawn first.
    OldestFirst,
}

/// The order the debit draws lots in within one account: each [`LotKind`] once, first drawn first. The store refuses
/// an order that leaves a kind out or names one twice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LotOrder(pub Vec<(LotKind, WithinKind)>);

impl Default for LotOrder {
    /// The example order, which the first migration also seeds: the allowance, then promotions by soonest expiry,
    /// then adjustments and payments oldest first.
    fn default() -> Self {
        Self(vec![
            (LotKind::Allowance, WithinKind::SoonestExpiryFirst),
            (LotKind::Promotion, WithinKind::SoonestExpiryFirst),
            (LotKind::Adjustment, WithinKind::OldestFirst),
            (LotKind::Payment, WithinKind::OldestFirst),
        ])
    }
}

/// The most a currency's exponent may be: a minor unit must be a whole number of micro-units (10^-6 of the major
/// unit), so no currency has more than six decimal places.
pub const MAX_EXPONENT: u8 = 6;

/// The largest number a currency or a label can have: the database holds it as a `smallint`.
pub const MAX_NUMBER: u16 = 32_767;

macro_rules! number {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u16);

        impl $name {
            /// The number `n`, from 1 to [`MAX_NUMBER`]. Zero is never assigned: the store sends it for a name the
            /// configuration does not list.
            ///
            /// # Errors
            ///
            /// [`ConfigError::NumberOutOfRange`] for zero or a number past [`MAX_NUMBER`].
            pub const fn new(n: u16) -> Result<Self, ConfigError> {
                if n == 0 || n > MAX_NUMBER {
                    Err(ConfigError::NumberOutOfRange)
                } else {
                    Ok(Self(n))
                }
            }

            /// The number.
            #[must_use]
            pub const fn get(self) -> u16 {
                self.0
            }

            /// The number as the database's `smallint`.
            #[must_use]
            pub const fn smallint(self) -> i16 {
                // At most `MAX_NUMBER`, which fits: `new` guarantees it.
                self.0 as i16
            }

            /// The number a `smallint` holds, or `None` for zero, a negative or anything `new` refuses.
            #[must_use]
            pub fn from_smallint(n: i16) -> Option<Self> {
                u16::try_from(n).ok().and_then(|n| Self::new(n).ok())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

number! {
    /// A currency's number: what the database stores for an ISO 4217 code. It never changes meaning and is never
    /// reused (ADR 0013).
    CurrencyNumber
}

number! {
    /// An account label's number: what the database stores for a label's name. It never changes meaning and is never
    /// reused (ADR 0013).
    LabelNumber
}

/// Why a configuration is refused. It names numbers and positions, never a value from the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum ConfigError {
    /// A number is zero or past [`MAX_NUMBER`].
    #[error("a number is from 1 to {MAX_NUMBER}")]
    NumberOutOfRange,
    /// No currency is configured.
    #[error("at least one currency is needed")]
    NoCurrency,
    /// No label is configured.
    #[error("at least one label is needed")]
    NoLabel,
    /// A currency number appears twice.
    #[error("currency number {0} appears twice")]
    CurrencyNumberTwice(CurrencyNumber),
    /// A currency code appears twice; the number is the second one's.
    #[error("the code of currency number {0} is also another currency's")]
    CurrencyCodeTwice(CurrencyNumber),
    /// An exponent is past [`MAX_EXPONENT`].
    #[error("the exponent of currency number {0} is from 0 to {MAX_EXPONENT}")]
    InvalidExponent(CurrencyNumber),
    /// A label number appears twice.
    #[error("label number {0} appears twice")]
    LabelNumberTwice(LabelNumber),
    /// A label name appears twice; the number is the second one's.
    #[error("the name of label number {0} is also another label's")]
    LabelNameTwice(LabelNumber),
    /// The lot order leaves a kind out or names one twice.
    #[error("the lot order names each of the four kinds once")]
    LotOrder,
}

impl Classify for ConfigError {
    fn class(&self) -> ErrorClass {
        ErrorClass::Invalid
    }
}

/// A currency the operator names: its number, its ISO 4217 code and its exponent (how many decimal places its minor
/// unit has: 2 for a euro cent, 0 for a currency with no minor unit).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrencyEntry {
    /// The number the database stores.
    pub number: CurrencyNumber,
    /// The ISO 4217 code the API speaks.
    pub code: CurrencyCode,
    /// The exponent, 0 to [`MAX_EXPONENT`].
    pub exponent: u8,
}

/// A label the operator names: its number and its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelEntry {
    /// The number the database stores.
    pub number: LabelNumber,
    /// The name the API speaks.
    pub name: AccountLabel,
}

/// The ledger's configuration (ADR 0002, amended; ADR 0013): the currencies and their numbers, the account labels
/// and their numbers in the order the debit draws an owner's accounts of one currency (the first label first), and
/// the order lots are drawn in within an account.
///
/// It comes from the deployer's configuration file, once, at start. No API call sets it. The database holds numbers
/// only; this is where a number means a code or a name. A number never changes meaning and is never reused, so the
/// file only ever adds entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerConfig {
    currencies: Vec<CurrencyEntry>,
    labels: Vec<LabelEntry>,
    lot_order: LotOrder,
}

impl LedgerConfig {
    /// A configuration. `labels` are in draw order.
    ///
    /// # Errors
    ///
    /// A [`ConfigError`] naming the first problem: no currency or no label, a number or a code or a name twice, an
    /// exponent past [`MAX_EXPONENT`], or a lot order that leaves a kind out or names one twice.
    pub fn new(
        currencies: Vec<CurrencyEntry>,
        labels: Vec<LabelEntry>,
        lot_order: LotOrder,
    ) -> Result<Self, ConfigError> {
        if currencies.is_empty() {
            return Err(ConfigError::NoCurrency);
        }
        if labels.is_empty() {
            return Err(ConfigError::NoLabel);
        }
        for (at, entry) in currencies.iter().enumerate() {
            let before = &currencies[..at];
            if before.iter().any(|e| e.number == entry.number) {
                return Err(ConfigError::CurrencyNumberTwice(entry.number));
            }
            if before.iter().any(|e| e.code == entry.code) {
                return Err(ConfigError::CurrencyCodeTwice(entry.number));
            }
            if entry.exponent > MAX_EXPONENT {
                return Err(ConfigError::InvalidExponent(entry.number));
            }
        }
        for (at, entry) in labels.iter().enumerate() {
            let before = &labels[..at];
            if before.iter().any(|e| e.number == entry.number) {
                return Err(ConfigError::LabelNumberTwice(entry.number));
            }
            if before.iter().any(|e| e.name == entry.name) {
                return Err(ConfigError::LabelNameTwice(entry.number));
            }
        }
        let mut kinds: Vec<LotKind> = lot_order.0.iter().map(|(kind, _)| *kind).collect();
        kinds.sort_unstable();
        kinds.dedup();
        if kinds.len() != LotKind::ALL.len() || lot_order.0.len() != LotKind::ALL.len() {
            return Err(ConfigError::LotOrder);
        }
        Ok(Self {
            currencies,
            labels,
            lot_order,
        })
    }

    /// The currencies, in the order the file lists them.
    #[must_use]
    pub fn currencies(&self) -> &[CurrencyEntry] {
        &self.currencies
    }

    /// The labels, first drawn first.
    #[must_use]
    pub fn labels(&self) -> &[LabelEntry] {
        &self.labels
    }

    /// The order of lots within an account.
    #[must_use]
    pub const fn lot_order(&self) -> &LotOrder {
        &self.lot_order
    }

    /// The configuration as one JSON document, the argument the ledger's SQL functions take (`p_config jsonb`; ADR 0013):
    /// the currency numbers and their codes, the currency numbers in the file's order (the order a spend with no
    /// currency tries them in, ADR 0017), the label numbers in draw order, and the lot kinds in draw order.
    ///
    /// ```json
    /// {"currencies":{"1":"EUR","2":"USD"},"currency_order":[1,2],"labels":[2,1],"lots":[{"kind":"allowance","soonest":true}]}
    /// ```
    ///
    /// Every piece is a number, a code of capital letters and digits, a lowercase kind or a boolean, so none needs
    /// escaping.
    #[must_use]
    pub fn to_json(&self) -> String {
        let currencies: Vec<String> = self
            .currencies
            .iter()
            .map(|e| format!("\"{}\":\"{}\"", e.number, e.code.as_str()))
            .collect();
        let order: Vec<String> = self
            .currencies
            .iter()
            .map(|e| e.number.to_string())
            .collect();
        let labels: Vec<String> = self.labels.iter().map(|e| e.number.to_string()).collect();
        let lots: Vec<String> = self
            .lot_order
            .0
            .iter()
            .map(|(kind, within)| {
                format!(
                    "{{\"kind\":\"{}\",\"soonest\":{}}}",
                    kind.as_str(),
                    *within == WithinKind::SoonestExpiryFirst
                )
            })
            .collect();
        format!(
            "{{\"currencies\":{{{}}},\"currency_order\":[{}],\"labels\":[{}],\"lots\":[{}]}}",
            currencies.join(","),
            order.join(","),
            labels.join(","),
            lots.join(",")
        )
    }

    /// The number of a currency code, or `None` when the configuration does not list it.
    #[must_use]
    pub fn currency_number(&self, code: &CurrencyCode) -> Option<CurrencyNumber> {
        self.currencies
            .iter()
            .find(|e| &e.code == code)
            .map(|e| e.number)
    }

    /// The code of a currency number, or `None` when the configuration does not list it.
    #[must_use]
    pub fn currency_code(&self, number: CurrencyNumber) -> Option<&CurrencyCode> {
        self.currencies
            .iter()
            .find(|e| e.number == number)
            .map(|e| &e.code)
    }

    /// The exponent of a currency code, or `None` when the configuration does not list it.
    #[must_use]
    pub fn exponent(&self, code: &CurrencyCode) -> Option<u8> {
        self.currencies
            .iter()
            .find(|e| &e.code == code)
            .map(|e| e.exponent)
    }

    /// The number of a label name, or `None` when the configuration does not list it.
    #[must_use]
    pub fn label_number(&self, name: &AccountLabel) -> Option<LabelNumber> {
        self.labels
            .iter()
            .find(|e| &e.name == name)
            .map(|e| e.number)
    }

    /// The name of a label number, or `None` when the configuration does not list it.
    #[must_use]
    pub fn label_name(&self, number: LabelNumber) -> Option<&AccountLabel> {
        self.labels
            .iter()
            .find(|e| e.number == number)
            .map(|e| &e.name)
    }
}

/// The intake window: an event is accepted only if it occurred no earlier than the start of the UTC day `days − 1`
/// days ago and no later than now plus `skew` (ADR 0001, point 8). It is also how long a day's partition is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Window {
    days: u16,
    skew_micros: i64,
}

impl Window {
    /// A window of `days` days and `skew_micros` microseconds of clock skew allowed ahead.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidWindow`] for zero days or a negative skew.
    pub const fn new(days: u16, skew_micros: i64) -> Result<Self, Error> {
        if days == 0 || skew_micros < 0 {
            Err(Error::InvalidWindow)
        } else {
            Ok(Self { days, skew_micros })
        }
    }

    /// The number of days.
    #[must_use]
    pub const fn days(self) -> u16 {
        self.days
    }

    /// The skew allowance, in microseconds.
    #[must_use]
    pub const fn skew_micros(self) -> i64 {
        self.skew_micros
    }
}

impl Default for Window {
    /// Seven days and five minutes (ADR 0001, point 8).
    fn default() -> Self {
        Self {
            days: 7,
            skew_micros: 5 * 60 * 1_000_000,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn names_are_stable() {
        let sources: Vec<_> = CreditSource::ALL.iter().map(|s| s.as_str()).collect();
        assert_eq!(sources, ["payment", "promotion", "adjustment"]);
        let kinds: Vec<_> = LotKind::ALL.iter().map(|k| k.as_str()).collect();
        assert_eq!(kinds, ["allowance", "promotion", "adjustment", "payment"]);
        for kind in LotKind::ALL {
            assert_eq!(LotKind::parse(kind.as_str()), Some(kind));
        }
        for source in CreditSource::ALL {
            assert_eq!(CreditSource::parse(source.as_str()), Some(source));
            assert_eq!(source.lot_kind().as_str(), source.as_str());
        }
        assert_eq!(ReversalKind::Refund.as_str(), "refund");
        assert_eq!(ReversalKind::Chargeback.as_str(), "chargeback");
    }

    #[test]
    fn the_default_lot_order_is_the_example_and_names_every_kind_once() {
        let kinds: Vec<_> = LotOrder::default().0.iter().map(|(k, _)| *k).collect();
        assert_eq!(kinds, LotKind::ALL);
    }

    fn eur() -> CurrencyEntry {
        CurrencyEntry {
            number: CurrencyNumber::new(1).unwrap(),
            code: CurrencyCode::new("EUR").unwrap(),
            exponent: 2,
        }
    }

    fn usd() -> CurrencyEntry {
        CurrencyEntry {
            number: CurrencyNumber::new(2).unwrap(),
            code: CurrencyCode::new("USD").unwrap(),
            exponent: 2,
        }
    }

    fn main_label() -> LabelEntry {
        LabelEntry {
            number: LabelNumber::new(1).unwrap(),
            name: AccountLabel::new("main").unwrap(),
        }
    }

    fn promo_label() -> LabelEntry {
        LabelEntry {
            number: LabelNumber::new(2).unwrap(),
            name: AccountLabel::new("promo").unwrap(),
        }
    }

    #[test]
    fn numbers_are_one_to_the_smallint_maximum() {
        assert_eq!(CurrencyNumber::new(0), Err(ConfigError::NumberOutOfRange));
        assert_eq!(LabelNumber::new(32_768), Err(ConfigError::NumberOutOfRange));
        let last = CurrencyNumber::new(MAX_NUMBER).unwrap();
        assert_eq!(last.smallint(), i16::MAX);
        assert_eq!(CurrencyNumber::from_smallint(i16::MAX), Some(last));
        assert_eq!(CurrencyNumber::from_smallint(0), None);
        assert_eq!(CurrencyNumber::from_smallint(-1), None);
    }

    #[test]
    fn a_configuration_maps_names_to_numbers_and_back() {
        let config = LedgerConfig::new(
            vec![eur(), usd()],
            vec![promo_label(), main_label()],
            LotOrder::default(),
        )
        .unwrap();
        let usd_code = CurrencyCode::new("USD").unwrap();
        let number = config.currency_number(&usd_code).unwrap();
        assert_eq!(number.get(), 2);
        assert_eq!(config.currency_code(number), Some(&usd_code));
        assert_eq!(config.exponent(&usd_code), Some(2));
        assert_eq!(
            config.currency_number(&CurrencyCode::new("GBP").unwrap()),
            None
        );
        let main = AccountLabel::new("main").unwrap();
        let label = config.label_number(&main).unwrap();
        assert_eq!(config.label_name(label), Some(&main));
        // The list is the draw order, whatever the numbers are.
        assert_eq!(config.labels()[0].name.as_str(), "promo");
        assert_eq!(
            config.label_number(&AccountLabel::new("gone").unwrap()),
            None
        );
    }

    #[test]
    fn a_configuration_is_one_json_document_for_the_sql() {
        let config = LedgerConfig::new(
            vec![eur(), usd()],
            vec![promo_label(), main_label()],
            LotOrder::default(),
        )
        .unwrap();
        assert_eq!(
            config.to_json(),
            "{\"currencies\":{\"1\":\"EUR\",\"2\":\"USD\"},\"currency_order\":[1,2],\"labels\":[2,1],\"lots\":[\
             {\"kind\":\"allowance\",\"soonest\":true},{\"kind\":\"promotion\",\"soonest\":true},\
             {\"kind\":\"adjustment\",\"soonest\":false},{\"kind\":\"payment\",\"soonest\":false}]}"
        );
    }

    #[test]
    fn a_configuration_is_refused_for_each_of_its_faults() {
        let order = LotOrder::default;
        let new =
            |c: Vec<CurrencyEntry>, l: Vec<LabelEntry>, o: LotOrder| LedgerConfig::new(c, l, o);
        assert_eq!(
            new(vec![], vec![main_label()], order()),
            Err(ConfigError::NoCurrency)
        );
        assert_eq!(new(vec![eur()], vec![], order()), Err(ConfigError::NoLabel));
        let mut same_number = usd();
        same_number.number = eur().number;
        assert_eq!(
            new(vec![eur(), same_number], vec![main_label()], order()),
            Err(ConfigError::CurrencyNumberTwice(eur().number))
        );
        let mut same_code = usd();
        same_code.code = eur().code;
        assert_eq!(
            new(vec![eur(), same_code], vec![main_label()], order()),
            Err(ConfigError::CurrencyCodeTwice(usd().number))
        );
        let mut wide = eur();
        wide.exponent = MAX_EXPONENT + 1;
        assert_eq!(
            new(vec![wide], vec![main_label()], order()),
            Err(ConfigError::InvalidExponent(eur().number))
        );
        let mut same_label_number = promo_label();
        same_label_number.number = main_label().number;
        assert_eq!(
            new(vec![eur()], vec![main_label(), same_label_number], order()),
            Err(ConfigError::LabelNumberTwice(main_label().number))
        );
        let mut same_name = promo_label();
        same_name.name = main_label().name;
        assert_eq!(
            new(vec![eur()], vec![main_label(), same_name], order()),
            Err(ConfigError::LabelNameTwice(promo_label().number))
        );
        let short = LotOrder(vec![(LotKind::Payment, WithinKind::OldestFirst)]);
        assert_eq!(
            new(vec![eur()], vec![main_label()], short),
            Err(ConfigError::LotOrder)
        );
        let twice = LotOrder(vec![(LotKind::Payment, WithinKind::OldestFirst); 4]);
        assert_eq!(
            new(vec![eur()], vec![main_label()], twice),
            Err(ConfigError::LotOrder)
        );
        assert_eq!(ConfigError::NoLabel.class(), ErrorClass::Invalid);
    }

    #[test]
    fn a_window_has_at_least_one_day_and_no_negative_skew() {
        let window = Window::default();
        assert_eq!((window.days(), window.skew_micros()), (7, 300_000_000));
        assert_eq!(Window::new(0, 0), Err(Error::InvalidWindow));
        assert_eq!(Window::new(1, -1), Err(Error::InvalidWindow));
        assert!(Window::new(1, 0).is_ok());
    }
}
