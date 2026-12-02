//! The headers mode ([ADR 0016]): the service verifies no token, and the person a call is for comes from request
//! headers that a trusted caller forwards.
//!
//! In this mode the network decides who may reach the API: a NetworkPolicy, mTLS, or both. Every request that arrives
//! is taken to come from a trusted service, so [`HeaderAuth`] gives it both roles, `operator` and `producer`, and every
//! procedure's policy passes. Run the service in this mode only where nothing else can connect to it.
//!
//! Two headers name the person, each by a name the deployer may change ([`HeaderNames`]):
//!
//! - the **owner** header (default `x-account-id`): the owner whose accounts pay;
//! - the **subject** header (default `x-edge-sub`): the person acting, who is the member of a usage event or of
//!   `getAllowed`, and who resolves a top-up.
//!
//! [`bind_person`] reads them for the procedures that act for a person, before CrateStack validates the arguments:
//!
//! - a field the arguments leave out is filled from its header;
//! - a field the arguments give must equal its header when the header is sent, or the call is `403`;
//! - a field that neither gives is `400`, naming the field and the header;
//! - `resolveTopUp` without the subject header is `401`: the ledger records who resolved.
//!
//! The procedures that act for no particular person (an operator's settings, credits, accounts, the price book and
//! reconciliation) read no header: their arguments name the owner. [`PERSON_FIELDS`] is the table, and a test holds it
//! to the schema's procedures.
//!
//! [ADR 0016]: https://github.com/vaam-apps/openbilling-rs/blob/main/docs/adr/0016-an-auth-mode-that-trusts-headers.md

use std::sync::Arc;

use cratestack::axum::body::{Body, to_bytes};
use cratestack::axum::extract::{Request, State};
use cratestack::axum::http::header::CONTENT_LENGTH;
use cratestack::axum::http::{HeaderMap, HeaderName, Method};
use cratestack::axum::middleware::Next;
use cratestack::axum::response::Response;
use cratestack::{AuthProvider, AuthRefusal, CratestackContext, CratestackError, RequestContext};
use serde_json::Value;

use crate::webhook;

/// The owner header a common edge stamps when the deployer names none.
pub const DEFAULT_OWNER_HEADER: &str = "x-account-id";

/// The subject header a common edge stamps when the deployer names none.
pub const DEFAULT_SUBJECT_HEADER: &str = "x-edge-sub";

/// The roles every request has in the headers mode: the network admitted it, so it is a trusted service.
pub const TRUSTED_ROLES: [&str; 2] = ["operator", "producer"];

/// The longest header value read: an owner or a subject is 1 to 255 visible ASCII characters.
const MAX_VALUE: usize = 255;

/// Why a header name was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HeaderNameError {
    /// Not a valid HTTP header name in lower case.
    #[error("{0} is not a lower-case HTTP header name")]
    Invalid(&'static str),
    /// The owner and the subject headers have the same name.
    #[error("the owner and the subject headers need two names")]
    Same,
    /// A name the service reads for something else (`authorization`, `idempotency-key`, `content-type`, …).
    #[error("{0} names a header the service reads for something else")]
    Reserved(&'static str),
}

/// The names of the owner and subject headers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderNames {
    owner: HeaderName,
    subject: HeaderName,
}

impl Default for HeaderNames {
    fn default() -> Self {
        Self {
            owner: HeaderName::from_static(DEFAULT_OWNER_HEADER),
            subject: HeaderName::from_static(DEFAULT_SUBJECT_HEADER),
        }
    }
}

/// Headers the service reads for something else: neither may name the person.
const RESERVED: [&str; 6] = [
    "authorization",
    "idempotency-key",
    "content-type",
    "content-length",
    "host",
    "cookie",
];

fn header_name(value: &str, which: &'static str) -> Result<HeaderName, HeaderNameError> {
    if value.is_empty() || value.bytes().any(|b| b.is_ascii_uppercase()) {
        return Err(HeaderNameError::Invalid(which));
    }
    let name =
        HeaderName::from_bytes(value.as_bytes()).map_err(|_| HeaderNameError::Invalid(which))?;
    if RESERVED.contains(&name.as_str()) {
        return Err(HeaderNameError::Reserved(which));
    }
    Ok(name)
}

impl HeaderNames {
    /// The names `owner` and `subject`: lower-case HTTP header names, two different ones, neither a header the service
    /// reads for something else.
    ///
    /// # Errors
    ///
    /// [`HeaderNameError`] naming which name is refused. It never holds the name itself.
    pub fn new(owner: &str, subject: &str) -> Result<Self, HeaderNameError> {
        let owner = header_name(owner, "the owner header")?;
        let subject = header_name(subject, "the subject header")?;
        if owner == subject {
            return Err(HeaderNameError::Same);
        }
        Ok(Self { owner, subject })
    }

    /// The owner header's name.
    #[must_use]
    pub fn owner(&self) -> &str {
        self.owner.as_str()
    }

    /// The subject header's name.
    #[must_use]
    pub fn subject(&self) -> &str {
        self.subject.as_str()
    }
}

/// One header's value: `Ok(None)` when it is not sent, `Err` when it is sent but is no owner or subject (sent twice,
/// empty, longer than 255 or not visible ASCII). The error names the header, never the value.
fn person(headers: &HeaderMap, name: &HeaderName) -> Result<Option<String>, CratestackError> {
    let mut values = headers.get_all(name).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    let refused = || {
        CratestackError::BadRequest(format!(
            "{name}: the header is sent once, with 1 to {MAX_VALUE} visible ASCII characters"
        ))
    };
    if values.next().is_some() {
        return Err(refused());
    }
    let text = value.to_str().map_err(|_| refused())?;
    if text.is_empty() || text.len() > MAX_VALUE || !text.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(refused());
    }
    Ok(Some(text.to_owned()))
}

/// CrateStack's `AuthProvider` for the headers mode: no token is read or verified. Every request is a trusted
/// service with the roles [`TRUSTED_ROLES`]; `auth().sub` is the subject header when it is sent. A malformed subject
/// header is `400`.
#[derive(Clone, Debug, Default)]
pub struct HeaderAuth {
    names: Arc<HeaderNames>,
}

impl HeaderAuth {
    /// The provider reading the subject from `names`.
    #[must_use]
    pub fn new(names: HeaderNames) -> Self {
        Self {
            names: Arc::new(names),
        }
    }

    /// The header names it reads.
    #[must_use]
    pub fn names(&self) -> &HeaderNames {
        &self.names
    }
}

fn trusted_roles() -> cratestack::Value {
    cratestack::Value::List(
        TRUSTED_ROLES
            .iter()
            .map(|role| cratestack::Value::String((*role).to_owned()))
            .collect(),
    )
}

impl AuthProvider for HeaderAuth {
    type Error = CratestackError;

    async fn authenticate(
        &self,
        request: &RequestContext<'_>,
    ) -> Result<CratestackContext, CratestackError> {
        let mut claims = vec![("roles".to_owned(), trusted_roles())];
        if let Some(subject) = person(request.headers, &self.names.subject)? {
            claims.push(("sub".to_owned(), cratestack::Value::String(subject)));
        }
        Ok(CratestackContext::authenticated(claims))
    }
}

/// Where a procedure's person fields are, and which header fills each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonFields {
    /// `args.owner` from the owner header.
    Owner,
    /// `args.owner` from the owner header and `args.member` from the subject header.
    OwnerAndMember,
    /// `args.events[*].owner` and `args.events[*].member`, from the owner and subject headers.
    Events,
    /// No field: the subject header is required, as the one who decides.
    Subject,
    /// None: the arguments name whoever the call is about.
    None,
}

/// Every procedure of the schema, and what the headers mode reads for it. A test holds it to the schema.
pub const PERSON_FIELDS: [(&str, PersonFields); 16] = [
    ("getBalance", PersonFields::Owner),
    ("getAllowed", PersonFields::OwnerAndMember),
    ("listCredits", PersonFields::Owner),
    ("getStatement", PersonFields::Owner),
    ("getUsageSeries", PersonFields::Owner),
    ("startTopUp", PersonFields::Owner),
    ("recordUsage", PersonFields::Events),
    ("recordRawUsage", PersonFields::Events),
    ("resolveTopUp", PersonFields::Subject),
    ("openAccount", PersonFields::None),
    ("grantCredit", PersonFields::None),
    ("setDebtLimit", PersonFields::None),
    ("setMemberCap", PersonFields::None),
    ("loadPriceList", PersonFields::None),
    ("reconcilePayment", PersonFields::None),
    ("reconcileRefund", PersonFields::None),
];

/// What the person fields of one call say, against the headers.
struct Person<'a> {
    names: &'a HeaderNames,
    owner: Option<String>,
    subject: Option<String>,
}

impl Person<'_> {
    /// Fills or checks `object[field]` against `header`'s value. `Ok(true)` when it filled it.
    fn bind(
        object: &mut serde_json::Map<String, Value>,
        field: &str,
        header: &HeaderName,
        value: Option<&String>,
    ) -> Result<bool, CratestackError> {
        match (object.get(field), value) {
            (None | Some(Value::Null), Some(value)) => {
                object.insert(field.to_owned(), Value::String(value.clone()));
                Ok(true)
            }
            (None | Some(Value::Null), None) => Err(CratestackError::BadRequest(format!(
                "{field}: name it in the arguments or send the {header} header"
            ))),
            (Some(Value::String(given)), Some(value)) if given != value => {
                Err(CratestackError::Forbidden(format!(
                    "{field}: the arguments name another {field} than the {header} header"
                )))
            }
            _ => Ok(false),
        }
    }

    /// Binds the fields `fields` says, in `args`. `Ok(true)` when anything was filled.
    fn apply(&self, fields: PersonFields, args: &mut Value) -> Result<bool, CratestackError> {
        let Some(args) = args.as_object_mut() else {
            return Ok(false);
        };
        let owner = &self.names.owner;
        let subject = &self.names.subject;
        match fields {
            PersonFields::Owner => Self::bind(args, "owner", owner, self.owner.as_ref()),
            PersonFields::OwnerAndMember => {
                let a = Self::bind(args, "owner", owner, self.owner.as_ref())?;
                let b = Self::bind(args, "member", subject, self.subject.as_ref())?;
                Ok(a || b)
            }
            PersonFields::Events => {
                let mut filled = false;
                if let Some(Value::Array(events)) = args.get_mut("events") {
                    for event in events.iter_mut().filter_map(Value::as_object_mut) {
                        filled |= Self::bind(event, "owner", owner, self.owner.as_ref())?;
                        filled |= Self::bind(event, "member", subject, self.subject.as_ref())?;
                    }
                }
                Ok(filled)
            }
            PersonFields::Subject | PersonFields::None => Ok(false),
        }
    }
}

/// The layer of the headers mode, outside the generated router: for `POST /$procs/<name>`, the person fields of
/// [`PERSON_FIELDS`] are filled or checked from the headers, and `resolveTopUp` needs the subject header. A body that
/// is not a JSON object with `args` goes on as it is: CrateStack refuses it.
pub(crate) async fn bind_person(
    State(names): State<Arc<HeaderNames>>,
    request: Request,
    next: Next,
) -> Response {
    let fields = (request.method() == Method::POST)
        .then(|| request.uri().path().strip_prefix("/$procs/"))
        .flatten()
        .and_then(|name| PERSON_FIELDS.iter().find(|(n, _)| *n == name))
        .map_or(PersonFields::None, |(_, fields)| *fields);
    if fields == PersonFields::None {
        return next.run(request).await;
    }
    let person = match (
        person(request.headers(), &names.owner),
        person(request.headers(), &names.subject),
    ) {
        (Ok(owner), Ok(subject)) => Person {
            names: &names,
            owner,
            subject,
        },
        (Err(error), _) | (_, Err(error)) => return webhook::answer(error),
    };
    if fields == PersonFields::Subject {
        if person.subject.is_none() {
            return webhook::answer(
                AuthRefusal::unauthenticated(format!(
                    "the {} header is required: it names who resolves the top-up",
                    names.subject
                ))
                .into_error(),
            );
        }
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    let bytes = match to_bytes(body, cratestack::DEFAULT_BODY_LIMIT_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return webhook::answer(CratestackError::BadRequest(
                "the request body cannot be read or is too large".to_owned(),
            ));
        }
    };
    let mut json: Value = match serde_json::from_slice(&bytes) {
        Ok(json) => json,
        Err(_) => {
            return next
                .run(Request::from_parts(parts, Body::from(bytes)))
                .await;
        }
    };
    let filled = match json.get_mut("args") {
        Some(args) => match person.apply(fields, args) {
            Ok(filled) => filled,
            Err(error) => return webhook::answer(error),
        },
        None => false,
    };
    if !filled {
        return next
            .run(Request::from_parts(parts, Body::from(bytes)))
            .await;
    }
    let Ok(rewritten) = serde_json::to_vec(&json) else {
        return next
            .run(Request::from_parts(parts, Body::from(bytes)))
            .await;
    };
    parts.headers.remove(CONTENT_LENGTH);
    parts.headers.insert(CONTENT_LENGTH, rewritten.len().into());
    next.run(Request::from_parts(parts, Body::from(rewritten)))
        .await
}

#[cfg(test)]
mod tests {
    use cratestack::axum::http::HeaderValue;

    use super::*;

    #[test]
    fn header_names_are_lower_case_two_and_not_the_services_own() {
        let names = HeaderNames::default();
        assert_eq!(
            (names.owner(), names.subject()),
            ("x-account-id", "x-edge-sub")
        );
        assert!(HeaderNames::new("x-tenant", "x-user").is_ok());
        assert_eq!(
            HeaderNames::new("X-Tenant", "x-user"),
            Err(HeaderNameError::Invalid("the owner header"))
        );
        assert_eq!(
            HeaderNames::new("x-tenant", "x user"),
            Err(HeaderNameError::Invalid("the subject header"))
        );
        assert_eq!(HeaderNames::new("x-a", "x-a"), Err(HeaderNameError::Same));
        assert_eq!(
            HeaderNames::new("authorization", "x-a"),
            Err(HeaderNameError::Reserved("the owner header"))
        );
        assert_eq!(
            HeaderNames::new("x-a", "idempotency-key"),
            Err(HeaderNameError::Reserved("the subject header"))
        );
    }

    #[test]
    fn a_person_header_is_sent_once_with_visible_ascii() {
        let name = HeaderName::from_static("x-edge-sub");
        let mut headers = HeaderMap::new();
        assert_eq!(person(&headers, &name).unwrap(), None);
        headers.insert(&name, HeaderValue::from_static("u-1"));
        assert_eq!(person(&headers, &name).unwrap().as_deref(), Some("u-1"));
        headers.append(&name, HeaderValue::from_static("u-2"));
        assert!(person(&headers, &name).is_err(), "twice");
        headers.insert(&name, HeaderValue::from_static(""));
        assert!(person(&headers, &name).is_err(), "empty");
        headers.insert(&name, HeaderValue::from_static("a b"));
        assert!(person(&headers, &name).is_err(), "a space");
        headers.insert(&name, HeaderValue::from_str(&"a".repeat(256)).unwrap());
        assert!(person(&headers, &name).is_err(), "too long");
        let error = person(&headers, &name).unwrap_err().to_string();
        assert!(
            error.contains("x-edge-sub") && !error.contains("aaaa"),
            "{error}"
        );
    }

    #[test]
    fn fields_are_filled_checked_or_refused() {
        let names = HeaderNames::default();
        let sent = Person {
            names: &names,
            owner: Some("o1".to_owned()),
            subject: Some("u1".to_owned()),
        };
        let mut args = serde_json::json!({"currency": "EUR"});
        assert!(sent.apply(PersonFields::OwnerAndMember, &mut args).unwrap());
        assert_eq!(
            args,
            serde_json::json!({"currency": "EUR", "owner": "o1", "member": "u1"})
        );

        let mut same = serde_json::json!({"owner": "o1"});
        assert!(!sent.apply(PersonFields::Owner, &mut same).unwrap());

        let mut other = serde_json::json!({"owner": "o2"});
        let refused = sent.apply(PersonFields::Owner, &mut other).unwrap_err();
        assert_eq!(refused.status_code().as_u16(), 403);

        let unsent = Person {
            names: &names,
            owner: None,
            subject: None,
        };
        let mut given = serde_json::json!({"owner": "o2", "member": "m"});
        assert!(
            !unsent
                .apply(PersonFields::OwnerAndMember, &mut given)
                .unwrap()
        );
        let mut missing = serde_json::json!({"currency": "EUR"});
        let refused = unsent.apply(PersonFields::Owner, &mut missing).unwrap_err();
        assert_eq!(refused.status_code().as_u16(), 400);
        assert!(refused.to_string().contains("x-account-id"), "{refused}");

        let mut events = serde_json::json!({"events": [{"eventId": "e1"}, {"eventId": "e2", "owner": "o1", "member": "u1"}]});
        assert!(sent.apply(PersonFields::Events, &mut events).unwrap());
        assert_eq!(events["events"][0]["owner"], "o1");
        assert_eq!(events["events"][0]["member"], "u1");
        let mut mixed = serde_json::json!({"events": [{"owner": "o1", "member": "u2"}]});
        assert_eq!(
            sent.apply(PersonFields::Events, &mut mixed)
                .unwrap_err()
                .status_code()
                .as_u16(),
            403
        );
    }
}
