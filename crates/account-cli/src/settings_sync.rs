use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use clap::{Args, ValueEnum};
use codewhale_config::ConfigStore;
use codewhale_secrets::account::{
    AccountSessionSnapshot, AccountSessionState, AccountSessionStore,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    CLOUD_API_BASE_ENV, CloudArgs, CloudClient, CloudCommand, CloudRequest, CloudResponse,
    CloudTransport, DEFAULT_API_BASE, HttpMethod, ReqwestTransport, account_api_base,
    cloud_session_secrets, machine, normalized_profile, printable, printable_max,
    validate_api_base,
};

mod plan;
mod record;
mod wire;

use plan::Plan;
use record::{Consent, SyncState, Waiting};
pub(crate) use wire::{ENGINE_SETTINGS_PATH, MAX_ANSWER_BYTES, Precondition};
pub use wire::{SyncRefusal, is_plain_model};

const CHANGED_MEANWHILE: &str = "Settings sync changed in another window, so this stopped here and changed nothing more. Try again.";

#[derive(Debug, Args)]
pub(crate) struct TransferArgs {
    #[arg(
        long,
        help = "Show exactly what would change without changing anything"
    )]
    dry_run: bool,
    #[arg(
        long,
        conflicts_with = "dry_run",
        help = "Skip the question. Provider and account changes are still asked"
    )]
    yes: bool,
}

#[derive(Debug, Args)]
pub(crate) struct SyncArgs {
    #[arg(value_enum, help = "Turn settings sync on or off")]
    switch: SyncSwitch,
    #[arg(
        long,
        help = "Skip the question. Provider and account changes are still asked"
    )]
    yes: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum SyncSwitch {
    On,
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncedModel {
    pub provider: String,
    pub model: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum PortablePreference {
    Recommended {},
    LatestFamily { model_family: String },
    Pinned { model: String },
}

impl PortablePreference {
    pub fn value(&self) -> &str {
        match self {
            Self::Recommended {} => "recommended",
            Self::LatestFamily { model_family } => model_family,
            Self::Pinned { model } => model,
        }
    }
}

pub type ModelPreferences = std::collections::BTreeMap<String, PortablePreference>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncedSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_preferences: Option<ModelPreferences>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<SyncedModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_models: Option<Vec<SyncedModel>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncedField {
    Theme,
    Language,
    DefaultModel,
    PinnedModels,
    ModelPreferences,
}

impl SyncedField {
    const ALL: [Self; 5] = [
        Self::Theme,
        Self::Language,
        Self::DefaultModel,
        Self::PinnedModels,
        Self::ModelPreferences,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::Language => "language",
            Self::DefaultModel => "default model",
            Self::ModelPreferences => "model preferences",
            Self::PinnedModels => "pinned models",
        }
    }
}

impl SyncedSettings {
    fn has(&self, field: SyncedField) -> bool {
        match field {
            SyncedField::Theme => self.theme.is_some(),
            SyncedField::Language => self.language.is_some(),
            SyncedField::DefaultModel => self.default_model.is_some(),
            SyncedField::PinnedModels => self.pinned_models.is_some(),
            SyncedField::ModelPreferences => self.model_preferences.is_some(),
        }
    }

    fn same(&self, field: SyncedField, other: &Self) -> bool {
        match field {
            SyncedField::Theme => self.theme == other.theme,
            SyncedField::Language => self.language == other.language,
            SyncedField::DefaultModel => self.default_model == other.default_model,
            SyncedField::PinnedModels => self.pinned_models == other.pinned_models,
            SyncedField::ModelPreferences => self.model_preferences == other.model_preferences,
        }
    }

    fn copy(&mut self, field: SyncedField, other: &Self) {
        match field {
            SyncedField::Theme => self.theme.clone_from(&other.theme),
            SyncedField::Language => self.language.clone_from(&other.language),
            SyncedField::DefaultModel => self.default_model.clone_from(&other.default_model),
            SyncedField::PinnedModels => self.pinned_models.clone_from(&other.pinned_models),
            SyncedField::ModelPreferences => {
                self.model_preferences.clone_from(&other.model_preferences)
            }
        }
    }

    fn clear(&mut self, field: SyncedField) {
        self.copy(field, &Self::default());
    }

    fn is_empty(&self) -> bool {
        SyncedField::ALL.iter().all(|field| !self.has(*field))
    }

    fn describe(&self, field: SyncedField) -> String {
        let model = |entry: &SyncedModel| {
            format!(
                "{} from {}",
                printable(&entry.model),
                printable(&entry.provider)
            )
        };
        match field {
            SyncedField::Theme => self.theme.as_deref().map(printable),
            SyncedField::Language => self.language.as_deref().map(printable),
            SyncedField::DefaultModel => self.default_model.as_ref().map(model),
            SyncedField::ModelPreferences => self.model_preferences.as_ref().map(|choices| {
                choices
                    .iter()
                    .map(|(provider, choice)| {
                        format!(
                            "{} {}",
                            printable(provider),
                            match choice {
                                PortablePreference::Recommended {} => "recommended".to_owned(),
                                PortablePreference::Pinned { model } =>
                                    format!("pinned {}", printable(model)),
                                PortablePreference::LatestFamily { model_family } =>
                                    format!("latest {}", printable(model_family)),
                            }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            }),
            SyncedField::PinnedModels => self.pinned_models.as_ref().and_then(|pins| {
                (!pins.is_empty()).then(|| pins.iter().map(model).collect::<Vec<_>>().join(", "))
            }),
        }
        .unwrap_or_else(|| "not set".to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldBack {
    CustomTheme,
    UnknownTheme,
    BackgroundColor,
    UnknownLanguage,
    CustomProvider,
    UnavailableModel,
}

impl HeldBack {
    const fn reason(self) -> &'static str {
        match self {
            Self::CustomTheme => "it is a theme file on this computer",
            Self::UnknownTheme => "this version of Codewhale does not have that theme",
            Self::BackgroundColor => "this computer has its own background color",
            Self::UnknownLanguage => "this version of Codewhale does not have that language",
            Self::CustomProvider => "its provider has a custom address or headers here",
            Self::UnavailableModel => "that provider or model name cannot be shared",
        }
    }
}

pub type HeldBackField = (SyncedField, HeldBack);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComputerView {
    pub settings: SyncedSettings,
    pub unchosen: Vec<SyncedField>,
    pub unproven: Vec<SyncedField>,
    pub held_back: Vec<HeldBackField>,
    pub provider: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UsableHere {
    pub settings: SyncedSettings,
    pub held_back: Vec<HeldBackField>,
}

pub trait ComputerSettings {
    fn state_path(&self) -> Result<PathBuf>;
    fn read(&self) -> Result<ComputerView>;
    fn usable(&self, account: &SyncedSettings) -> Result<UsableHere>;
    fn apply(&self, changes: &SyncedSettings) -> Result<()>;
}

fn account_hash(account_id: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"codewhale-engine-settings-account-v1\0");
    digest.update(account_id.as_bytes());
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn stored_account_id(snapshot: &AccountSessionSnapshot) -> Result<Option<String>> {
    Ok(snapshot
        .load()?
        .and_then(|stored| stored.bundle.user)
        .map(|user| user.id.trim().to_string())
        .filter(|id| !id.is_empty()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Pull,
    Push,
    Both,
}

pub fn run_with_settings(
    args: CloudArgs,
    profile: Option<&str>,
    config: &mut ConfigStore,
    computer: &dyn ComputerSettings,
) -> Result<()> {
    if !matches!(
        args.command,
        CloudCommand::Pull(_) | CloudCommand::Push(_) | CloudCommand::Sync(_)
    ) {
        return super::run(args, profile, config);
    }
    let requested_base = machine::resolve_api_base(
        args.api_base.as_deref(),
        std::env::var(machine::MACHINE_API_BASE_ENV).ok().as_deref(),
        std::env::var(CLOUD_API_BASE_ENV).ok().as_deref(),
        DEFAULT_API_BASE,
    );
    let api_base = validate_api_base(&requested_base)?;
    let transport = ReqwestTransport::new(api_base.url.clone())?;
    let secrets = cloud_session_secrets()?;
    let profile = normalized_profile(profile);
    let client = CloudClient::new(&transport, &secrets, &profile, &api_base.display);
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
    let mut input = io::BufReader::new(io::stdin());
    run_command(
        args.command,
        interactive.then_some(&mut input as &mut dyn BufRead),
        &client,
        &api_base.display,
        machine::MachineKeyEnv::from_process_env().is_present(),
        computer,
        &mut io::stdout().lock(),
    )
}

fn run_command<T: CloudTransport>(
    command: CloudCommand,
    input: Option<&mut dyn BufRead>,
    client: &CloudClient<'_, T>,
    api_base: &str,
    machine_key: bool,
    computer: &dyn ComputerSettings,
    out: &mut dyn Write,
) -> Result<()> {
    let (direction, dry_run, yes) = match command {
        CloudCommand::Pull(args) => (Direction::Pull, args.dry_run, args.yes),
        CloudCommand::Push(args) => (Direction::Push, args.dry_run, args.yes),
        CloudCommand::Sync(args) if args.switch == SyncSwitch::Off => {
            return turn_off(computer, out);
        }
        CloudCommand::Sync(args) => (Direction::Both, false, args.yes),
        _ => bail!("This is not a settings command"),
    };
    if machine_key {
        bail!(
            "Settings sync needs your own sign-in, and CODEWHALE_API_KEY is set. Unset it and try again. Nothing was changed."
        );
    }
    if api_base != DEFAULT_API_BASE {
        bail!("Settings sync works only with the standard Codewhale service. Nothing was changed.");
    }
    transfer(direction, dry_run, yes, input, client, computer, out)
}

fn turn_off(computer: &dyn ComputerSettings, out: &mut dyn Write) -> Result<()> {
    let path = computer.state_path()?;
    SyncState::under_lock(&path, || {
        let mut state = SyncState::load(&path).unwrap_or_else(|_| SyncState::unreadable());
        state.turn_off();
        state.save(&path)
    })?;
    writeln!(
        out,
        "Settings sync is off. Your settings here and in your account stay as they are."
    )?;
    Ok(())
}

fn transfer<T: CloudTransport>(
    direction: Direction,
    dry_run: bool,
    yes: bool,
    mut input: Option<&mut dyn BufRead>,
    client: &CloudClient<'_, T>,
    computer: &dyn ComputerSettings,
    out: &mut dyn Write,
) -> Result<()> {
    let path = computer.state_path()?;
    let known = SyncState::load(&path)?;
    let view = computer.read()?;
    let session = client.account_store.snapshot()?;
    if session.requires_device_enrollment() {
        bail!(SyncRefusal::DeviceSession);
    }
    let account_id = match stored_account_id(&session)? {
        Some(id) => id,
        None => client.me()?.id,
    };
    let account = account_hash(&account_id);
    let (response, session) =
        client.execute_authenticated_snapshot(HttpMethod::Get, ENGINE_SETTINGS_PATH, None)?;
    if stored_account_id(&session)?.as_deref() != Some(account_id.as_str()) {
        bail!("The signed-in account changed, so nothing was changed. Try again.");
    }
    let (remote, precondition) = wire::read_record(&response)?.into_parts();
    let usable = computer.usable(&remote)?;

    let switched = known.belongs_to_another(&account);
    let mut state = if switched {
        known.for_another_account()
    } else {
        known.clone()
    };
    let mut plan = match direction {
        Direction::Pull => Plan::pull(&view, &usable),
        Direction::Push => Plan::push(&view, &remote, &usable, &state),
        Direction::Both => Plan::merge(&view, &usable, &state),
    };
    write_preview(out, direction, &view, &remote, &usable, &plan)?;
    let asks_about_the_rest = direction == Direction::Push && !yes && !dry_run && input.is_some();
    if !plan.left_out.is_empty() && !asks_about_the_rest {
        writeln!(
            out,
            "To save these, run `codewhale account push` without --yes and say yes to each."
        )?;
    }
    if dry_run {
        writeln!(out, "This was a preview. Nothing was changed.")?;
        return Ok(());
    }

    if switched
        && !ask(
            out,
            &mut input,
            if known.account_unknown {
                "Codewhale no longer knows which account this computer synced its settings with. Use them with this account?"
            } else {
                "This computer last synced its settings with a different Codewhale account. Use them with this account instead?"
            },
        )?
    {
        writeln!(out, "Nothing was changed.")?;
        return Ok(());
    }
    if !(plan.to_computer.is_empty() && plan.to_account.is_empty())
        && !yes
        && !ask(out, &mut input, "Make these changes?")?
    {
        writeln!(out, "Nothing was changed.")?;
        return Ok(());
    }
    if asks_about_the_rest {
        for field in std::mem::take(&mut plan.left_out) {
            let question = format!(
                "Save {} {} to your account anyway?",
                field.label(),
                printable_max(&view.settings.describe(field), 4_000)
            );
            if ask(out, &mut input, &question)? {
                plan.to_account.copy(field, &view.settings);
                if field == SyncedField::DefaultModel {
                    state.picked_model.clone_from(&view.settings.default_model);
                }
            }
        }
    }
    let offered = plan.offered.take();
    if let Some(offered) = offered.as_ref() {
        if input.is_some()
            && ask(
                out,
                &mut input,
                &format!(
                    "Your account uses {} from {}. Switch new sessions on this computer to that provider?",
                    printable(&offered.model),
                    printable(&offered.provider)
                ),
            )?
        {
            plan.to_computer.default_model = Some(offered.clone());
        } else {
            writeln!(out, "The provider on this computer stays as it is.")?;
        }
    }

    if computer.read()? != view {
        bail!(
            "Settings on this computer changed in the meantime, so nothing was changed. Try again."
        );
    }
    if SyncState::load(&path)? != known {
        bail!(CHANGED_MEANWHILE);
    }
    let mut remote_view = usable.settings.clone();
    if !plan.to_account.is_empty() {
        let document = plan.document(&remote, &usable);
        save_to_account(
            client.transport,
            &client.account_store,
            &session,
            &document,
            precondition,
        )?;
        remote_view = plan.remote_view(&usable);
        writeln!(out, "Saved to your account.")?;
    }
    let mut now_here = view.settings.clone();
    for field in SyncedField::ALL {
        if plan.to_computer.has(field) {
            if field == SyncedField::ModelPreferences {
                now_here
                    .model_preferences
                    .get_or_insert_with(Default::default)
                    .extend(
                        plan.to_computer
                            .model_preferences
                            .clone()
                            .unwrap_or_default(),
                    );
            } else {
                now_here.copy(field, &plan.to_computer);
            }
        }
    }

    state.account = Some(account);
    state.waiting = None;
    state.settle_matching(&now_here, &remote_view);
    if offered.is_some() && plan.to_computer.default_model.is_none() {
        state.settle(SyncedField::DefaultModel, &now_here, &remote_view);
    }
    for field in &plan.disagree {
        state.settle(*field, &now_here, &remote_view);
    }
    if direction == Direction::Both {
        state.consent = Consent::On;
    }
    let recorded = known.replace_with(&path, &state, || {
        if plan.to_computer.is_empty() {
            return Ok(());
        }
        computer.apply(&plan.to_computer)
    })?;
    if !recorded {
        bail!(CHANGED_MEANWHILE);
    }
    if !plan.to_computer.is_empty() {
        writeln!(
            out,
            "Changed on this computer. A model or language change starts with your next session."
        )?;
    }
    match direction {
        Direction::Both => writeln!(
            out,
            "Settings sync is on. To turn it off, run `codewhale account sync off`."
        )?,
        _ if plan.to_computer.is_empty() && plan.to_account.is_empty() => {
            writeln!(out, "Nothing needed to change.")?;
        }
        _ => {}
    }
    Ok(())
}

fn ask(out: &mut dyn Write, input: &mut Option<&mut dyn BufRead>, question: &str) -> Result<bool> {
    let Some(input) = input.as_deref_mut() else {
        bail!("{question} This needs an answer in a terminal. Nothing was changed.");
    };
    write!(out, "{question} [y/N] ")?;
    out.flush()?;
    let mut answer = String::new();
    input.read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

fn write_preview(
    out: &mut dyn Write,
    direction: Direction,
    view: &ComputerView,
    remote: &SyncedSettings,
    usable: &UsableHere,
    plan: &Plan,
) -> Result<()> {
    if !plan.to_computer.is_empty() {
        writeln!(out, "On this computer:")?;
        for field in SyncedField::ALL {
            if plan.to_computer.has(field) {
                let before = if view.held_back.iter().any(|(held, _)| *held == field)
                    && !view.settings.has(field)
                {
                    "a choice only this computer has".to_string()
                } else {
                    view.settings.describe(field)
                };
                write_change(out, field, &before, &plan.to_computer.describe(field))?;
            }
        }
    }
    if !plan.to_account.is_empty() {
        writeln!(out, "In your account:")?;
        let document = plan.document(remote, usable);
        for field in SyncedField::ALL {
            if plan.to_account.has(field) {
                write_change(
                    out,
                    field,
                    &remote.describe(field),
                    &document.describe(field),
                )?;
            }
        }
    }
    if let Some(offered) = plan.offered.as_ref() {
        writeln!(
            out,
            "Your account uses {} from {}. That is a different provider, so it is asked separately.",
            printable(&offered.model),
            printable(&offered.provider)
        )?;
    }
    for field in &plan.disagree {
        writeln!(
            out,
            "Different in both places, left alone: {} is {} here and {} in your account. Use `codewhale account pull` or `codewhale account push` to choose.",
            field.label(),
            view.settings.describe(*field),
            usable.settings.describe(*field)
        )?;
    }
    for field in &plan.left_out {
        let known = if *field == SyncedField::PinnedModels {
            &usable.settings
        } else {
            remote
        };
        writeln!(
            out,
            "Left out: {} is {} here and {} in your account. Codewhale cannot tell whether you chose it.",
            field.label(),
            printable_max(&view.settings.describe(*field), 4_000),
            printable_max(&known.describe(*field), 4_000)
        )?;
    }
    let mut held: Vec<HeldBackField> = Vec::new();
    if direction != Direction::Pull {
        held.extend(&view.held_back);
    }
    if direction != Direction::Push {
        held.extend(&usable.held_back);
    }
    held.dedup();
    for (field, why) in held {
        writeln!(
            out,
            "Left out: {}, because {}.",
            field.label(),
            why.reason()
        )?;
    }
    if plan.is_empty() {
        writeln!(out, "No settings to change.")?;
    }
    Ok(())
}

fn write_change(out: &mut dyn Write, field: SyncedField, before: &str, after: &str) -> Result<()> {
    writeln!(
        out,
        "  {}: {} -> {}",
        field.label(),
        printable_max(before, 4_000),
        printable_max(after, 4_000)
    )?;
    Ok(())
}

fn save_to_account<T: CloudTransport>(
    transport: &T,
    store: &AccountSessionStore,
    session: &AccountSessionSnapshot,
    document: &SyncedSettings,
    precondition: Precondition,
) -> Result<()> {
    if store.snapshot()?.fingerprint() != session.fingerprint() {
        bail!("The signed-in account changed, so nothing was changed. Try again.");
    }
    let bearer = session
        .load()?
        .map(|stored| stored.bundle.access_token)
        .ok_or(SyncRefusal::SignedOut)?;
    let request = CloudRequest {
        method: HttpMethod::Put,
        path: ENGINE_SETTINGS_PATH.into(),
        bearer: Some(bearer),
        body: Some(wire::document_body(document)?),
    };
    let response = transport
        .execute_if(request, precondition)
        .context(SyncRefusal::Unconfirmed)?;
    wire::confirm_saved(&response).map_err(Into::into)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackgroundSync {
    Ask { account: String },
    Done(SyncNews),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncNews {
    pub waiting: bool,
    pub offered: Option<SyncedModel>,
    pub disagree: bool,
}

pub fn background_allowed() -> bool {
    !machine::MachineKeyEnv::from_process_env().is_present()
        && account_api_base(None).is_ok_and(|base| base == DEFAULT_API_BASE)
}

pub fn check_in_background(
    profile: Option<&str>,
    computer: &dyn ComputerSettings,
) -> Result<Option<BackgroundSync>> {
    if !background_allowed() {
        return Ok(None);
    }
    let store = AccountSessionStore::new(
        cloud_session_secrets()?,
        Some(&normalized_profile(profile)),
        DEFAULT_API_BASE,
    );
    let transport = ReqwestTransport::new(validate_api_base(DEFAULT_API_BASE)?.url)?;
    background_with(&transport, &store, computer, Utc::now())
}

fn background_with<T: CloudTransport>(
    transport: &T,
    store: &AccountSessionStore,
    computer: &dyn ComputerSettings,
    now: DateTime<Utc>,
) -> Result<Option<BackgroundSync>> {
    let path = computer.state_path()?;
    let known = SyncState::load(&path)?;
    if known.consent == Consent::Off {
        return Ok(None);
    }
    let session = store.snapshot()?;
    let Some((account, bearer)) = plain_session(&session, now)? else {
        return Ok(None);
    };
    if known.belongs_to_another(&account) {
        return Ok(None);
    }
    let view = computer.read()?;
    let response = transport.execute(CloudRequest {
        method: HttpMethod::Get,
        path: ENGINE_SETTINGS_PATH.into(),
        bearer: Some(bearer),
        body: None,
    })?;
    let Ok(record) = wire::read_record(&response) else {
        return Ok(None);
    };
    if store.snapshot()?.fingerprint() != session.fingerprint() {
        return Ok(None);
    }
    let (remote, precondition) = record.into_parts();
    let usable = computer.usable(&remote)?;
    let plan = Plan::merge(&view, &usable, &known);
    if known.consent == Consent::NotAsked {
        return Ok((!plan.is_empty()).then_some(BackgroundSync::Ask { account }));
    }

    if !plan.to_account.is_empty() && SyncState::load(&path)? != known {
        return Ok(None);
    }
    let mut state = known.clone();
    state.account = Some(account);
    let mut remote_view = usable.settings.clone();
    if !plan.to_account.is_empty()
        && save_to_account(
            transport,
            store,
            &session,
            &plan.document(&remote, &usable),
            precondition,
        )
        .is_ok()
    {
        remote_view = plan.remote_view(&usable);
    }
    state.settle_matching(&view.settings, &remote_view);
    for field in &plan.disagree {
        state.settle(*field, &view.settings, &remote_view);
    }
    if plan.offered.is_some() {
        state.settle(SyncedField::DefaultModel, &view.settings, &remote_view);
    }
    state.waiting = (!plan.to_computer.is_empty()).then(|| Waiting {
        before: view.settings.clone(),
        after: plan.to_computer.clone(),
    });
    if !known.replace_with(&path, &state, || Ok(()))? {
        return Ok(None);
    }
    Ok(Some(BackgroundSync::Done(SyncNews {
        waiting: state.waiting.is_some() && state.waiting != known.waiting,
        offered: plan.offered,
        disagree: !plan.disagree.is_empty(),
    })))
}

fn plain_session(
    session: &AccountSessionSnapshot,
    now: DateTime<Utc>,
) -> Result<Option<(String, String)>> {
    if session.requires_device_enrollment()
        || session.runtime_info_at(now)?.state != AccountSessionState::Authenticated
    {
        return Ok(None);
    }
    let Some(id) = stored_account_id(session)? else {
        return Ok(None);
    };
    Ok(session
        .load()?
        .map(|stored| (account_hash(&id), stored.bundle.access_token)))
}

pub fn answer_question(computer: &dyn ComputerSettings, account: &str, yes: bool) -> Result<bool> {
    let path = computer.state_path()?;
    SyncState::under_lock(&path, || {
        let mut state = SyncState::load(&path)?;
        if state.belongs_to_another(account) {
            return Ok(false);
        }
        if !yes {
            state.turn_off();
            state.save(&path)?;
        } else if state.consent == Consent::NotAsked {
            state.consent = Consent::On;
            state.account = Some(account.to_string());
            state.save(&path)?;
        }
        Ok(state.consent == Consent::On)
    })
}

pub fn remember_picked_model(computer: &dyn ComputerSettings, model: SyncedModel) -> Result<()> {
    if !is_plain_model(&model) {
        return Ok(());
    }
    let path = computer.state_path()?;
    SyncState::under_lock(&path, || {
        let mut state = SyncState::load(&path)?;
        let dropped = state
            .waiting
            .as_mut()
            .and_then(|waiting| waiting.after.default_model.take());
        if dropped.is_none() && state.picked_model.as_ref() == Some(&model) {
            return Ok(());
        }
        state.picked_model = Some(model);
        state.save(&path)
    })
}

pub fn changes_are_waiting(computer: &dyn ComputerSettings) -> Result<bool> {
    Ok(SyncState::load(&computer.state_path()?)?.waiting.is_some())
}

pub fn apply_waiting(profile: Option<&str>, computer: &dyn ComputerSettings) -> Result<bool> {
    if !changes_are_waiting(computer)? || !background_allowed() {
        return Ok(false);
    }
    let store = AccountSessionStore::new(
        cloud_session_secrets()?,
        Some(&normalized_profile(profile)),
        DEFAULT_API_BASE,
    );
    apply_waiting_with(&store, computer)
}

fn apply_waiting_with(
    store: &AccountSessionStore,
    computer: &dyn ComputerSettings,
) -> Result<bool> {
    let path = computer.state_path()?;
    let account = stored_account_id(&store.snapshot()?)?.map(|id| account_hash(&id));
    SyncState::under_lock(&path, || {
        let mut state = SyncState::load(&path)?;
        let Some(waiting) = state.waiting.take() else {
            return Ok(false);
        };
        if state.consent != Consent::On || account.is_none() || account != state.account {
            return Ok(false);
        }
        let changes = still_wanted(computer, &waiting)?;
        if !changes.is_empty() {
            computer.apply(&changes)?;
            for field in SyncedField::ALL {
                if changes.has(field) {
                    if field == SyncedField::ModelPreferences {
                        let delta = changes.model_preferences.clone().unwrap_or_default();
                        let mut local = state.computer.clone();
                        let mut remote = state.remote.clone();
                        local
                            .model_preferences
                            .get_or_insert_with(Default::default)
                            .extend(delta.clone());
                        remote
                            .model_preferences
                            .get_or_insert_with(Default::default)
                            .extend(delta);
                        state.settle(field, &local, &remote);
                    } else {
                        state.settle(field, &changes, &changes);
                    }
                }
            }
        }
        state.save(&path)?;
        Ok(!changes.is_empty())
    })
}

fn still_wanted(computer: &dyn ComputerSettings, waiting: &Waiting) -> Result<SyncedSettings> {
    let view = computer.read()?;
    let usable = computer.usable(&waiting.after)?;
    let mut changes = usable.settings;
    for field in SyncedField::ALL {
        if field == SyncedField::ModelPreferences {
            if let Some(choices) = &mut changes.model_preferences {
                choices.retain(|key, _| {
                    view.settings
                        .model_preferences
                        .as_ref()
                        .and_then(|map| map.get(key))
                        == waiting
                            .before
                            .model_preferences
                            .as_ref()
                            .and_then(|map| map.get(key))
                });
                if choices.is_empty() {
                    changes.model_preferences = None;
                }
            }
            continue;
        }
        let held = usable.held_back.iter().any(|(held, _)| *held == field)
            || (field != SyncedField::PinnedModels
                && view.held_back.iter().any(|(held, _)| *held == field));
        if held || !view.settings.same(field, &waiting.before) {
            changes.clear(field);
        }
    }
    if changes
        .default_model
        .as_ref()
        .is_some_and(|model| view.provider.as_deref() != Some(model.provider.as_str()))
    {
        changes.default_model = None;
    }
    Ok(changes)
}

#[cfg(test)]
mod tests;
