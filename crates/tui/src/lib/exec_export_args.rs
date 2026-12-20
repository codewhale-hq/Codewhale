use clap::Args;
use codewhale_app_server::atif::AtifVersion;
use std::path::PathBuf;

#[derive(Args, Debug, Clone)]
pub(super) struct ExecExportArgs {
    #[arg(
        long = "atif-trajectory",
        value_name = "PATH",
        conflicts_with = "agent"
    )]
    pub(super) atif_trajectory: Option<PathBuf>,
    #[arg(
        long,
        value_enum,
        requires = "atif_trajectory",
        help = "ATIF version: 1 (default JSON), 2 (NDJSON trajectories), or 2-events (live NDJSON)"
    )]
    pub(super) atif_version: Option<AtifVersion>,
}

impl ExecExportArgs {
    pub(super) fn into_export(self) -> Option<(PathBuf, AtifVersion)> {
        self.atif_trajectory
            .map(|path| (path, self.atif_version.unwrap_or_default()))
    }

    pub(super) fn validate_agent(&self, agent_id: Option<&str>) -> anyhow::Result<()> {
        if agent_id.is_some() && self.atif_trajectory.is_some() {
            anyhow::bail!("--atif-trajectory cannot be used with --agent.");
        }
        Ok(())
    }
}
