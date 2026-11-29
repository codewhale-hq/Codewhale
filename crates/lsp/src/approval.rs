//! Per-folder approval of the language servers a person has agreed to run.
//!
//! A language server is a program that analyses the project, and doing so can
//! run the project's own build scripts, plugins or toolchain files outside the
//! sandbox. It therefore starts only in a folder the person trusted
//! permanently, and only for a server they approved for that folder. The
//! approval is a receipt in the user's own config, bound to the exact command
//! line, so changing the configured server needs a new approval.

use std::path::Path;

use codewhale_config::CustomLspDef;
use codewhale_runtime::config as user_config;

use crate::LspConfig;
use crate::registry::Language;

pub const NOT_APPROVED_PREFIX: &str = "language server not approved";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSpec {
    pub key: String,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
}

impl ServerSpec {
    #[must_use]
    pub fn built_in(config: &LspConfig, language: Language) -> Option<Self> {
        let (command, args) = config.resolve_command(language)?;
        Some(Self {
            key: language.as_key().to_owned(),
            name: language.as_key().to_owned(),
            command,
            args,
        })
    }

    #[must_use]
    pub fn custom(extension: &str, def: &CustomLspDef) -> Option<Self> {
        let extension = extension.to_ascii_lowercase();
        let safe = !extension.is_empty()
            && extension.len() <= 32
            && extension.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_+-".contains(&byte)
            });
        safe.then(|| Self {
            key: format!("custom_{extension}"),
            name: extension,
            command: def.command.clone(),
            args: def.args.clone(),
        })
    }

    #[must_use]
    pub fn digest(&self) -> String {
        let mut canonical = format!("codewhale-lsp-approval-v1;{}:{};", self.key.len(), self.key);
        for part in std::iter::once(&self.command).chain(&self.args) {
            canonical.push_str(&format!("{}:{};", part.len(), part));
        }
        codewhale_runtime::hashing::sha256_hex(canonical.as_bytes())
    }

    #[must_use]
    pub fn command_line(&self) -> String {
        std::iter::once(self.command.as_str())
            .chain(self.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn receipt_key(&self) -> String {
        user_config::lsp_receipt_key(&self.key)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Approved,
    FolderNotTrusted,
    NotApproved,
}

#[must_use]
pub fn gate(workspace: &Path, spec: &ServerSpec) -> Gate {
    if !user_config::is_workspace_trusted(workspace) {
        return Gate::FolderNotTrusted;
    }
    match user_config::project_receipt_for_workspace(workspace, &spec.receipt_key()) {
        Some(receipt) if receipt == spec.digest() => Gate::Approved,
        _ => Gate::NotApproved,
    }
}

#[must_use]
pub fn refusal_message(spec: &ServerSpec, gate: Gate) -> String {
    let reason = match gate {
        Gate::Approved => return String::new(),
        Gate::FolderNotTrusted => {
            "this folder is not permanently trusted, so no language server may start in it"
        }
        Gate::NotApproved => {
            "the person using this session has not approved it for this folder, or its configured command changed since they did"
        }
    };
    format!(
        "{NOT_APPROVED_PREFIX}: `{}` ({}) cannot start because {reason}. Tell the user that they can allow it by running `/lsp approve {}` in the Codewhale terminal app; do not try to start it or approve it yourself.",
        spec.command_line(),
        spec.name,
        spec.name,
    )
}

#[must_use]
pub fn refusal_notice(spec: &ServerSpec, gate: Gate) -> String {
    let reason = match gate {
        Gate::Approved => return String::new(),
        Gate::FolderNotTrusted => "this folder is not permanently trusted",
        Gate::NotApproved => "it is not approved for this folder",
    };
    format!(
        "Language server `{}` did not start because {reason}, so its diagnostics are off. Run `/lsp approve {}` to allow it, or `/lsp status` to see all servers.",
        spec.command_line(),
        spec.name,
    )
}

pub fn approve(workspace: &Path, spec: &ServerSpec) -> Result<(), String> {
    if !user_config::is_workspace_trusted(workspace) {
        return Err(
            "Trust this folder permanently first: accept the trust prompt, or run `/trust on --save`. A session-only trust does not allow language servers."
                .to_owned(),
        );
    }
    user_config::save_workspace_project_receipt(workspace, &spec.receipt_key(), &spec.digest())
        .map(|_| ())
        .map_err(|_| "Could not save the approval in your user config.".to_owned())
}

pub fn revoke(workspace: &Path, spec: &ServerSpec) -> Result<bool, String> {
    user_config::clear_workspace_project_receipt(workspace, &spec.receipt_key())
        .map_err(|_| "Could not update the approval in your user config.".to_owned())
}

#[must_use]
pub fn configured_servers(config: &LspConfig) -> Vec<ServerSpec> {
    let mut servers: Vec<ServerSpec> = Language::BUILT_IN
        .iter()
        .filter_map(|language| ServerSpec::built_in(config, *language))
        .collect();
    let mut custom: Vec<_> = config.custom.iter().collect();
    custom.sort_by(|left, right| left.0.cmp(right.0));
    servers.extend(
        custom
            .into_iter()
            .filter(|(extension, _)| {
                crate::registry::detect_language(Path::new(&format!("x.{extension}")))
                    == Language::Other
            })
            .filter_map(|(extension, def)| ServerSpec::custom(extension, def)),
    );
    servers
}

pub fn resolve_names(config: &LspConfig, names: &[&str]) -> Result<Vec<ServerSpec>, String> {
    let servers = configured_servers(config);
    let mut chosen: Vec<ServerSpec> = Vec::new();
    for name in names {
        let wanted = name.trim().to_ascii_lowercase();
        let Some(spec) = servers.iter().find(|spec| spec.name == wanted) else {
            let known = servers
                .iter()
                .map(|spec| spec.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "No configured language server is named `{name}`. Choose from: {known}."
            ));
        };
        if !chosen.contains(spec) {
            chosen.push(spec.clone());
        }
    }
    Ok(chosen)
}

#[must_use]
pub fn render_status(config: Option<&LspConfig>, workspace: &Path) -> String {
    let Some(config) = config else {
        return "Language servers are off: your config has no `[lsp]` table, so none will start. Add one (see `config.example.toml`), then approve each server with `/lsp approve <name>`.".to_owned();
    };
    if !config.enabled {
        return "Language servers are off: `[lsp] enabled = false` in your config. Remove that line or set it to true to use them.".to_owned();
    }
    let trusted = user_config::is_workspace_trusted(workspace);
    let mut out = String::from(
        "Language servers are configured. A server starts only in a permanently trusted folder, and only after you approve it here.\n\n",
    );
    out.push_str(&format!(
        "Folder trust: {}\n\n",
        if trusted {
            "saved (permanent)"
        } else {
            "not saved; accept the trust prompt or run `/trust on --save`"
        }
    ));
    for spec in configured_servers(config) {
        let state = match gate(workspace, &spec) {
            Gate::Approved => "approved".to_owned(),
            Gate::FolderNotTrusted => "blocked (folder not trusted)".to_owned(),
            Gate::NotApproved => format!("not approved; run `/lsp approve {}`", spec.name),
        };
        out.push_str(&format!(
            "  {:<12} {:<44} {state}\n",
            spec.name,
            spec.command_line()
        ));
    }
    out.push_str("\nUse `/lsp approve <name>` to allow a server in this folder and `/lsp revoke <name>` to withdraw it.");
    out
}

#[must_use]
pub fn approval_explanation(specs: &[ServerSpec]) -> String {
    let mut out = String::from(
        "Approving a language server lets Codewhale start it in this folder whenever the model reads code or an edit finishes. It runs as you, outside the sandbox, with the folder as its root. To analyse the project it may run code the folder defines, such as build scripts, plugins, toolchain or package-manager configuration, and a later `git pull` can change what that code does. Approve only folders you trust.\n\n",
    );
    for spec in specs {
        out.push_str(&format!("  {}: {}\n", spec.name, spec.command_line()));
    }
    out
}
