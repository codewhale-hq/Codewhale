use anyhow::{Result, anyhow};
use clap::Subcommand;
use codewhale_account_cli::AccountClient;
use codewhale_plugins::context::HostEnvironment;
use codewhale_plugins::managed_policy::{
    SIGNED_POLICY_FILE_NAME, install_signed_policy, invalidate_signed_policy,
    signed_policy_enrollment,
};

#[derive(Subcommand, Debug, Clone)]
pub(super) enum PluginsCommand {
    #[command(flatten)]
    Author(super::plugin_cli::AuthorCommand),
    #[command(about = "Refresh the signed plugin policy for the enrolled account and organization")]
    RefreshPolicy {
        #[arg(long, help = "Print the installed policy revision as JSON")]
        json: bool,
    },
    #[command(
        about = "Inspect plugin status and diagnostics",
        visible_alias = "list"
    )]
    Status {
        #[arg(value_name = "NAME")]
        name: Option<String>,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Show a plugin's capability review without prompting or trusting")]
    Show {
        #[arg(value_name = "NAME", help = "Plugin bundle name")]
        name: String,
        #[arg(long, help = "Print the review as JSON")]
        json: bool,
    },
    #[command(
        about = "Install a local, GitHub or version-pinned npm plugin bundle without trusting or enabling it"
    )]
    Install {
        #[arg(value_name = "SPEC")]
        spec: String,
        #[arg(long, help = "Print the result as JSON")]
        json: bool,
    },
    #[command(
        about = "Review or install a third-party plugin package (currently: DeepSeek Harness `dsh`)"
    )]
    Import {
        #[command(subcommand)]
        command: super::PluginImportCommand,
    },
    #[command(about = "Update an installed user-scope plugin bundle from its recorded source")]
    Update {
        #[arg(value_name = "NAME", help = "Plugin bundle name")]
        name: String,
        #[arg(long, help = "Print the result as JSON")]
        json: bool,
    },
    #[command(
        about = "Uninstall an installed user-scope plugin bundle (disables it first if enabled)"
    )]
    Uninstall {
        #[arg(value_name = "NAME", help = "Plugin bundle name")]
        name: String,
        #[arg(long, short = 'y', help = "Skip the confirmation prompt")]
        yes: bool,
        #[arg(long, help = "Print the result as JSON; requires --yes")]
        json: bool,
    },
    #[command(about = "Restore an eligible reviewed plugin snapshot")]
    Restage {
        #[arg(value_name = "NAME")]
        name: String,
        #[arg(long)]
        json: bool,
    },
    #[command(
        about = "Show a plugin's capability review, or trust the exact content a review token names",
        long_about = "Without --review-token, prints the capability review and its bundle review token and changes nothing; in a terminal it then asks whether to trust. With --review-token, trusts only if the bundle review token still matches the installed content and capability set. That token ties trust to the exact content; it is not a record that anyone read the review, and it is not the host-service review token, which this command never asks for. A trust made with --yes is recorded as the command line, and an answered prompt as you. When the process carries the agent's mark (CODEWHALE_AGENT_PROJECT, set on every command the agent runs), the trust is the agent's, for that project only, and only for a plugin installed from a folder inside it. Trust never enables the plugin."
    )]
    Trust {
        #[arg(value_name = "NAME", help = "Plugin bundle name")]
        name: String,
        #[arg(
            long,
            value_name = "TOKEN",
            help = "The bundle review token (<content-hash>.<capability-hash>) printed by the review; trust is refused if the content or capability set has changed"
        )]
        review_token: Option<String>,
        #[arg(
            long,
            short = 'y',
            help = "Skip the confirmation prompt; needs --review-token"
        )]
        yes: bool,
        #[arg(long, help = "Print the review or the result as JSON; never prompts")]
        json: bool,
    },
    #[command(about = "Enable a trusted plugin")]
    Enable {
        #[arg(value_name = "NAME", help = "Plugin bundle name")]
        name: String,
        #[arg(long, help = "Print the result as JSON")]
        json: bool,
    },
    #[command(about = "Disable a plugin; its trust is kept")]
    Disable {
        #[arg(value_name = "NAME", help = "Plugin bundle name")]
        name: String,
        #[arg(long, help = "Print the result as JSON")]
        json: bool,
    },
    #[command(about = "Revoke a plugin's trust; it stays inactive until reviewed again")]
    Revoke {
        #[arg(value_name = "NAME", help = "Plugin bundle name")]
        name: String,
        #[arg(long, help = "Print the result as JSON")]
        json: bool,
    },
}

pub(super) fn refresh_policy(
    registry: &codewhale_plugins::PluginRegistry,
    explicit_profile: Option<&str>,
    environment: &HostEnvironment,
    json: bool,
) -> Result<()> {
    let path = registry
        .managed_policy_path()
        .ok_or_else(|| anyhow!("The host has no managed plugin policy path."))?;
    let (organization, account) = signed_policy_enrollment(path).map_err(anyhow::Error::msg)?;
    let profile = explicit_profile
        .map(str::to_owned)
        .or_else(|| environment.var("CODEWHALE_PROFILE").ok())
        .or_else(|| environment.var("DEEPSEEK_PROFILE").ok());
    let revision = AccountClient::refresh_plugin_policy(
        profile.as_deref(),
        &organization,
        &account,
        |bytes| install_signed_policy(path, bytes).map_err(anyhow::Error::msg),
        || invalidate_signed_policy(path).map_err(anyhow::Error::msg),
    )?;
    if json {
        println!("{}", serde_json::json!({"revision": revision}));
    } else {
        println!("{SIGNED_POLICY_FILE_NAME} v{revision}");
    }
    Ok(())
}
