use super::{ExecJsonSchema, ExecSummary};
use crate::atif::ExecExport;

pub(super) fn submitted_prompt(prompt: &str, json_schema: Option<&ExecJsonSchema>) -> String {
    let Some(js) = json_schema else {
        return prompt.to_owned();
    };
    let schema_text =
        serde_json::to_string_pretty(&js.schema).unwrap_or_else(|_| js.schema.to_string());
    format!(
        "{prompt}\n\nReturn ONLY a JSON value matching this JSON Schema. No prose, no explanation:\n```json\n{schema_text}\n```"
    )
}

pub(super) async fn finalize(
    recorder: Option<ExecExport>,
    summary: &ExecSummary,
) -> anyhow::Result<()> {
    if let Some(mut recorder) = recorder {
        let partial_reason = match summary.status.as_deref() {
            Some("failed" | "canceled" | "interrupted") => summary
                .termination_reason
                .clone()
                .or_else(|| summary.status.clone()),
            _ => None,
        };
        if let Err(error) = recorder
            .finalize(partial_reason, summary.error.as_deref())
            .await
        {
            tracing::warn!(%error, "could not write ATIF trajectory");
            if recorder.is_v2() {
                return Err(error.context("could not write ATIF trajectory"));
            }
        }
    }
    Ok(())
}

pub(super) fn command_result(
    summary: &mut ExecSummary,
    export_result: anyhow::Result<()>,
) -> anyhow::Result<()> {
    if let Some(error) = &summary.error
        && !error.trim().is_empty()
    {
        anyhow::bail!("exec turn failed: {error}");
    }
    if let Some(status @ ("failed" | "canceled" | "interrupted")) = summary.status.as_deref() {
        anyhow::bail!("exec turn ended with status {status}");
    }
    export_result.inspect_err(|error| {
        summary.record_turn_outcome(
            codewhale_engine::core::events::TurnOutcomeStatus::Failed,
            Some(error.to_string()),
        );
    })
}

#[cfg(test)]
mod tests {
    use super::{command_result, finalize};
    use crate::atif::{AtifVersion, ExecExportContext, PendingExecExport};
    use crate::exec_agent::{ExecSummary, custom_exec_config};
    use codewhale_engine::client::CodewhaleClient;

    fn client() -> CodewhaleClient {
        CodewhaleClient::new(&custom_exec_config("custom-b")).unwrap()
    }

    fn context<'a>(
        root: &'a std::path::Path,
        client: &'a CodewhaleClient,
    ) -> ExecExportContext<'a> {
        ExecExportContext {
            session_id: "export-fixture",
            workspace: root,
            state_root: root,
            model: "model-b",
            client,
            prompt: "user prompt",
            user_content: "user prompt with JSON schema",
        }
    }

    #[test]
    fn dropping_a_failed_submission_preserves_existing_batch_exports() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let paths = [root.join("legacy.json"), root.join("trajectory.jsonl")];
        for path in &paths {
            std::fs::write(path, "existing").unwrap();
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let client = client();
            let pending = || {
                PendingExecExport::prepare(
                    Some((paths[0].clone(), AtifVersion::V1)),
                    context(&root, &client),
                )
            };
            drop(pending().await.unwrap());
            drop(
                PendingExecExport::prepare(
                    Some((paths[1].clone(), AtifVersion::V2)),
                    context(&root, &client),
                )
                .await
                .unwrap(),
            );
            assert_eq!(
                tokio::fs::read_to_string(&paths[0]).await.unwrap(),
                "existing"
            );
            let (started, started_rx) = tokio::sync::oneshot::channel();
            let (release, release_rx) = std::sync::mpsc::channel();
            tokio::task::spawn_blocking(move || {
                started.send(()).unwrap();
                release_rx
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap()
            });
            started_rx.await.unwrap();
            let armed = pending().await.unwrap().submitted().unwrap();
            drop(armed);
            assert_eq!(std::fs::read_to_string(&paths[0]).unwrap(), "existing");
            release.send(()).unwrap();
        });
        drop(runtime);
        let record: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&paths[0]).unwrap()).unwrap();
        assert_eq!(record["schema_version"], "ATIF-v1.7");
        assert_eq!(record["steps"][0]["message"], "user prompt");
        assert_eq!(
            record["extra"]["partial_reason"],
            "interrupted_before_finalize"
        );
        assert_eq!(std::fs::read_to_string(&paths[1]).unwrap(), "existing");
    }

    #[tokio::test]
    async fn v2_batch_write_failure_is_returned() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let client = client();
        let destination = root.join("existing-directory");
        std::fs::create_dir(&destination).unwrap();
        let recorder = PendingExecExport::prepare(
            Some((destination, AtifVersion::V2)),
            context(&root, &client),
        )
        .await
        .unwrap()
        .submitted();
        let mut summary = ExecSummary {
            status: Some("completed".into()),
            termination_reason: Some("resolved".into()),
            ..ExecSummary::default()
        };
        let result = finalize(recorder, &summary).await;
        let error = command_result(&mut summary, result).unwrap_err();
        assert_eq!(error.to_string(), "could not write ATIF trajectory");
        summary.settle(None, 0, false);
        let receipt = serde_json::to_value(&summary).unwrap();
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["success"], false);
        assert_eq!(receipt["termination_reason"], "infrastructure_error");
        assert_eq!(receipt["error"], "could not write ATIF trajectory");
        let mut failed = ExecSummary {
            error: Some("model failed first".into()),
            status: Some("failed".into()),
            ..ExecSummary::default()
        };
        assert_eq!(
            command_result(&mut failed, Err(error))
                .unwrap_err()
                .to_string(),
            "exec turn failed: model failed first",
        );
        assert_eq!(failed.error.as_deref(), Some("model failed first"));
    }
}
