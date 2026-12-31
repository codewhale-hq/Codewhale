use super::{Client, ListedCommand, LiveEnrollment, list_commands, list_runs};
use std::future::Future;
use std::pin::Pin;

pub(super) enum ControlRead {
    Runs,
    Commands(String, u64),
}

pub(super) enum ControlPage {
    Runs(Vec<String>),
    Commands(String, u64, Vec<ListedCommand>),
}

type ReadResult = (ControlRead, bool, Result<ControlPage, String>);

impl ControlRead {
    pub(super) fn start(
        self,
        client: &Client,
        enrollment: &LiveEnrollment,
        runner_id: &str,
        refreshed: bool,
    ) -> Pin<Box<dyn Future<Output = ReadResult> + Send>> {
        let client = client.clone();
        let enrollment = enrollment.clone();
        let runner_id = runner_id.to_owned();
        Box::pin(async move {
            let page = match &self {
                Self::Runs => list_runs(&client, &enrollment, &runner_id)
                    .await
                    .map(ControlPage::Runs),
                Self::Commands(run, since) => {
                    list_commands(&client, &enrollment, &runner_id, run, *since)
                        .await
                        .map(|commands| ControlPage::Commands(run.clone(), *since, commands))
                }
            };
            (self, refreshed, page)
        })
    }
}
