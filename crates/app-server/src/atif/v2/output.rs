use anyhow::{Context, Result};
use codewhale_util::files::WorkspaceFile;
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use tokio::sync::{mpsc, oneshot};

pub(super) struct EventFile(mpsc::UnboundedSender<Batch>);

struct Batch {
    rows: Vec<Value>,
    durable: bool,
    receipt: Option<oneshot::Sender<Result<()>>>,
}

impl EventFile {
    pub(super) async fn open(path: &Path, rows: Vec<Value>) -> Result<Self> {
        let path = path.to_path_buf();
        let destination_path = path.clone();
        let file = tokio::task::spawn_blocking(move || {
            destination(&destination_path)?
                .publish_private_retained(&encode(rows)?)
                .context("event export requires a new private file")
        })
        .await??;
        Ok(Self::spawn_writer(file, path))
    }

    fn spawn_writer(mut file: std::fs::File, path: PathBuf) -> Self {
        let (sender, mut receiver) = mpsc::unbounded_channel::<Batch>();
        tokio::task::spawn_blocking(move || {
            while let Some(batch) = receiver.blocking_recv() {
                let result = append(&mut file, batch.rows, batch.durable)
                    .with_context(|| format!("appending ATIF events to {}", path.display()));
                let failed = result.is_err();
                if let Err(error) = &result {
                    tracing::warn!(%error, path = %path.display(), "ATIF event append failed");
                }
                if let Some(tx) = batch.receipt {
                    drop(tx.send(result));
                }
                if failed {
                    break;
                }
            }
        });
        Self(sender)
    }

    pub(super) async fn append(&self, rows: Vec<Value>, durable: bool) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let (receipt, result) = oneshot::channel();
        self.0
            .send(Batch {
                rows,
                durable,
                receipt: Some(receipt),
            })
            .map_err(|_| anyhow::anyhow!("ATIF event writer stopped"))?;
        result
            .await
            .context("ATIF event writer stopped without a receipt")?
    }

    pub(super) fn finish_on_drop(&self, rows: Vec<Value>) {
        if self
            .0
            .send(Batch {
                rows,
                durable: true,
                receipt: None,
            })
            .is_err()
        {
            tracing::warn!("could not queue interrupted ATIF event stream terminal");
        }
    }
}

fn append(file: &mut std::fs::File, rows: Vec<Value>, durable: bool) -> Result<()> {
    for row in rows {
        let bytes = encode([row])?;
        file.write_all(&bytes)?;
    }
    file.flush()?;
    if durable {
        file.sync_data()?;
    }
    Ok(())
}

pub(super) fn write_document(path: &Path, rows: Vec<Value>) -> Result<()> {
    destination(path)?.replace(&encode(rows)?)?;
    Ok(())
}

fn destination(path: &Path) -> Result<WorkspaceFile> {
    let absolute = std::path::absolute(path)?;
    let root = absolute
        .ancestors()
        .last()
        .context("no ATIF destination root")?;
    Ok(WorkspaceFile::open(
        root,
        absolute.strip_prefix(root)?,
        true,
    )?)
}

pub(super) fn encode(rows: impl IntoIterator<Item = Value>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    for row in rows {
        serde_json::to_writer(&mut bytes, &row)?;
        bytes.push(b'\n');
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn live_append_failure_returns_the_path_before_finalization() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("read-only-handle.jsonl");
        tokio::fs::write(&path, "unchanged").await.unwrap();
        let file = tokio::fs::File::open(&path).await.unwrap().into_std().await;
        let stream = EventFile::spawn_writer(file, path.clone());
        let error = stream
            .append(vec![json!({"seq": 1})], true)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("read-only-handle.jsonl"));
        assert!(stream.append(vec![json!({"seq": 2})], true).await.is_err());
        assert_eq!(tokio::fs::read_to_string(path).await.unwrap(), "unchanged");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_publication_holds_exclusive_write_access_until_drop() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("retained.jsonl");
        let writer = EventFile::open(&path, vec![json!({"seq": 1})])
            .await
            .unwrap();
        assert!(
            tokio::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .await
                .is_err()
        );
        assert!(
            EventFile::open(&path, vec![json!({"seq": 99})])
                .await
                .is_err()
        );
        writer.append(vec![json!({"seq": 2})], true).await.unwrap();
        assert_eq!(
            tokio::fs::read_to_string(path).await.unwrap(),
            "{\"seq\":1}\n{\"seq\":2}\n"
        );
    }
}
