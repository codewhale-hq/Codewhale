//! Trust tiers of the extension host.
//!
//! Each plugin and the built-in host run in separate processes, with two
//! tiers of authority:
//!
//! * **Plugin** (tier 1): reviewed third-party plugins. Owner ids are the
//!   plugin ids discovery builds (`<scope>/<12 hex>/<name>`). This is the only
//!   tier serves reviewed third-party code independently of the selected
//!   builtin MCP protocol backend.
//! * **Builtin** (tier 0): Codewhale's own host code, so that it never shares
//!   a process with third-party code. Owner ids are `host:<module>`. A module
//!   is admitted by a row of [`BUILTIN_MODULES`], which pins the SHA-256 of its
//!   source and names each of its tools with the approval the core gives it
//!   (`Auto` or `Required`). The table is Rust data: nothing a module says
//!   about itself can lower its approval, and a tool the table does not list is
//!   `Required`.
//!
//! The two id spaces cannot meet. A plugin id starts with a scope name and a
//! manifest name cannot hold `:`, so discovery never builds a `host:` id;
//! [`HostTier::check_owner_id`] is the one place that says so, and the owner
//! registry refuses a `host:` id on the plugin tier and any other id on the
//! builtin tier (`OwnerRegistry::begin_owner`).
//!
//! Production pins the MCP SDK module, activated only when a selected Host
//! stdio connection asks for it. Plugin-tier frames cannot use proc/* or mcp/*.
//! Rust owns launch, exact operation tickets, credentials and decision keys;
//! the builtin is a protocol owner, not an execution or approval authority.
//! The pinned digest detects changed bytes; it does not sandbox code already
//! executing as the current OS user. Sources are embedded and materialized at
//! `<bundle dir>/builtin/<module>.mjs` with the host's notices.

use std::path::Path;

pub use codewhale_plugins::host_services::PluginCohort;

use super::protocol::DshService;
use crate::tools::spec::ApprovalRequirement;

/// Every tier-0 owner id starts with this: `host:<module>`.
pub const HOST_OWNER_PREFIX: &str = "host:";

/// Which trust tier something belongs to. Also the wire value
/// of `host/hello.tier` and of a method's tier allow-list
/// (`protocol::MethodSpec::tiers`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum HostTier {
    /// Codewhale's own host code (tier 0).
    Builtin,
    /// Reviewed third-party plugins (tier 1).
    Plugin,
}

impl HostTier {
    /// Plugin first for ordinary extension discovery; builtin stays separate.
    pub const ALL: [Self; 2] = [Self::Plugin, Self::Builtin];

    /// The value of `--tier=` and of the data directory's name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::Plugin => "plugin",
        }
    }

    /// The argument the core launches this tier's host with.
    #[must_use]
    pub fn argv_flag(self) -> String {
        format!("--tier={}", self.name())
    }

    /// How diagnostics and errors name this tier's host process.
    #[must_use]
    pub fn host_label(self) -> &'static str {
        match self {
            Self::Builtin => "built-in plugin host",
            Self::Plugin => "plugin host",
        }
    }

    /// The tier an owner id belongs to. Total: the id decides.
    #[must_use]
    pub fn of_owner_id(owner_id: &str) -> Self {
        if owner_id.starts_with(HOST_OWNER_PREFIX) {
            Self::Builtin
        } else {
            Self::Plugin
        }
    }

    /// Whether `owner_id` may be an owner on this tier, or why not.
    pub fn check_owner_id(self, owner_id: &str) -> Result<(), String> {
        match self {
            Self::Plugin if owner_id.starts_with(HOST_OWNER_PREFIX) => Err(format!(
                "`{owner_id}` is in the built-in host namespace (`{HOST_OWNER_PREFIX}<module>`); a plugin id can never use it"
            )),
            Self::Plugin => Ok(()),
            Self::Builtin => match owner_id.strip_prefix(HOST_OWNER_PREFIX) {
                Some(module) if valid_module_id(module) => Ok(()),
                _ => Err(format!(
                    "`{owner_id}` is not a built-in host module id: the built-in tier takes only `{HOST_OWNER_PREFIX}<module>` (a lower-case module name of letters, digits and `-`)"
                )),
            },
        }
    }
}

/// Which host process something belongs to. Every plugin runs in a process of
/// its own ([`Self::Owner`]), so the process a call arrives from names the
/// plugin that made it. [`Self::Plugin`] is the class of processes one kind of
/// approval covers; no plugin code runs in it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HostCohort {
    Builtin,
    Plugin(PluginCohort),
    Owner {
        cohort: PluginCohort,
        plugin_id: String,
        plugin_name: String,
    },
}

impl HostCohort {
    pub const BUILTIN: Self = Self::Builtin;

    #[must_use]
    pub fn reviewed() -> Self {
        Self::Plugin(PluginCohort::Reviewed)
    }

    #[must_use]
    pub fn agent(workspace: impl AsRef<Path>) -> Self {
        Self::Plugin(PluginCohort::agent(workspace))
    }

    #[must_use]
    pub fn from_plugin_cohort(cohort: PluginCohort) -> Self {
        match cohort {
            PluginCohort::Reviewed => Self::Plugin(PluginCohort::Reviewed),
            PluginCohort::Agent { workspace } => Self::agent(workspace),
        }
    }

    /// The process of one plugin approved as `cohort` says.
    #[must_use]
    pub fn owner(cohort: PluginCohort, plugin_id: &str, plugin_name: &str) -> Self {
        Self::Owner {
            cohort: match cohort {
                PluginCohort::Reviewed => PluginCohort::Reviewed,
                PluginCohort::Agent { workspace } => PluginCohort::agent(workspace),
            },
            plugin_id: plugin_id.to_string(),
            plugin_name: plugin_name.to_string(),
        }
    }

    /// The approval class this process belongs to.
    #[must_use]
    pub fn class(&self) -> Self {
        match self {
            Self::Owner { cohort, .. } => Self::Plugin(cohort.clone()),
            other => other.clone(),
        }
    }

    #[must_use]
    pub fn tier(&self) -> HostTier {
        match self {
            Self::Builtin => HostTier::Builtin,
            Self::Plugin(_) | Self::Owner { .. } => HostTier::Plugin,
        }
    }

    #[must_use]
    pub fn is_builtin(&self) -> bool {
        matches!(self, Self::Builtin)
    }

    #[must_use]
    pub fn is_reviewed(&self) -> bool {
        matches!(self.plugin_cohort(), Some(PluginCohort::Reviewed))
    }

    #[must_use]
    pub fn is_agent(&self) -> bool {
        matches!(self.plugin_cohort(), Some(PluginCohort::Agent { .. }))
    }

    /// Whether `other` is this process, or one of the class this names.
    #[must_use]
    pub fn covers(&self, other: &Self) -> bool {
        self == other || (matches!(self, Self::Plugin(_)) && other.class() == *self)
    }

    /// Whether this process may hold an owner called `plugin_id`.
    #[must_use]
    pub fn admits_owner(&self, plugin_id: &str) -> bool {
        match self {
            Self::Owner { plugin_id: own, .. } => own == plugin_id,
            Self::Builtin | Self::Plugin(_) => true,
        }
    }

    #[must_use]
    pub fn host_label(&self) -> &'static str {
        self.tier().host_label()
    }

    #[must_use]
    pub fn plugin_cohort(&self) -> Option<&PluginCohort> {
        match self {
            Self::Plugin(cohort) | Self::Owner { cohort, .. } => Some(cohort),
            Self::Builtin => None,
        }
    }

    #[must_use]
    pub fn agent_workspace(&self) -> Option<&str> {
        match self.plugin_cohort() {
            Some(PluginCohort::Agent { workspace }) => Some(workspace.as_str()),
            _ => None,
        }
    }
}

impl From<PluginCohort> for HostCohort {
    fn from(cohort: PluginCohort) -> Self {
        Self::from_plugin_cohort(cohort)
    }
}

impl From<&HostCohort> for HostCohort {
    fn from(cohort: &HostCohort) -> Self {
        cohort.clone()
    }
}

impl std::fmt::Display for HostCohort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let class = |cohort: &PluginCohort| match cohort {
            PluginCohort::Reviewed => "reviewed".to_string(),
            PluginCohort::Agent { workspace } => format!("agent:{workspace}"),
        };
        match self {
            Self::Builtin => write!(f, "builtin"),
            Self::Plugin(cohort) => write!(f, "{}", class(cohort)),
            Self::Owner {
                cohort, plugin_id, ..
            } => write!(f, "{}:{plugin_id}", class(cohort)),
        }
    }
}

/// `^[a-z][a-z0-9-]{0,63}$`: a module name is also a file name and a
/// directory name, so it is as plain as one.
fn valid_module_id(module: &str) -> bool {
    let mut chars = module.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_lowercase())
        && module.len() <= 64
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// One tool of a built-in module and the approval the core gives it: `Auto` or
/// `Required` (the core's own [`ApprovalRequirement`]; [`tool_approval`] reads
/// anything but `Auto` as `Required`). Only this table can say `Auto`.
#[derive(Debug)]
pub struct Tier0Tool {
    pub name: &'static str,
    pub approval: ApprovalRequirement,
}

/// One built-in host module: Codewhale's own code, pinned.
#[derive(Debug)]
pub struct BuiltinModule {
    /// The module name; its owner id is `host:<id>`.
    pub id: &'static str,
    /// SHA-256 (lower-case hex) of the module's source file, as the host
    /// build records it in `dist/builtin-modules.json`. The core refuses to
    /// activate a file with any other digest.
    pub source_sha256: &'static str,
    pub tools: &'static [Tier0Tool],
    pub services: &'static [DshService],
}

impl BuiltinModule {
    /// The owner id this module activates under.
    #[must_use]
    pub fn owner_id(&self) -> String {
        format!("{HOST_OWNER_PREFIX}{}", self.id)
    }
}

/// The built-in modules the core pins. MCP is started only by the explicit
/// Host SDK backend. The host build records the same digest; the drift
/// test refuses any row/file mismatch.
pub static BUILTIN_MODULES: &[BuiltinModule] = &[
    BuiltinModule {
        id: "harness",
        source_sha256: "8fc9d68b0523d9f039cfbc855d45f9b1a646fe3403211dd28fb3032f97c453c4",
        tools: &[],
        services: &[],
    },
    BuiltinModule {
        id: "mcp",
        source_sha256: "c644ff09fe3cdaf2a8389d97eb035adaf2516e0e0a5a090105194716cef2703b",
        tools: &[],
        services: &[],
    },
    BuiltinModule {
        id: "creator",
        source_sha256: "f84f8afa3d2683df058e7f773aee71392dfc2eaff36b2a73d97ae305cd795d5d",
        tools: &[
            Tier0Tool {
                name: "cordis_inspect_list",
                approval: ApprovalRequirement::Auto,
            },
            Tier0Tool {
                name: "cordis_inspect_query",
                approval: ApprovalRequirement::Auto,
            },
            Tier0Tool {
                name: "plugin_manager",
                approval: ApprovalRequirement::Required,
            },
        ],
        services: &[DshService::Plugins],
    },
];

/// The approval for `tool` of the module that owns `owner_id`, from `modules`
/// and nowhere else: `Auto` only where a row says so, `Required` for a module
/// or tool the table does not list and for any row that says anything else.
#[must_use]
pub fn tool_approval(modules: &[BuiltinModule], owner_id: &str, tool: &str) -> ApprovalRequirement {
    let listed = owner_id
        .strip_prefix(HOST_OWNER_PREFIX)
        .and_then(|module_id| modules.iter().find(|module| module.id == module_id))
        .and_then(|module| module.tools.iter().find(|listed| listed.name == tool));
    match listed {
        Some(Tier0Tool {
            approval: ApprovalRequirement::Auto,
            ..
        }) => ApprovalRequirement::Auto,
        _ => ApprovalRequirement::Required,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// The host build (`extension-host/build.mjs`) writes the digest of every
    /// built-in module's source to `dist/builtin-modules.json`; the Rust table
    /// must say exactly the same, both ways: a module with no row, a row with
    /// no module and a changed source all fail here. Same pattern as the
    /// generated-protocol drift test in `protocol/tests.rs`, except the build
    /// is the source of truth, so the fix is to update the table.
    #[test]
    fn table_matches_the_host_build() {
        let built: serde_json::Value = serde_json::from_str(include_str!(
            "../../extension-host/dist/builtin-modules.json"
        ))
        .expect("dist/builtin-modules.json is JSON");
        let built: BTreeMap<String, String> = built["modules"]
            .as_object()
            .expect("`modules` is an object")
            .iter()
            .map(|(id, digest)| (id.clone(), digest.as_str().expect("a digest").to_string()))
            .collect();
        let table: BTreeMap<String, String> = BUILTIN_MODULES
            .iter()
            .map(|module| (module.id.to_string(), module.source_sha256.to_string()))
            .collect();
        assert_eq!(
            table.len(),
            BUILTIN_MODULES.len(),
            "BUILTIN_MODULES lists a module twice"
        );
        assert_eq!(
            table, built,
            "BUILTIN_MODULES and crates/engine/extension-host/dist/builtin-modules.json disagree. \
             Rebuild the host (`npm run build` in crates/engine/extension-host) and make the table \
             list exactly the modules and digests the build recorded."
        );
    }

    #[test]
    fn every_row_is_well_formed() {
        for module in BUILTIN_MODULES {
            assert!(valid_module_id(module.id), "{}", module.id);
            assert!(
                module.source_sha256.len() == 64
                    && module
                        .source_sha256
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "{}: not a lower-case SHA-256",
                module.id
            );
            assert_eq!(HostTier::of_owner_id(&module.owner_id()), HostTier::Builtin);
        }
    }

    #[test]
    fn the_two_id_spaces_cannot_meet() {
        assert!(
            HostTier::Plugin
                .check_owner_id("user/0123456789ab/demo")
                .is_ok()
        );
        assert!(HostTier::Plugin.check_owner_id("a").is_ok());
        assert!(HostTier::Builtin.check_owner_id("host:mcp").is_ok());
        for host_id in ["host:mcp", "host:", "host:evil name"] {
            let refused = HostTier::Plugin.check_owner_id(host_id).unwrap_err();
            assert!(
                refused.contains("a plugin id can never use it"),
                "{refused}"
            );
        }
        for id in [
            "user/0123456789ab/demo",
            "mcp",
            "host",
            "host:",
            "host:UPPER",
            "host:../x",
            "host:a/b",
            "HOST:mcp",
        ] {
            let refused = HostTier::Builtin.check_owner_id(id).unwrap_err();
            assert!(
                refused.contains("not a built-in host module id"),
                "{id}: {refused}"
            );
        }
        assert_eq!(HostTier::of_owner_id("host:mcp"), HostTier::Builtin);
        assert_eq!(
            HostTier::of_owner_id("user/0123456789ab/demo"),
            HostTier::Plugin
        );
    }

    #[test]
    fn a_tier_zero_tool_is_required_unless_the_table_says_otherwise() {
        const TOOLS: &[Tier0Tool] = &[
            Tier0Tool {
                name: "open",
                approval: ApprovalRequirement::Auto,
            },
            Tier0Tool {
                name: "write",
                approval: ApprovalRequirement::Required,
            },
            Tier0Tool {
                name: "suggest",
                approval: ApprovalRequirement::Suggest,
            },
        ];
        let table = [BuiltinModule {
            id: "demo",
            source_sha256: "0000000000000000000000000000000000000000000000000000000000000000",
            tools: TOOLS,
            services: &[],
        }];
        assert_eq!(
            tool_approval(&table, "host:demo", "open"),
            ApprovalRequirement::Auto
        );
        assert_eq!(
            tool_approval(&table, "host:demo", "write"),
            ApprovalRequirement::Required
        );
        // Only `Auto` lowers anything: any other row reads as `Required`.
        assert_eq!(
            tool_approval(&table, "host:demo", "suggest"),
            ApprovalRequirement::Required
        );
        // Unlisted tool, unlisted module, and an id that is not tier 0 at all.
        assert_eq!(
            tool_approval(&table, "host:demo", "other"),
            ApprovalRequirement::Required
        );
        assert_eq!(
            tool_approval(&table, "host:other", "open"),
            ApprovalRequirement::Required
        );
        assert_eq!(
            tool_approval(&table, "demo", "open"),
            ApprovalRequirement::Required
        );
        assert_eq!(
            tool_approval(&[], "host:demo", "open"),
            ApprovalRequirement::Required
        );
    }

    #[test]
    fn only_the_creator_row_names_a_service() {
        let with_services: Vec<&str> = BUILTIN_MODULES
            .iter()
            .filter(|module| !module.services.is_empty())
            .map(|module| module.id)
            .collect();
        assert_eq!(with_services, ["creator"]);
        assert_eq!(
            BUILTIN_MODULES
                .iter()
                .find(|module| module.id == "creator")
                .map(|module| module.services),
            Some(&[DshService::Plugins][..])
        );
    }
}

#[cfg(test)]
#[path = "creator_tests.rs"]
mod creator_tests;
