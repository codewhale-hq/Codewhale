use super::*;

const STATE_VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Consent {
    #[default]
    NotAsked,
    On,
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Waiting {
    pub(super) before: SyncedSettings,
    pub(super) after: SyncedSettings,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SyncState {
    pub(super) version: u8,
    pub(super) consent: Consent,
    #[serde(default)]
    pub(super) turned_off: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) account: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) account_unknown: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) picked_model: Option<SyncedModel>,
    #[serde(default)]
    pub(super) settled: Vec<SyncedField>,
    #[serde(default)]
    pub(super) computer: SyncedSettings,
    #[serde(default)]
    pub(super) remote: SyncedSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) waiting: Option<Waiting>,
}

impl Default for SyncState {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            consent: Consent::NotAsked,
            turned_off: 0,
            account: None,
            account_unknown: false,
            picked_model: None,
            settled: Vec::new(),
            computer: SyncedSettings::default(),
            remote: SyncedSettings::default(),
            waiting: None,
        }
    }
}

impl SyncState {
    pub(super) fn load(path: &Path) -> Result<Self> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => {
                return Err(error).context("Could not read the settings sync record");
            }
        };
        let state: Self = serde_json::from_slice(&bytes).map_err(|_| {
            anyhow!(
                "The settings sync record on this computer is damaged, so nothing was changed. Run `codewhale account sync off` to start over."
            )
        })?;
        if state.version != STATE_VERSION {
            bail!(
                "The settings sync record was written by a different version of Codewhale, so nothing was changed. Run `codewhale account sync off` to start over."
            );
        }
        Ok(state)
    }

    pub(super) fn unreadable() -> Self {
        Self {
            account_unknown: true,
            ..Self::default()
        }
    }

    pub(super) fn save(&self, path: &Path) -> Result<()> {
        codewhale_config::persistence::atomic_write_json(path, self)
            .context("Could not save the settings sync record")
    }

    pub(super) fn under_lock<T>(path: &Path, work: impl FnOnce() -> Result<T>) -> Result<T> {
        codewhale_config::with_config_write_lock(path, |_| work())
    }

    pub(super) fn replace_with(
        &self,
        path: &Path,
        next: &Self,
        before_saving: impl FnOnce() -> Result<()>,
    ) -> Result<bool> {
        Self::under_lock(path, || {
            if Self::load(path)? != *self {
                return Ok(false);
            }
            before_saving()?;
            if next != self {
                next.save(path)?;
            }
            Ok(true)
        })
    }

    pub(super) fn turn_off(&mut self) {
        self.consent = Consent::Off;
        self.turned_off = self.turned_off.wrapping_add(1);
        self.waiting = None;
    }

    pub(super) fn belongs_to_another(&self, account: &str) -> bool {
        self.account_unknown
            || self
                .account
                .as_deref()
                .is_some_and(|bound| bound != account)
    }

    pub(super) fn for_another_account(&self) -> Self {
        Self {
            consent: match self.consent {
                Consent::On => Consent::NotAsked,
                kept => kept,
            },
            turned_off: self.turned_off,
            picked_model: self.picked_model.clone(),
            ..Self::default()
        }
    }

    pub(super) fn settle(
        &mut self,
        field: SyncedField,
        computer: &SyncedSettings,
        remote: &SyncedSettings,
    ) {
        if !self.settled.contains(&field) {
            self.settled.push(field);
        }
        self.computer.copy(field, computer);
        self.remote.copy(field, remote);
    }

    pub(super) fn settle_matching(&mut self, computer: &SyncedSettings, remote: &SyncedSettings) {
        for field in SyncedField::ALL {
            if computer.has(field) && computer.same(field, remote) {
                self.settle(field, computer, remote);
            } else if field == SyncedField::ModelPreferences
                && let (Some(local), Some(account)) =
                    (&computer.model_preferences, &remote.model_preferences)
            {
                for (key, preference) in local {
                    if account.get(key) != Some(preference) {
                        continue;
                    }
                    if !self.settled.contains(&field) {
                        self.settled.push(field);
                    }
                    for side in [&mut self.computer, &mut self.remote] {
                        side.model_preferences
                            .get_or_insert_with(Default::default)
                            .insert(key.clone(), preference.clone());
                    }
                }
            }
        }
    }
}
