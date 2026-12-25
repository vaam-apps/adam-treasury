//! The facade: base URL, bearer token, headers every call sends, idempotency keys, [`Error`].

use std::fmt;
use std::sync::Arc;

use cratestack::client_rust::{
    AuthorizationRequest, ClientConfig, ClientError, CratestackClient, JsonCodec, RequestAuthorizer,
};
use tokio::sync::watch;
use url::Url;

use crate::error::Error;
use crate::generated::cratestack_schema::{client::Client as Generated, procedures};

/// Where the API is mounted on the service.
const API_PREFIX: &str = "v1";

/// The key a write is sent under (`Idempotency-Key`). The API replays the first answer to a key it has seen, so a
/// retry of a write that may or may not have arrived is safe under the same key, and unsafe under a new one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    /// A key of 1 to 255 visible ASCII characters.
    ///
    /// # Errors
    /// [`Error::IdempotencyKey`] for anything else.
    pub fn new(key: impl Into<String>) -> Result<Self, Error> {
        let key = key.into();
        if key.is_empty() {
            return Err(Error::IdempotencyKey("empty"));
        }
        if key.len() > 255 {
            return Err(Error::IdempotencyKey("longer than 255 characters"));
        }
        if !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::IdempotencyKey("not visible ASCII"));
        }
        Ok(Self(key))
    }

    /// The key as sent.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The token and the extra headers, each in a `tokio::sync::watch` channel with no receiver, used as a cell, so
/// [`Client::set_token`] and [`Client::set_header`] work on a shared client with no lock of `std`'s. Its `Debug` says
/// nothing of either.
struct Token {
    token: watch::Sender<Option<String>>,
    headers: watch::Sender<Vec<(String, String)>>,
}

impl Default for Token {
    fn default() -> Self {
        Self {
            token: watch::Sender::new(None),
            headers: watch::Sender::new(Vec::new()),
        }
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(..)")
    }
}

#[async_trait::async_trait]
impl RequestAuthorizer for Token {
    async fn authorize(
        &self,
        _request: &AuthorizationRequest,
    ) -> Result<Vec<(String, String)>, ClientError> {
        let mut headers = self.headers.borrow().clone();
        if let Some(token) = self.token.borrow().clone() {
            headers.push(("authorization".to_owned(), format!("Bearer {token}")));
        }
        Ok(headers)
    }
}

/// Headers the client sets itself: [`Client::set_header`] refuses them.
const RESERVED_HEADERS: [&str; 5] = [
    "authorization",
    "idempotency-key",
    "content-type",
    "content-length",
    "host",
];

/// A client of the adam-treasury API. Cheap to clone; clones share the token and the headers.
#[derive(Clone)]
pub struct Client {
    raw: Generated<JsonCodec>,
    token: Arc<Token>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Client(..)")
    }
}

impl Client {
    /// A client of the service at `base_url` (its root, such as `https://billing.example.com`: `/v1` is added).
    /// It sends no token until [`Client::set_token`] is called.
    ///
    /// # Errors
    /// [`Error::BaseUrl`] when it is not an `http` or `https` URL.
    pub fn new(base_url: &str) -> Result<Self, Error> {
        let mut url = Url::parse(base_url).map_err(|e| Error::BaseUrl(e.to_string()))?;
        if !matches!(url.scheme(), "http" | "https") || url.cannot_be_a_base() {
            return Err(Error::BaseUrl("not an http or https URL".to_owned()));
        }
        if url.username() != "" || url.password().is_some() {
            return Err(Error::BaseUrl("a URL with credentials in it".to_owned()));
        }
        let path = format!("{}/{API_PREFIX}", url.path().trim_end_matches('/'));
        url.set_path(&path);
        let token = Arc::new(Token::default());
        let runtime = CratestackClient::new(ClientConfig::new(url), JsonCodec)
            .with_request_authorizer(token.clone());
        Ok(Self {
            raw: Generated::new(runtime),
            token,
        })
    }

    /// Sets the bearer token every later call sends, replacing the last. A token is a JWT the service's issuer
    /// signed, for the service's audience; refreshing one is the caller's, by calling this again.
    pub fn set_token(&self, token: impl Into<String>) {
        self.token.token.send_replace(Some(token.into()));
    }

    /// Stops sending a token.
    pub fn clear_token(&self) {
        self.token.token.send_replace(None);
    }

    /// Sends the header `name` with `value` on every later call, replacing an earlier value of it. For a service run
    /// in its headers mode (`auth.mode: headers`), this forwards the person a call is for, such as
    /// `x-account-id` (the owner) and `x-edge-sub` (the subject), and no token is needed.
    ///
    /// # Errors
    /// [`Error::Header`] for a name that is not a lower-case header name or that the client sets itself
    /// (`authorization`, `idempotency-key`, `content-type`, `content-length`, `host`), or for a value that is not 1 to
    /// 255 visible ASCII characters.
    pub fn set_header(&self, name: &str, value: impl Into<String>) -> Result<(), Error> {
        let token_char =
            |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"!#$%&'*+-.^_`|~".contains(&b);
        if name.is_empty() || !name.bytes().all(token_char) {
            return Err(Error::Header("a name is a lower-case header name"));
        }
        if RESERVED_HEADERS.contains(&name) {
            return Err(Error::Header("a header the client sets itself"));
        }
        let value = value.into();
        if value.is_empty() || value.len() > 255 || !value.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::Header(
                "a value is 1 to 255 visible ASCII characters",
            ));
        }
        self.token.headers.send_modify(|headers| {
            headers.retain(|(n, _)| n != name);
            headers.push((name.to_owned(), value));
        });
        Ok(())
    }

    /// Stops sending the header `name`.
    pub fn remove_header(&self, name: &str) {
        self.token
            .headers
            .send_modify(|headers| headers.retain(|(n, _)| n != name));
    }

    /// The generated client, for the models (`accounts`, `lots`, `usage_outcomes`: list and get) and for anything the
    /// facade does not wrap. The bearer token is attached; a write made through it needs its own `Idempotency-Key`
    /// header.
    #[must_use]
    pub fn raw(&self) -> &Generated<JsonCodec> {
        &self.raw
    }
}

/// A read: `args` in, the generated answer out.
macro_rules! reads {
    ($($(#[$doc:meta])* $method:ident),* $(,)?) => {$(
        $(#[$doc])*
        ///
        /// # Errors
        /// [`Error`]; its [`class`](crate::Classify::class) says what to do.
        pub async fn $method(
            &self,
            args: &procedures::$method::Args,
        ) -> Result<procedures::$method::Output, Error> {
            Ok(self.raw.procedures().$method(args, &[]).await?)
        }
    )*};
}

/// A write: `args` and the key in, the generated answer out. The key travels as `Idempotency-Key`.
macro_rules! writes {
    ($($(#[$doc:meta])* $method:ident),* $(,)?) => {$(
        $(#[$doc])*
        ///
        /// # Errors
        /// [`Error`]; its [`class`](crate::Classify::class) says what to do. After an
        /// [`Unavailable`](crate::ErrorClass::Unavailable) error, send the same call again under the same key.
        pub async fn $method(
            &self,
            args: &procedures::$method::Args,
            key: &IdempotencyKey,
        ) -> Result<procedures::$method::Output, Error> {
            Ok(self
                .raw
                .procedures()
                .$method(args, &[("idempotency-key", key.as_str())])
                .await?)
        }
    )*};
}

impl Client {
    reads! {
        /// `getBalance`: the drawable credit and the debt of an owner's accounts in a currency.
        get_balance,
        /// `getAllowed`: whether a member may spend now, with the numbers the verdict was made from.
        get_allowed,
        /// `getBudgetAllowed`: whether a member may spend on a budget now (ADR 0020).
        get_budget_allowed,
        /// `getBudgetUsage`: what each member spent on a budget in a month.
        get_budget_usage,
        /// `listCredits`: an owner's credit lots.
        list_credits,
        /// `getStatement`: a month's statement lines.
        get_statement,
        /// `getUsageSeries`: usage per day.
        get_usage_series,
        /// `listMismatchedTopUps`: the open mismatches of top-ups, a page at a time (an operator's).
        list_mismatched_top_ups,
    }

    writes! {
        /// `openAccount`: opens an account for an owner.
        open_account,
        /// `grantCredit`: books a promotion or an adjustment.
        grant_credit,
        /// `recordUsage`: takes in a batch of pre-priced usage events.
        record_usage,
        /// `recordRawUsage`: takes in raw usage events, rated by the price book at intake.
        record_raw_usage,
        /// `setDebtLimit`: an owner's debt limit.
        set_debt_limit,
        /// `setMemberCap`: a member's monthly cap.
        set_member_cap,
        /// `setBudget`: a budget's owner and caps at a revision (ADR 0020).
        set_budget,
        /// `loadPriceList`: loads a YAML price list as a new version.
        load_price_list,
        /// `startTopUp`: asks the payment provider for a payment and its checkout.
        start_top_up,
        /// `reconcilePayment`: reads a payment back and books it if it succeeded.
        reconcile_payment,
        /// `resolveTopUp`: closes a mismatched top-up once.
        resolve_top_up,
        /// `reconcileRefund`: reads a refund back and books it if it succeeded.
        reconcile_refund,
    }
}
