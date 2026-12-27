use super::*;
use codewhale_config::descriptors::defaults::DEFAULT_STEPFUN_PLAN_BASE_URL;
use zeroize::Zeroizing;

mod prompt;

pub(super) const PATH: &str = "/api/account/model-credentials";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Directory {
    account_id: String,
    enabled: bool,
    supported_providers: Vec<String>,
    credentials: Vec<Receipt>,
}

#[derive(Deserialize)]
struct Saved {
    credential: Receipt,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    id: String,
    provider: String,
    status: String,
    credential_revision: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Save<'a> {
    expected_account_id: &'a str,
    provider: &'a str,
    label: &'a str,
    secret: &'a str,
    idempotency_key: String,
}

struct Choice {
    kind: ProviderKind,
    provider: &'static str,
    label: &'static str,
}

fn choice(config: &ConfigStore, kind: ProviderKind) -> Option<Choice> {
    let row = config.config.providers.for_provider(kind);
    if kind == ProviderKind::OpenaiCodex
        || row.auth_mode.as_deref() != Some("api_key")
        || row.external_credentials.is_some()
        || row.oauth_credential_generation.is_some()
        || row.api_key.is_some()
        || row.api_key_env.is_some()
        || row.mode.is_some()
        || row.auth.is_some()
        || row.path_suffix.is_some()
        || row.allow_insecure_http == Some(true)
        || !row.http_headers.is_empty()
        || row.insecure_skip_tls_verify == Some(true)
    {
        return None;
    }
    let default = kind.provider().default_base_url();
    let route = row
        .base_url
        .as_deref()
        .unwrap_or(default)
        .trim_end_matches('/');
    let provider = if kind == ProviderKind::Stepfun && route == DEFAULT_STEPFUN_PLAN_BASE_URL {
        "stepfun-plan"
    } else if default.starts_with("https://") && route == default.trim_end_matches('/') {
        kind.as_str()
    } else {
        return None;
    };
    let label = provider_label(provider);
    Some(Choice {
        kind,
        provider,
        label,
    })
}

pub fn provider_label(provider: &str) -> &str {
    match provider {
        "stepfun-plan" => "Step Plan",
        "stepfun" => "Step API (pay as you go)",
        "opencode-go" => "OpenCode Go",
        _ => ProviderKind::parse_config_identity(provider)
            .map(|kind| kind.provider().display_name())
            .unwrap_or(provider),
    }
}

pub(super) fn same_slot(a: &str, b: &str) -> bool {
    a == b
        || matches!(
            (a, b),
            ("stepfun", "stepfun-plan") | ("stepfun-plan", "stepfun")
        )
}

pub(super) fn usable_providers(listing: serde_json::Value, account: &str) -> Option<Vec<String>> {
    let directory = serde_json::from_value::<Directory>(listing)
        .ok()
        .filter(|directory| directory.account_id == account)?;
    if !directory.enabled {
        return Some(Vec::new());
    }
    let usable = directory
        .credentials
        .into_iter()
        .filter(|saved| {
            saved.valid()
                && saved.status == "active"
                && directory.supported_providers.contains(&saved.provider)
        })
        .map(|saved| saved.provider)
        .collect();
    Some(usable)
}

fn verified<T: CloudTransport>(
    client: &CloudClient<'_, T>,
    account: &str,
) -> Result<AccountSessionSnapshot> {
    let snapshot = client.account_store.snapshot()?;
    let stored = snapshot.load()?.context("Sign in again")?;
    if stored.api_base != DEFAULT_API_BASE
        || stored.bundle.user.as_ref().map(|u| u.id.as_str()) != Some(account)
        || stored
            .bundle
            .session
            .as_ref()
            .is_none_or(|s| s.id.is_empty())
    {
        bail!("Account changed");
    }
    Ok(snapshot)
}

fn valid_identifier(value: &str, prefix: &str) -> bool {
    value.strip_prefix(prefix).is_some_and(|id| {
        id.len() == 32
            && id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    })
}

impl Receipt {
    fn valid(&self) -> bool {
        valid_identifier(&self.id, "mcred_")
            && valid_identifier(&self.credential_revision, "mrev_")
            && !self.provider.is_empty()
            && self.provider.len() <= 96
            && self
                .provider
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            && matches!(self.status.as_str(), "active" | "revoked")
    }
}

fn post<T: CloudTransport>(
    client: &CloudClient<'_, T>,
    account: &str,
    known: &AccountSessionSnapshot,
    path: String,
    body: Vec<u8>,
    status: u16,
) -> Result<Receipt> {
    let stored = verified(client, account)?;
    if stored.fingerprint() != known.fingerprint() {
        bail!("Account changed");
    }
    let reply = client.transport.execute(CloudRequest {
        method: HttpMethod::Post,
        path,
        body: Some(body),
        bearer: Some(stored.load()?.context("Sign in again")?.bundle.access_token),
    })?;
    let saved: Saved = expect_json(reply, &[status])?;
    if !saved.credential.valid() {
        bail!("Unconfirmed credential");
    }
    Ok(saved.credential)
}

pub(super) fn offer<T: CloudTransport>(
    client: &CloudClient<'_, T>,
    account: &str,
    config: &ConfigStore,
    secrets: &Secrets,
    reader: &mut impl io::BufRead,
    out: &mut impl Write,
) -> Result<()> {
    if !account
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-_.:@".contains(&b))
        || !account
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || account.len() > 160
    {
        bail!("Invalid account");
    }
    let global = codewhale_config::credentials::credential_metadata_store(config)?;
    let config = global.as_ref().unwrap_or(config);
    let mut choices = ProviderKind::all()
        .iter()
        .filter_map(|&kind| choice(config, kind))
        .collect::<Vec<_>>();
    let known = verified(client, account)?;
    let response = client.transport.execute(CloudRequest {
        method: HttpMethod::Get,
        path: PATH.into(),
        body: None,
        bearer: Some(known.load()?.context("Sign in again")?.bundle.access_token),
    })?;
    let directory: Directory = expect_json(response, &[200])?;
    if directory.account_id != account {
        bail!("Account changed");
    }
    if !directory.credentials.iter().all(Receipt::valid) {
        bail!("Invalid credential metadata");
    }
    choices.retain(|choice| {
        directory
            .supported_providers
            .iter()
            .any(|id| id == choice.provider)
            && !directory
                .credentials
                .iter()
                .any(|c| c.status != "revoked" && same_slot(&c.provider, choice.provider))
    });
    let active = directory
        .credentials
        .iter()
        .filter(|c| c.status == "active")
        .collect::<Vec<_>>();
    if !active.is_empty() {
        let entries = active
            .iter()
            .map(|c| {
                let suffix = &c.id[c.id.len() - 6..];
                let duplicate = active
                    .iter()
                    .any(|other| other.id != c.id && other.id.ends_with(suffix));
                let id = if duplicate { c.id.as_str() } else { suffix };
                format!("{} ({id})", provider_label(&c.provider))
            })
            .collect::<Vec<_>>();
        match prompt::manage(
            reader,
            out,
            account,
            &entries,
            directory.enabled && !choices.is_empty(),
        )? {
            prompt::Manage::Skip => return Ok(()),
            prompt::Manage::Continue => {}
            prompt::Manage::Remove(index) => {
                let row = active[index];
                let receipt = post(
                    client,
                    account,
                    &known,
                    format!("{PATH}/{}/revoke", row.id),
                    json_body(&serde_json::json!({"expectedRevision":row.credential_revision}))?,
                    200,
                )?;
                if receipt.id != row.id
                    || receipt.status != "revoked"
                    || receipt.provider != row.provider
                    || receipt.credential_revision != row.credential_revision
                {
                    bail!("Removal unconfirmed");
                }
                writeln!(
                    out,
                    "Removed {} from your account for future sessions.",
                    provider_label(&row.provider)
                )?;
                let provider = match row.provider.as_str() {
                    "stepfun-plan" => "stepfun",
                    other => other,
                };
                writeln!(
                    out,
                    "To clear all sessions on a running computer, use one of its conversations."
                )?;
                writeln!(
                    out,
                    "codewhale dispatch --thread CONVERSATION_ID --clear-key {provider}"
                )?;
                return Ok(());
            }
        }
    }
    if !directory.enabled {
        writeln!(out, "Saving new cloud keys is unavailable.")?;
        return Ok(());
    }
    if choices.is_empty() {
        writeln!(
            out,
            "No supported saved keys to add. Browser sign-ins and environment variables stay local."
        )?;
        return Ok(());
    }
    let labels = choices.iter().map(|c| c.label).collect::<Vec<_>>();
    let selected = prompt::choose(reader, out, account, &labels)?;
    for i in selected {
        let row = &choices[i];
        let current = verified(client, account)?;
        if current.fingerprint() != known.fingerprint() {
            bail!("Account changed");
        }
        let fresh = ConfigStore::load(Some(config.path().to_path_buf()))?;
        if choice(&fresh, row.kind).map(|c| c.provider) != Some(row.provider) {
            bail!("Provider settings changed");
        }
        let Some(key) = secrets
            .get(row.kind.secret_store_slot())?
            .map(Zeroizing::new)
        else {
            writeln!(out, "{} has no saved local key. Skipped.", row.label)?;
            continue;
        };
        validate_api_key(&key)?;
        let generation = directory
            .credentials
            .iter()
            .filter(|c| c.provider == row.provider)
            .count();
        let body = json_body(&Save {
            expected_account_id: account,
            provider: row.provider,
            label: row.label,
            secret: &key,
            idempotency_key: format!("cli-save-{}-{generation}", row.provider),
        })?;
        let receipt = post(client, account, &known, PATH.into(), body, 201)?;
        if receipt.provider != row.provider || receipt.status != "active" {
            bail!("Unconfirmed credential");
        }
        writeln!(out, "Your account now has a saved {} key.", row.label)?;
    }
    Ok(())
}
