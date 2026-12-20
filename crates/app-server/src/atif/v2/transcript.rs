use anyhow::{Context, Result, ensure};
use codewhale_models::{ContentBlock, Message, Role};
use codewhale_util::files::WorkspaceFile;
use serde::Deserialize;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_TRANSCRIPT_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug)]
pub(super) struct Transcript {
    pub(super) messages: Vec<Message>,
    pub(super) nudges: Vec<RequestNudge>,
    pub(super) fingerprint: String,
    pub(super) fork_prefix: Option<(usize, String)>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RequestNudge {
    pub(super) after_message_count: usize,
    pub(super) request_index: u32,
    pub(super) turn_id: String,
    pub(super) text: String,
    prepared: bool,
    receipt_index: usize,
}

pub(super) fn relative_path(agent_id: &str) -> PathBuf {
    let digest = codewhale_runtime::hashing::sha256_hex(agent_id.as_bytes());
    Path::new(".codewhale/state/subagent-transcripts").join(format!("{digest}.jsonl"))
}

pub(super) async fn load(state_root: &Path, id: &str) -> Result<Transcript> {
    let state_root = state_root.to_owned();
    let id = id.to_owned();
    tokio::task::spawn_blocking(move || {
        let relative = relative_path(&id);
        #[cfg(windows)]
        {
            let app_dir = codewhale_config::CODEWHALE_APP_DIR;
            let state_dir = state_root.join(app_dir);
            if std::fs::symlink_metadata(&state_dir).is_ok_and(|metadata| {
                codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata)
            }) {
                let file = WorkspaceFile::open_resolved_root(
                    &state_dir,
                    relative.strip_prefix(app_dir)?,
                    false,
                )?;
                return read(file, &id);
            }
        }
        read(WorkspaceFile::open_delivery(&state_root, &relative)?, &id)
    })
    .await?
}

fn read(file: WorkspaceFile, id: &str) -> Result<Transcript> {
    let mut raw = String::new();
    file.open_file_shared()?
        .take(MAX_TRANSCRIPT_BYTES + 1)
        .read_to_string(&mut raw)?;
    ensure!(
        raw.len() as u64 <= MAX_TRANSCRIPT_BYTES,
        "subagent transcript exceeds 16 MiB"
    );
    let mut lines = raw.lines();
    let header: Value = serde_json::from_str(lines.next().context("empty subagent transcript")?)?;
    let version = header["schema_version"].as_u64().unwrap_or_default();
    ensure!(
        header["kind"] == "subagent_transcript_header"
            && (1..=2).contains(&version)
            && header["agent_id"] == id,
        "invalid subagent transcript header"
    );
    let mut messages = Vec::new();
    let mut nudges = Vec::new();
    for line in lines.filter(|line| !line.trim().is_empty()) {
        let mut record: Value = serde_json::from_str(line)?;
        match record["kind"].as_str() {
            Some("message") => {
                ensure!(
                    record["index"].as_u64() == Some(messages.len() as u64),
                    "invalid subagent transcript index"
                );
                messages.push(serde_json::from_value(record["message"].take())?);
            }
            Some("request_nudge") if version >= 2 => {
                let receipt: RequestNudge = serde_json::from_value(record)?;
                ensure!(
                    receipt.prepared
                        && !receipt.text.trim().is_empty()
                        && !receipt.turn_id.trim().is_empty()
                        && receipt.request_index != 0
                        && receipt.after_message_count == messages.len()
                        && receipt.receipt_index == nudges.len(),
                    "invalid subagent request receipt"
                );
                nudges.push(receipt);
            }
            _ => anyhow::bail!("unknown subagent transcript record"),
        }
    }
    ensure!(!messages.is_empty(), "subagent transcript has no messages");
    let fingerprint = fingerprint(&messages)?;
    let fork_prefix = fork_prefix(&messages)
        .map(|end| self::fingerprint(&messages[..end]).map(|digest| (end, digest)))
        .transpose()?;
    Ok(Transcript {
        messages,
        nudges,
        fingerprint,
        fork_prefix,
    })
}

fn fingerprint(messages: &[Message]) -> Result<String> {
    Ok(codewhale_runtime::hashing::sha256_hex(serde_json::to_vec(
        messages,
    )?))
}

fn fork_prefix(messages: &[Message]) -> Option<usize> {
    fn system_block(message: &Message, open: &str, close: &str) -> bool {
        message.role == Role::System
            && matches!(message.content.as_slice(), [ContentBlock::Text { text, cache_control: None }]
                if text.starts_with(open) && text.ends_with(close))
    }

    let context = messages.iter().rposition(|message| {
        system_block(
            message,
            codewhale_engine::tools::subagent::SUBAGENT_CONTEXT_OPEN,
            "</codewhale:subagent_context>",
        )
    })?;
    let has_fork_state = context.checked_sub(1).is_some_and(|index| {
        system_block(
            &messages[index],
            "<codewhale:fork_state>",
            "</codewhale:fork_state>",
        )
    });
    Some(context - usize::from(has_fork_state))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    #[tokio::test]
    async fn confined_transcript_checks_header_indices_and_size() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let path = root.join(relative_path("worker"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let header =
            r#"{"kind":"subagent_transcript_header","schema_version":2,"agent_id":"worker"}"#;
        let row = r#"{"kind":"message","index":0,"message":{"role":"assistant","content":[{"type":"text","text":"ok"}]}}"#;
        fs::write(&path, format!("{header}\n{row}\n")).unwrap();
        assert_eq!(load(&root, "worker").await.unwrap().messages.len(), 1);
        fs::write(
            &path,
            format!("{}\n{row}\n", header.replace("worker", "other")),
        )
        .unwrap();
        assert!(
            load(&root, "worker")
                .await
                .unwrap_err()
                .to_string()
                .contains("header")
        );
        fs::write(
            &path,
            format!("{header}\n{}\n", row.replace("\"index\":0", "\"index\":1")),
        )
        .unwrap();
        assert!(
            load(&root, "worker")
                .await
                .unwrap_err()
                .to_string()
                .contains("index")
        );
        let mut file = fs::File::create(path).unwrap();
        file.write_all(&vec![b' '; MAX_TRANSCRIPT_BYTES as usize + 1])
            .unwrap();
        file.sync_all().unwrap();
        drop(file);
        assert!(
            load(&root, "worker")
                .await
                .unwrap_err()
                .to_string()
                .contains("16 MiB")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn confined_transcript_rejects_symlinked_ancestors_and_leaf() {
        let directory = tempfile::tempdir().unwrap();
        let sibling = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let external = sibling.path().canonicalize().unwrap();
        crate::atif::tests::write_subagent_transcript(
            &external,
            "worker",
            &[Message::interrupted_assistant("do not read")],
        );
        std::os::unix::fs::symlink(external.join(".codewhale"), root.join(".codewhale")).unwrap();
        assert!(load(&root, "worker").await.is_err());
        fs::remove_file(root.join(".codewhale")).unwrap();
        let path = root.join(relative_path("worker"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(external.join(relative_path("worker")), path).unwrap();
        assert!(load(&root, "worker").await.is_err());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn relocated_app_state_allows_its_junction_but_rejects_a_link_below_it() {
        fn junction(link: &Path, target: &Path) {
            let output = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        }

        let root = tempfile::tempdir().unwrap();
        let relocated = tempfile::tempdir().unwrap();
        crate::atif::tests::write_subagent_transcript(
            relocated.path(),
            "worker",
            &[Message::interrupted_assistant("relocated transcript")],
        );
        let app = relocated.path().join(".codewhale");
        junction(&root.path().join(".codewhale"), &app);
        assert_eq!(load(root.path(), "worker").await.unwrap().messages.len(), 1);
        fs::remove_dir(root.path().join(".codewhale")).unwrap();
        let inner = root.path().join(".codewhale").join("state");
        fs::create_dir_all(inner.parent().unwrap()).unwrap();
        junction(&inner, &app.join("state"));
        assert!(load(root.path(), "worker").await.is_err());
        fs::remove_dir(inner).unwrap();
    }
}
