use anyhow::{Result, ensure};
use clap::Subcommand;
use codewhale_plugins::install::author::{self, Operation};
use std::path::PathBuf;

#[derive(Subcommand, Debug, Clone)]
pub(super) enum PluginImportCommand {
    #[command(
        about = "Review a DeepSeek Harness package, or approve and install an exact reviewed content hash"
    )]
    Dsh {
        #[arg(
            value_name = "ARGS",
            required = true,
            num_args = 1..=3,
            help = "<package-dir> to review, or `approve <package-dir> <content-hash>` to install"
        )]
        args: Vec<String>,
        #[arg(long, help = "Print the review or install result as JSON")]
        json: bool,
    },
}

#[derive(clap::Args, Debug, Clone)]
pub(super) struct Bundle {
    #[arg(value_name = "DIR", default_value = ".")]
    directory: PathBuf,
    #[arg(long, help = "Print compact JSON")]
    json: bool,
}

#[derive(Subcommand, Debug, Clone)]
pub(super) enum AuthorCommand {
    #[command(about = "Create a plugin with a sample skill and evaluation in a new folder")]
    Init {
        #[arg(value_name = "DIR")]
        directory: PathBuf,
        #[arg(long, help = "Print compact JSON")]
        json: bool,
    },
    #[command(about = "Check a local manifest and list its capabilities")]
    Validate(Bundle),
    #[command(about = "Reload and check a local bundle after edits without activating it")]
    Dev {
        #[command(flatten)]
        bundle: Bundle,
        #[arg(long, help = "Check once and exit")]
        once: bool,
    },
    #[command(about = "Check the archive, load its skills and run any bundled evaluations offline")]
    Test(Bundle),
    #[command(about = "Check loaded skill text against plugin.eval.json offline")]
    Eval(Bundle),
    #[command(about = "Create a verified tar.gz archive outside the plugin folder")]
    Pack {
        #[command(flatten)]
        bundle: Bundle,
        #[arg(short, long, value_name = "FILE")]
        output: Option<PathBuf>,
    },
    #[command(about = "Preview the archive and digest locally. Uploading is unavailable")]
    Publish {
        #[command(flatten)]
        bundle: Bundle,
        #[arg(long, help = "Required. Preview files without uploading")]
        dry_run: bool,
    },
}

impl AuthorCommand {
    fn operation(self) -> Result<(Bundle, Operation, bool)> {
        Ok(match self {
            Self::Init { directory, json } => (Bundle { directory, json }, Operation::Init, false),
            Self::Validate(bundle) => (bundle, Operation::Validate, false),
            Self::Dev { bundle, once } => (bundle, Operation::Test, !once),
            Self::Test(bundle) => (bundle, Operation::Test, false),
            Self::Eval(bundle) => (bundle, Operation::Eval, false),
            Self::Pack { bundle, output } => (bundle, Operation::Pack { output }, false),
            Self::Publish { bundle, dry_run } => {
                ensure!(dry_run, "Use --dry-run for a local publication preview");
                (bundle, Operation::PublishPreview, false)
            }
        })
    }
}

pub(super) async fn run(command: AuthorCommand) -> Result<()> {
    let (bundle, operation, watch) = command.operation()?;
    let mut last = None;
    loop {
        let directory = bundle.directory.clone();
        let operation = operation.clone();
        let prior = last
            .as_ref()
            .and_then(|report: &serde_json::Value| report.get("content_hash"))
            .cloned();
        let result = tokio::task::spawn_blocking(move || {
            if watch && let Some(prior) = prior {
                let current = author::run(&directory, Operation::Validate)?;
                if current["content_hash"] == prior {
                    return Ok(None);
                }
            }
            author::run(&directory, operation).map(Some)
        })
        .await?;
        let report = match result {
            Ok(report) => report,
            Err(error) => {
                let message = super::plugin_cli_text(
                    &codewhale_config::persistence::redact_secrets(&format!("{error:#}")),
                );
                if !watch {
                    anyhow::bail!("{message}");
                }
                Some(serde_json::json!({ "error": message }))
            }
        };
        if let Some(report) = report
            && last.as_ref() != Some(&report)
        {
            if bundle.json || watch {
                println!("{}", serde_json::to_string(&report)?);
            } else {
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
            last = Some(report);
        }
        if !watch {
            return Ok(());
        }
        tokio::select! {
            signal = tokio::signal::ctrl_c() => return signal.map_err(Into::into),
            _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PluginsCommand;
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        command: PluginsCommand,
    }

    #[test]
    fn authoring_verbs_share_the_plugin_command_tree() {
        for verb in ["init", "validate", "dev", "test", "eval", "pack", "publish"] {
            let command = Cli::try_parse_from(["plugins", verb, "example", "--json"])
                .unwrap()
                .command;
            let PluginsCommand::Author(command) = command else {
                panic!("unexpected command")
            };
            let operation = command.operation();
            if verb == "publish" {
                assert!(operation.is_err());
            } else {
                let (target, _, watch) = operation.unwrap();
                assert!(target.json);
                assert_eq!(watch, verb == "dev");
                assert_eq!(target.directory, PathBuf::from("example"));
            }
        }
        assert!(matches!(
            Cli::try_parse_from(["plugins", "import", "dsh", "./plugin"])
                .unwrap()
                .command,
            PluginsCommand::Import { .. }
        ));
    }

    #[tokio::test]
    async fn the_command_path_runs_offline_from_scaffold_to_publication_preview() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = root.path().join("sample");
        let path = directory.to_str().unwrap();
        for args in [
            vec!["plugins", "init", path],
            vec!["plugins", "validate", path],
            vec!["plugins", "test", path],
            vec!["plugins", "dev", path, "--once"],
            vec!["plugins", "eval", path],
            vec!["plugins", "pack", path],
            vec!["plugins", "publish", path, "--dry-run"],
        ] {
            let PluginsCommand::Author(command) = Cli::try_parse_from(args)?.command else {
                panic!("unexpected command")
            };
            run(command).await?;
        }
        assert!(root.path().join("sample-0.1.0.tar.gz").is_file());
        Ok(())
    }
}
