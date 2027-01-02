use super::{
    AccountClient, CloudClient, CloudRequest, CloudTransport, DEFAULT_API_BASE, HttpMethod,
};
use anyhow::{Result, anyhow, bail};

impl AccountClient {
    pub fn refresh_plugin_policy(
        profile: Option<&str>,
        organization: &str,
        account: &str,
        install: impl FnOnce(&[u8]) -> Result<u64>,
        invalidate: impl FnOnce() -> Result<()>,
    ) -> Result<u64> {
        let account_client = Self::new(profile, Some(DEFAULT_API_BASE))
            .map_err(|_| anyhow!("The Codewhale account service is unavailable."))?;
        if account_client.api_base != DEFAULT_API_BASE {
            bail!("Plugin policy requires the Codewhale account service.");
        }
        deliver(
            &account_client.client(),
            organization,
            account,
            install,
            invalidate,
        )
    }
}

pub(super) fn deliver<T: CloudTransport>(
    client: &CloudClient<'_, T>,
    organization: &str,
    account: &str,
    install: impl FnOnce(&[u8]) -> Result<u64>,
    invalidate: impl FnOnce() -> Result<()>,
) -> Result<u64> {
    if !organization
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        || organization.len() > 128
        || !organization
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._:".contains(&byte))
    {
        bail!("Invalid organization in the plugin policy enrollment.");
    }
    let signed_out = || anyhow!("Sign in with the account enrolled for this plugin policy.");
    let snapshot = client.account_store.snapshot().map_err(|_| signed_out())?;
    let stored = snapshot
        .load()
        .map_err(|_| signed_out())?
        .ok_or_else(signed_out)?;
    if stored.api_base != DEFAULT_API_BASE
        || account.is_empty()
        || stored.bundle.user.as_ref().map(|user| user.id.as_str()) != Some(account)
    {
        return Err(signed_out());
    }
    let response = client
        .transport
        .execute(CloudRequest {
            method: HttpMethod::Get,
            path: format!("/api/organizations/{organization}/plugin-policy"),
            bearer: Some(stored.bundle.access_token),
            body: None,
        })
        .map_err(|_| anyhow!("Could not retrieve the organization plugin policy."))?;
    client.account_store.with_transaction(|transaction| -> Result<u64> {
        if !transaction.matches(&snapshot) {
            bail!("The account session changed during the plugin policy refresh.");
        }
        match response.status {
            200 if response.body.len() <= 256 * 1024 => install(&response.body),
            401 | 403 | 404 | 410 => {
                invalidate()?;
                bail!("The organization plugin policy is no longer available. Cached access was withdrawn.");
            }
            _ => bail!("The account service did not return a usable plugin policy."),
        }
    })
}
