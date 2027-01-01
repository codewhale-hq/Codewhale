use clap::Args;
use codewhale_command_contract::fleet_lane::{FleetReview, FleetReviewKind};

#[derive(Args, Debug, Clone)]
pub(crate) struct FleetReportArgs {
    #[arg(
        long,
        help = "Show a page of files, writable paths and tools (starts at 1)"
    )]
    pub(crate) page: Option<std::num::NonZeroUsize>,
    #[arg(long, help = "Print a JSON report for one mission")]
    pub(crate) json: bool,
    #[arg(value_name = "RUN_ID")]
    pub(crate) run_id: Option<String>,
    #[arg(long, value_name = "TASK_ID", help = "Show a single assignment")]
    pub(crate) task: Option<String>,
    #[arg(
        long,
        help = "Include assignment settings, attempts and session references"
    )]
    pub(crate) details: bool,
}

impl FleetReportArgs {
    pub(crate) fn review(&self, kind: FleetReviewKind) -> FleetReview {
        FleetReview {
            page: self.page,
            kind,
            run_id: self.run_id.clone(),
            task: self.task.clone(),
            details: self.details,
        }
    }
}
