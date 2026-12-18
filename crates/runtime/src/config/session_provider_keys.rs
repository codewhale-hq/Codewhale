use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use parking_lot::RwLock;

use super::{Config, ProviderIdentity};
use crate::credentials::Credential;

#[derive(Clone, Debug, Default)]
pub struct SessionProviderKeys(Arc<RwLock<SessionProviderKeyState>>);

#[derive(Debug, Default)]
struct SessionProviderKeyState {
    keys: HashMap<ProviderIdentity, SessionProviderKey>,
    revoked: HashMap<ProviderIdentity, HashSet<String>>,
}

#[derive(Debug)]
struct SessionProviderKey {
    endpoint: String,
    credential: Credential,
    source_revision: Option<String>,
}

impl SessionProviderKeys {
    pub fn insert(
        &self,
        identity: ProviderIdentity,
        endpoint: String,
        credential: Credential,
        source_revision: Option<String>,
    ) -> bool {
        let mut state = self.0.write();
        if let Some(revision) = &source_revision
            && state
                .revoked
                .get(&identity)
                .is_some_and(|set| set.contains(revision))
        {
            return false;
        }
        state.keys.insert(
            identity,
            SessionProviderKey {
                endpoint,
                credential,
                source_revision,
            },
        );
        true
    }

    pub fn remove(&self, identity: &ProviderIdentity) {
        self.0.write().keys.remove(identity);
    }

    pub fn revoke(&self, identity: &ProviderIdentity, revision: String) -> bool {
        let mut state = self.0.write();
        let cleared = state
            .keys
            .get(identity)
            .and_then(|key| key.source_revision.as_ref())
            == Some(&revision);
        state
            .revoked
            .entry(identity.clone())
            .or_default()
            .insert(revision);
        if cleared {
            state.keys.remove(identity);
        }
        cleared
    }

    pub fn for_each_secret(&self, mut visit: impl FnMut(&str)) {
        for key in self.0.read().keys.values() {
            visit(key.credential.expose_secret());
        }
    }
}

impl Config {
    fn with_session_provider_key<T>(
        &self,
        identity: &ProviderIdentity,
        read: impl FnOnce(&SessionProviderKey) -> Option<T>,
    ) -> Option<T> {
        self.verify_provider_identity(identity).ok()?;
        if self.should_skip_secret_store_for_provider(identity) {
            return None;
        }
        let endpoint = self.base_url_for_route(identity);
        self.session_provider_keys
            .0
            .read()
            .keys
            .get(identity)
            .filter(|key| key.endpoint == endpoint)
            .and_then(read)
    }

    pub fn session_provider_api_key(&self, identity: &ProviderIdentity) -> Option<String> {
        self.with_session_provider_key(identity, |key| {
            Some(key.credential.expose_secret().to_string())
        })
    }

    pub fn session_provider_key_revision(&self, identity: &ProviderIdentity) -> Option<String> {
        self.with_session_provider_key(identity, |key| key.source_revision.clone())
    }

    pub fn retain_compatible_session_keys(&self) {
        self.session_provider_keys
            .0
            .write()
            .keys
            .retain(|identity, key| {
                self.verify_provider_identity(identity).is_ok()
                    && !self.should_skip_secret_store_for_provider(identity)
                    && self.base_url_for_route(identity) == key.endpoint
            });
    }
}
