use std::sync::{Mutex, OnceLock, PoisonError};

use chrono::Utc;
use codewhale_secrets::account::AccountSessionState;
use zeroize::Zeroizing;

use super::*;
use crate::device_connector::{
    ACCOUNT_CONNECTOR_URL, ConnectorAccess, ConnectorDenied, ConnectorOwner,
};

pub const SESSION_CONNECTORS_PATH: &str = "/api/connectors/mcp";

pub type ConnectorToken = Zeroizing<String>;

#[derive(Clone, PartialEq, Eq)]
pub struct SessionOwner {
    profile: String,
    api_base: String,
    account_id: String,
    session_id: String,
}

#[derive(Clone, PartialEq, Eq)]
pub enum ConnectorSource {
    Session(SessionOwner),
    Device(ConnectorOwner),
}

impl ConnectorSource {
    #[must_use]
    pub fn url(&self) -> String {
        match self {
            Self::Session(owner) => format!("{}{SESSION_CONNECTORS_PATH}", owner.api_base),
            Self::Device(_) => ACCOUNT_CONNECTOR_URL.to_string(),
        }
    }

    #[must_use]
    pub fn identity(&self) -> String {
        match self {
            Self::Session(owner) => codewhale_runtime::hashing::sha256_hex(
                serde_json::to_vec(&(
                    "codewhale-session-connectors-v1",
                    &owner.profile,
                    &owner.api_base,
                    &owner.account_id,
                    &owner.session_id,
                ))
                .expect("session identity contains only strings"),
            ),
            Self::Device(owner) => owner.approval_id(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectorRefusal {
    SignedOut,
    Changed,
    Denied,
    Unreachable(String),
}

impl std::fmt::Display for ConnectorRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SignedOut => f.write_str("Codewhale is signed out on this computer."),
            Self::Changed => f.write_str("The signed-in Codewhale account changed."),
            Self::Denied => f.write_str("Codewhale did not accept this computer's sign-in."),
            Self::Unreachable(detail) => write!(f, "The sign-in could not be renewed: {detail}."),
        }
    }
}

impl std::error::Error for ConnectorRefusal {}

#[derive(Default)]
pub struct ConnectorCustody(Mutex<Option<ConnectorAccess>>);

struct OnDemand {
    base: Url,
    transport: OnceLock<ReqwestTransport>,
}

impl CloudTransport for OnDemand {
    fn execute(&self, request: CloudRequest) -> Result<CloudResponse> {
        let transport = match self.transport.get() {
            Some(transport) => transport,
            None => {
                let transport = ReqwestTransport::new(self.base.clone())?;
                self.transport.get_or_init(|| transport)
            }
        };
        transport.execute(request)
    }
}

pub struct AccountConnectors {
    desk: Desk<OnDemand>,
}

struct Desk<T> {
    transport: T,
    store: AccountSessionStore,
    profile: String,
    api_base: String,
}

impl AccountConnectors {
    pub fn open(profile: Option<&str>, api_base: Option<&str>) -> Result<Self> {
        let base = validate_api_base(&account_api_base(api_base)?)?;
        let profile = normalized_profile(profile);
        Ok(Self {
            desk: Desk {
                transport: OnDemand {
                    base: base.url,
                    transport: OnceLock::new(),
                },
                store: AccountSessionStore::new(
                    cloud_session_secrets()?,
                    Some(&profile),
                    &base.display,
                ),
                profile,
                api_base: base.display,
            },
        })
    }

    pub fn source(&self) -> Result<Option<ConnectorSource>> {
        self.desk.source()
    }

    pub fn bearer(
        &self,
        source: &ConnectorSource,
        rejected: Option<&str>,
        custody: &ConnectorCustody,
    ) -> Result<ConnectorToken, ConnectorRefusal> {
        self.desk.bearer(source, rejected, custody)
    }
}

impl<T: CloudTransport> Desk<T> {
    fn client(&self) -> CloudClient<'_, T> {
        CloudClient {
            transport: &self.transport,
            account_store: self.store.clone(),
        }
    }

    fn source(&self) -> Result<Option<ConnectorSource>> {
        self.source_of(&self.store.snapshot()?)
    }

    fn source_of(&self, snapshot: &AccountSessionSnapshot) -> Result<Option<ConnectorSource>> {
        if snapshot.requires_device_enrollment() {
            snapshot.load()?;
            return Ok(self
                .client()
                .connector_slot(&self.profile, &self.api_base)?
                .map(|(owner, _)| ConnectorSource::Device(owner)));
        }
        let info = snapshot.runtime_info_at(Utc::now())?;
        if !matches!(
            info.state,
            AccountSessionState::Authenticated | AccountSessionState::OfflineCached
        ) {
            return Ok(None);
        }
        Ok(info
            .account_id
            .zip(info.session_id)
            .map(|(account_id, session_id)| {
                ConnectorSource::Session(SessionOwner {
                    profile: self.profile.clone(),
                    api_base: self.api_base.clone(),
                    account_id,
                    session_id,
                })
            }))
    }

    fn bearer(
        &self,
        source: &ConnectorSource,
        rejected: Option<&str>,
        custody: &ConnectorCustody,
    ) -> Result<Zeroizing<String>, ConnectorRefusal> {
        match source {
            ConnectorSource::Session(_) => self.session_bearer(source, rejected),
            ConnectorSource::Device(owner) => self.device_bearer(owner, rejected, custody),
        }
    }

    fn session_bearer(
        &self,
        source: &ConnectorSource,
        rejected: Option<&str>,
    ) -> Result<Zeroizing<String>, ConnectorRefusal> {
        let mut again = true;
        loop {
            let snapshot = self.store.snapshot().map_err(unreadable)?;
            let revision = snapshot.fingerprint();
            let lease = self.client().fresh_auth_from_snapshot(snapshot, rejected);
            let moved = || {
                self.store
                    .snapshot()
                    .is_ok_and(|now| now.fingerprint() != revision)
            };
            match lease {
                Ok(Some(lease)) => {
                    let owner = self.source_of(&lease.snapshot).map_err(unreadable)?;
                    return if owner.as_ref() == Some(source) {
                        Ok(Zeroizing::new(lease.bundle.access_token))
                    } else {
                        Err(ConnectorRefusal::Changed)
                    };
                }
                Ok(None) | Err(_) if again && moved() => {
                    if self.source().map_err(unreadable)?.as_ref() != Some(source) {
                        return Err(self.gone());
                    }
                    again = false;
                }
                Ok(None) => return Err(self.gone()),
                Err(error) => return Err(ConnectorRefusal::Unreachable(plain(&error))),
            }
        }
    }

    fn gone(&self) -> ConnectorRefusal {
        match self.source() {
            Ok(Some(_)) => ConnectorRefusal::Changed,
            _ => ConnectorRefusal::SignedOut,
        }
    }

    fn device_bearer(
        &self,
        owner: &ConnectorOwner,
        rejected: Option<&str>,
        custody: &ConnectorCustody,
    ) -> Result<Zeroizing<String>, ConnectorRefusal> {
        let current = || match self.source() {
            Ok(Some(ConnectorSource::Device(current))) => Some(current),
            _ => None,
        };
        let mut held = custody.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(access) = held
            .as_ref()
            .filter(|access| access.expires_at() > Utc::now().timestamp() + 10)
            && let Ok(token) = access.for_owner(ACCOUNT_CONNECTOR_URL, current().as_ref())
            && rejected != Some(token)
        {
            return Ok(Zeroizing::new(token.to_string()));
        }
        *held = None;
        let client = self.client();
        let access = client
            .acquire_connector(
                &self.profile,
                &self.api_base,
                owner,
                ACCOUNT_CONNECTOR_URL,
                || client.fresh_auth_from_snapshot(self.store.snapshot()?, None),
            )
            .map_err(|error| match current() {
                Some(current) if current == *owner => {
                    if error.is::<ConnectorDenied>() {
                        ConnectorRefusal::Denied
                    } else {
                        ConnectorRefusal::Unreachable(plain(&error))
                    }
                }
                Some(_) => ConnectorRefusal::Changed,
                None => ConnectorRefusal::SignedOut,
            })?;
        let token = access
            .for_owner(ACCOUNT_CONNECTOR_URL, current().as_ref())
            .map(|token| Zeroizing::new(token.to_string()))
            .map_err(|_| self.gone())?;
        *held = Some(access);
        Ok(token)
    }
}

fn plain(error: &anyhow::Error) -> String {
    error
        .to_string()
        .trim_end_matches('.')
        .chars()
        .filter(|character| !character.is_control())
        .take(200)
        .collect()
}

fn unreadable(error: impl std::fmt::Display) -> ConnectorRefusal {
    ConnectorRefusal::Unreachable(plain(&anyhow!("{error}")))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Arc;

    use codewhale_secrets::InMemoryKeyringStore;
    use codewhale_secrets::account::AccountSession;
    use serde_json::json;

    use super::*;

    const BASE: &str = "https://accounts.example";

    type Reply = Box<dyn Fn(&CloudRequest) -> Result<CloudResponse>>;

    struct Service {
        requests: RefCell<Vec<CloudRequest>>,
        reply: Reply,
    }

    impl CloudTransport for Service {
        fn execute(&self, request: CloudRequest) -> Result<CloudResponse> {
            let reply = (self.reply)(&request);
            self.requests.borrow_mut().push(request);
            reply
        }
    }

    fn bundle(account: &str, session: &str, token: &str, minutes: i64) -> AuthBundle {
        let now = Utc::now();
        AuthBundle {
            token_type: "Bearer".into(),
            access_token: token.into(),
            refresh_token: "synthetic-refresh".into(),
            session: Some(AccountSession {
                id: session.into(),
                expires_at: (now + chrono::Duration::minutes(minutes)).to_rfc3339(),
                refresh_expires_at: (now + chrono::Duration::days(20)).to_rfc3339(),
                ..Default::default()
            }),
            user: Some(CloudUser {
                id: account.into(),
                ..Default::default()
            }),
        }
    }

    fn answer(status: u16, body: serde_json::Value) -> Result<CloudResponse> {
        Ok(CloudResponse {
            status,
            body: serde_json::to_vec(&body)?,
            retry_after: None,
        })
    }

    fn renewed(session: &'static str, token: &'static str) -> Reply {
        Box::new(move |request| {
            assert_eq!(request.path, "/api/auth/refresh");
            answer(
                200,
                serde_json::to_value(bundle("owner", session, token, 15))?,
            )
        })
    }

    fn desk(first: AuthBundle, reply: Reply) -> Desk<Service> {
        let store = AccountSessionStore::new(
            Secrets::new(Arc::new(InMemoryKeyringStore::new())),
            Some("profile"),
            BASE,
        );
        store.save(first).unwrap();
        Desk {
            transport: Service {
                requests: RefCell::default(),
                reply,
            },
            store,
            profile: "profile".into(),
            api_base: BASE.into(),
        }
    }

    fn quiet() -> Reply {
        Box::new(|request| panic!("unexpected request to {}", request.path))
    }

    #[test]
    fn an_ordinary_session_reaches_its_own_service_with_its_current_token() {
        let desk = desk(bundle("owner", "session", "first", 15), quiet());
        let source = desk.source().unwrap().expect("signed in");
        assert_eq!(source.url(), format!("{BASE}/api/connectors/mcp"));
        assert_eq!(source.identity().len(), 64);
        for private in ["owner", "session", "first"] {
            assert!(!source.identity().contains(private));
        }
        let token = desk.bearer(&source, None, &Default::default()).unwrap();
        assert_eq!(token.as_str(), "first");
        desk.store.clear().unwrap();
        assert!(desk.source().unwrap().is_none());
        assert_eq!(
            desk.bearer(&source, None, &Default::default()).unwrap_err(),
            ConnectorRefusal::SignedOut
        );
    }

    #[test]
    fn a_rejected_or_ending_token_is_renewed_once_and_kept() {
        for (minutes, rejected) in [(15, Some("first")), (1, None)] {
            let desk = desk(
                bundle("owner", "session", "first", minutes),
                renewed("session", "second"),
            );
            let source = desk.source().unwrap().unwrap();
            let token = desk.bearer(&source, rejected, &Default::default()).unwrap();
            assert_eq!(token.as_str(), "second");
            assert_eq!(desk.transport.requests.borrow().len(), 1);
            let again = desk
                .bearer(&source, Some("first"), &Default::default())
                .unwrap();
            assert_eq!(again.as_str(), "second");
            assert_eq!(desk.transport.requests.borrow().len(), 1);
            assert!(desk.source().unwrap() == Some(source));
        }
    }

    #[test]
    fn a_refused_renewal_signs_out_and_an_unreachable_service_does_not() {
        let refused = desk(
            bundle("owner", "session", "first", 15),
            Box::new(|_| answer(401, json!({"error": "gone"}))),
        );
        let source = refused.source().unwrap().unwrap();
        assert_eq!(
            refused
                .bearer(&source, Some("first"), &Default::default())
                .unwrap_err(),
            ConnectorRefusal::SignedOut
        );
        assert!(refused.source().unwrap().is_none());

        let down = desk(
            bundle("owner", "session", "first", 15),
            Box::new(|_| answer(503, json!({"error": "down", "code": "maintenance"}))),
        );
        let source = down.source().unwrap().unwrap();
        let error = down
            .bearer(&source, Some("first"), &Default::default())
            .unwrap_err();
        assert!(
            matches!(&error, ConnectorRefusal::Unreachable(detail) if detail.contains("503")),
            "{error}"
        );
        assert!(!error.to_string().contains("first"));
        assert!(down.source().unwrap() == Some(source));
    }

    #[test]
    fn a_bearer_never_crosses_to_another_account_session_or_profile() {
        let desk = desk(bundle("owner", "session", "first", 15), quiet());
        let source = desk.source().unwrap().unwrap();
        for (account, session) in [("other", "session"), ("owner", "other")] {
            desk.store
                .save(bundle(account, session, "theirs", 15))
                .unwrap();
            let current = desk.source().unwrap().unwrap();
            assert!(current != source);
            assert_ne!(current.identity(), source.identity());
            assert_eq!(
                desk.bearer(&source, None, &Default::default()).unwrap_err(),
                ConnectorRefusal::Changed
            );
        }
    }
}
