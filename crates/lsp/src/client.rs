//! Thin JSON-RPC over stdio client for LSP servers.
//!
//! We deliberately do **not** depend on `tower-lsp` — it is a server-side
//! framework and dragging it in here would add hundreds of unnecessary
//! transitive dependencies and slow down `cargo build` for every contributor.
//! The LSP wire protocol is small enough that handling it ourselves is a
//! self-contained ~400 LOC and lets us keep total control of the spawn
//! lifecycle, timeouts, and the async surface.
//!
//! Architecture:
//!
//! - [`LspTransport`] is the trait the [`super::LspManager`] talks to. The
//!   real implementation is [`StdioLspTransport`] (forks an LSP server with
//!   `tokio::process::Command`); tests use `FakeTransport`.
//! - [`StdioLspTransport`] runs three tokio tasks: a reader, a writer, and
//!   the public API. Frames and replies use tokio channels; diagnostics use
//!   a store that keeps the newest unread publications for each path.
//! - We parse `Content-Length`-framed JSON-RPC and route inbound messages
//!   either to a per-request response slot (for replies) or to the
//!   diagnostics store (for `textDocument/publishDiagnostics` notifications).
//!
//! The transport is one-shot per file in MVP form: the manager spawns a
//! transport on demand for a language and reuses it. We do not implement
//! workspace sync beyond didOpen/didChange because the goal is "post-edit
//! diagnostics," not full IDE smartness.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex as AsyncMutex, Notify, mpsc, oneshot};
use tokio::time::{timeout, timeout_at};

use super::diagnostics::{Diagnostic, Severity};
use codewhale_runtime::process_tree::{ProcessTree, spawn_contained_tokio};
use codewhale_util::utils::spawn_supervised;

const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_LSP_HEADER_BYTES: usize = 8 * 1024;
const MAX_LSP_FRAME_BYTES: usize = 16 * 1024 * 1024;
const MAX_UNREAD_DIAGNOSTIC_BYTES: usize = 64 * 1024 * 1024;

/// A publication retains the server's document version instead of pretending
/// that a matching URI alone proves which text was checked.
#[derive(Debug)]
pub struct DiagnosticPublication {
    pub items: Vec<Diagnostic>,
    pub document_version: Option<i64>,
    pub diagnostic_version: Option<i64>,
}

impl DiagnosticPublication {
    #[must_use]
    pub fn freshness(&self) -> &'static str {
        if self.document_version.is_some() && self.document_version == self.diagnostic_version {
            "verified"
        } else {
            "unverified"
        }
    }
}

// Diagnostic-only transports have no document-version proof. Existing callers
// may still use their results, but must not claim freshness from an empty list.
impl From<Vec<Diagnostic>> for DiagnosticPublication {
    fn from(items: Vec<Diagnostic>) -> Self {
        Self {
            items,
            document_version: None,
            diagnostic_version: None,
        }
    }
}

/// Source synchronization proof for a semantic reply. Legacy transports keep
/// the raw result but cannot assert which document version served it.
#[derive(Debug)]
pub struct SemanticReply {
    pub result: Value,
    pub document_version: Option<i64>,
}

/// Trait the LSP manager talks to. A real LSP server speaks this via stdio;
/// tests use an in-process fake.
#[async_trait]
pub trait LspTransport: Send + Sync {
    /// Notify the server that a file was opened or its contents updated, then
    /// wait up to `wait` for a `publishDiagnostics` notification for that
    /// file. Returns the diagnostics list (possibly empty). When the server
    /// stays silent about unchanged text, a previous list may be returned with
    /// its older diagnostic version. Implementations must NOT block past
    /// `wait`.
    async fn diagnostics_for(
        &self,
        path: &Path,
        text: &str,
        wait: Duration,
    ) -> Result<DiagnosticPublication>;

    async fn diagnostics_for_documents(
        &self,
        documents: &[(&Path, &str)],
        wait: Duration,
    ) -> Vec<Result<DiagnosticPublication>> {
        let deadline = tokio::time::Instant::now() + wait;
        let mut replies = Vec::with_capacity(documents.len());
        for (path, text) in documents {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            replies.push(self.diagnostics_for(path, text, remaining).await);
        }
        replies
    }

    /// Send a JSON-RPC request and wait up to `wait` for the reply.
    ///
    /// Default returns "unsupported" so diagnostic-only fakes keep working.
    /// Real transports implement this for go-to-definition, symbols, and
    /// references without spawning a second server lifecycle.
    async fn request(&self, _method: &str, _params: Value, _wait: Duration) -> Result<Value> {
        Err(anyhow!("LSP request not supported by this transport"))
    }

    /// Synchronize and query one document atomically when the transport can
    /// prove that ordering. Diagnostic-only/legacy transports stay unverified.
    async fn request_for_document(
        &self,
        path: &Path,
        text: &str,
        method: &str,
        params: Value,
        wait: Duration,
    ) -> Result<SemanticReply> {
        timeout(wait, async {
            self.ensure_open(path, text).await?;
            Ok(SemanticReply {
                result: self.request(method, params, wait).await?,
                document_version: None,
            })
        })
        .await
        .map_err(|_| anyhow!("LSP semantic request timed out"))?
    }

    /// Ensure `path` is open with `text` (didOpen/didChange) so position-based
    /// requests can target it. Default is a no-op; real transports track opens.
    async fn ensure_open(&self, _path: &Path, _text: &str) -> Result<()> {
        Ok(())
    }

    /// A closed transport is never valid cache evidence. Diagnostic-only
    /// in-process implementations remain usable until their owner removes them.
    fn is_alive(&self) -> bool {
        true
    }

    /// Best-effort shutdown. Called via `LspManager::shutdown_all`.
    async fn shutdown(&self);
}

pub(super) type DiagnosticMessage = (PathBuf, Option<i64>, Vec<Diagnostic>);

struct UnreadPublication {
    version: Option<i64>,
    items: Vec<Diagnostic>,
    bytes: usize,
}

#[derive(Default)]
struct UnreadDiagnostics {
    by_path: HashMap<PathBuf, VecDeque<UnreadPublication>>,
    order: VecDeque<PathBuf>,
    bytes: usize,
    closed: bool,
}

impl UnreadDiagnostics {
    fn insert(&mut self, (path, version, items): DiagnosticMessage) {
        let bytes = 2 * (size_of::<PathBuf>() + path.as_os_str().len())
            + size_of::<UnreadPublication>()
            + items
                .iter()
                .map(|item| size_of::<Diagnostic>() + item.message.len())
                .sum::<usize>();
        if !self.by_path.contains_key(&path) {
            self.order.push_back(path.clone());
        }
        let unread = self.by_path.entry(path).or_default();
        if version.is_some() && unread.iter().any(|kept| kept.version > version) {
            return;
        }
        if let Some(index) = unread
            .iter()
            .position(|kept| kept.version.is_some() == version.is_some())
            && let Some(replaced) = unread.remove(index)
        {
            self.bytes -= replaced.bytes;
        }
        unread.push_back(UnreadPublication {
            version,
            items,
            bytes,
        });
        self.bytes += bytes;
    }

    fn pop(&mut self) -> Option<DiagnosticMessage> {
        let path = self.order.pop_front()?;
        let unread = self.by_path.get_mut(&path)?;
        let publication = unread.pop_front()?;
        if unread.is_empty() {
            self.by_path.remove(&path);
        } else {
            self.order.push_back(path.clone());
        }
        self.bytes -= publication.bytes;
        Some((path, publication.version, publication.items))
    }

    fn take_for_paths(&mut self, paths: &HashMap<&Path, i64>) -> Vec<DiagnosticMessage> {
        let mut taken = Vec::new();
        let mut removed_any = false;
        for &path in paths.keys() {
            if let Some(unread) = self.by_path.remove(path) {
                removed_any = true;
                for publication in unread {
                    self.bytes -= publication.bytes;
                    taken.push((path.to_path_buf(), publication.version, publication.items));
                }
            }
        }
        if removed_any {
            self.order
                .retain(|queued| !paths.contains_key(queued.as_path()));
        }
        taken
    }
}

struct DiagnosticsChannel {
    unread: Mutex<UnreadDiagnostics>,
    arrived: Notify,
    limit: usize,
}

impl DiagnosticsChannel {
    fn unread(&self) -> MutexGuard<'_, UnreadDiagnostics> {
        self.unread.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(super) struct DiagnosticsSender(Arc<DiagnosticsChannel>);

impl DiagnosticsSender {
    pub(super) fn send(&self, message: DiagnosticMessage) -> Result<()> {
        let bytes = {
            let mut unread = self.0.unread();
            unread.insert(message);
            unread.bytes
        };
        self.0.arrived.notify_one();
        if bytes > self.0.limit {
            return Err(anyhow!("unread LSP diagnostics exceed size limit"));
        }
        Ok(())
    }
}

impl Drop for DiagnosticsSender {
    fn drop(&mut self) {
        self.0.unread().closed = true;
        self.0.arrived.notify_one();
    }
}

struct DiagnosticsReceiver(Arc<DiagnosticsChannel>);

impl DiagnosticsReceiver {
    fn try_recv(&mut self) -> Option<DiagnosticMessage> {
        self.0.unread().pop()
    }

    fn take_queued_for(&mut self, paths: &HashMap<&Path, i64>) -> Vec<DiagnosticMessage> {
        self.0.unread().take_for_paths(paths)
    }

    async fn recv(&mut self) -> Option<DiagnosticMessage> {
        loop {
            tokio::task::coop::consume_budget().await;
            {
                let mut unread = self.0.unread();
                if let Some(message) = unread.pop() {
                    return Some(message);
                }
                if unread.closed {
                    return None;
                }
            }
            self.0.arrived.notified().await;
        }
    }
}

fn diagnostics_channel(limit: usize) -> (DiagnosticsSender, DiagnosticsReceiver) {
    let channel = Arc::new(DiagnosticsChannel {
        unread: Mutex::default(),
        arrived: Notify::new(),
        limit,
    });
    (
        DiagnosticsSender(channel.clone()),
        DiagnosticsReceiver(channel),
    )
}

struct OpenDocument {
    version: i64,
    text_hash: String,
    text_since: i64,
    last_publication: Option<(i64, Vec<Diagnostic>)>,
    rebuild_requested: Option<i64>,
}

impl OpenDocument {
    fn record(&mut self, published: Option<i64>, items: &[Diagnostic]) {
        let Some(published) = published else { return };
        if !(self.text_since..=self.version).contains(&published) {
            return;
        }
        if self
            .last_publication
            .as_ref()
            .is_some_and(|(kept, _)| published < *kept)
        {
            return;
        }
        self.last_publication = Some((published, items.to_vec()));
        if self
            .rebuild_requested
            .is_some_and(|requested| published >= requested)
        {
            self.rebuild_requested = None;
        }
    }
}

fn accept_publication(
    opened: &mut HashMap<PathBuf, OpenDocument>,
    sent: &HashMap<&Path, i64>,
    published: &mut HashMap<PathBuf, DiagnosticPublication>,
    (file, diagnostic_version, items): DiagnosticMessage,
) {
    if let Some(doc) = opened.get_mut(&file) {
        doc.record(diagnostic_version, &items);
    }
    let Some(&version) = sent.get(file.as_path()) else {
        return;
    };
    if diagnostic_version.is_none()
        && published
            .get(&file)
            .is_some_and(|kept| kept.diagnostic_version.is_some())
    {
        return;
    }
    if diagnostic_version.is_none_or(|published| published == version) {
        published.insert(
            file,
            DiagnosticPublication {
                items,
                document_version: Some(version),
                diagnostic_version,
            },
        );
    }
}

fn silent_reply(doc: Option<&OpenDocument>) -> Result<DiagnosticPublication> {
    doc.and_then(|doc| {
        let (published, items) = doc.last_publication.as_ref()?;
        Some(DiagnosticPublication {
            items: items.clone(),
            document_version: Some(doc.version),
            diagnostic_version: Some(*published),
        })
    })
    .ok_or_else(|| anyhow!("LSP diagnostics timed out before a current publication"))
}

/// Stdio-backed transport. Spawns the LSP server as a child process and
/// pipes JSON-RPC over stdin/stdout. Stderr is drained without retaining or
/// exposing arbitrary server output.
pub struct StdioLspTransport {
    /// JoinHandle for the running server. Held so the child stays alive for
    /// the transport's lifetime; consumed during `shutdown`.
    child: Arc<AsyncMutex<Option<Child>>>,
    tree: Option<Arc<ProcessTree>>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    /// Outgoing message sender to the writer task.
    tx_outbound: mpsc::Sender<Vec<u8>>,
    diagnostics_gate: AsyncMutex<HashMap<PathBuf, OpenDocument>>,
    /// Unread `publishDiagnostics` notifications, coalesced by path. The
    /// public API drains them and keeps the relevant entries.
    diagnostics_rx: AsyncMutex<DiagnosticsReceiver>,
    /// Map of in-flight request id -> reply slot for model-facing intelligence
    /// requests (definition, references, symbols).
    pending: Arc<AsyncMutex<HashMap<i64, oneshot::Sender<Value>>>>,
    /// Monotonic request id counter for JSON-RPC request/reply methods.
    next_id: AsyncMutex<i64>,
    /// Language id passed in `textDocument/didOpen` (e.g. "rust").
    language_id: String,
}

impl StdioLspTransport {
    /// Spawn `command args…` and run the LSP `initialize` handshake. Returns
    /// `Err` immediately if the binary is not on PATH or `initialize` fails.
    pub(crate) async fn spawn(
        command: &str,
        args: &[String],
        language_id: &str,
        workspace: PathBuf,
    ) -> Result<Self> {
        Self::spawn_with_timeout(command, args, language_id, workspace, INITIALIZE_TIMEOUT).await
    }

    async fn spawn_with_timeout(
        command: &str,
        args: &[String],
        language_id: &str,
        workspace: PathBuf,
        initialize_wait: Duration,
    ) -> Result<Self> {
        let mut cmd = Command::new(command);
        cmd.args(args);
        cmd.current_dir(&workspace);
        // Language servers execute workspace code (rust-analyzer runs build
        // scripts and proc-macros), so they start from the sanitized child
        // environment like `exec_shell`.
        codewhale_runtime::child_env::apply_to_tokio_command(
            &mut cmd,
            std::iter::empty::<(&str, &str)>(),
        );
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let (mut child, tree) = spawn_contained_tokio(&mut cmd)
            .with_context(|| format!("failed to spawn LSP server `{command}`"))?;
        let tree = Arc::new(tree);

        let stdin = child
            .stdin
            .take()
            .context("LSP child has no stdin handle")?;
        let stdout = child
            .stdout
            .take()
            .context("LSP child has no stdout handle")?;

        let mut stderr = child
            .stderr
            .take()
            .context("LSP child has no stderr handle")?;
        let stderr_task =
            spawn_supervised("lsp-stderr", std::panic::Location::caller(), async move {
                // Drain bytes, not lines: even a single unbounded log line must
                // neither block the child nor accumulate in host memory.
                let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
            });

        let (tx_outbound, rx_outbound) = mpsc::channel::<Vec<u8>>(64);
        let (tx_inbound, rx_inbound) = mpsc::channel::<Value>(64);
        let (tx_diag, rx_diag) = diagnostics_channel(MAX_UNREAD_DIAGNOSTIC_BYTES);

        // Writer task: drain outbound channel, frame with Content-Length, write to stdin.
        let writer_task = spawn_supervised(
            "lsp-writer",
            std::panic::Location::caller(),
            writer_task(stdin, rx_outbound),
        );
        // Reader task: parse Content-Length frames from stdout, push to inbound queue.
        let reader_task = spawn_supervised(
            "lsp-reader",
            std::panic::Location::caller(),
            reader_task(stdout, tx_inbound),
        );
        // Inbound dispatcher: routes notifications to `tx_diag`, replies to a
        // pending map. We keep the pending map for completeness even though
        // diagnostics polling itself does not reuse it.
        let pending: Arc<AsyncMutex<HashMap<i64, oneshot::Sender<Value>>>> =
            Arc::new(AsyncMutex::new(HashMap::new()));
        let child = Arc::new(AsyncMutex::new(Some(child)));
        let dispatcher_child = child.clone();
        let dispatcher_tree = tree.clone();
        let dispatcher_pending = pending.clone();
        let dispatcher_outbound = tx_outbound.clone();
        let dispatcher_task = spawn_supervised(
            "lsp-dispatcher",
            std::panic::Location::caller(),
            async move {
                dispatcher_task(rx_inbound, tx_diag, dispatcher_outbound, dispatcher_pending).await;
                let _ = dispatcher_tree.kill();
                if let Some(mut child) = dispatcher_child.lock().await.take() {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    dispatcher_tree.disarm();
                }
            },
        );

        let transport = Self {
            child,
            tree: Some(tree),
            tasks: vec![stderr_task, writer_task, reader_task, dispatcher_task],
            tx_outbound,
            diagnostics_gate: AsyncMutex::new(HashMap::new()),
            diagnostics_rx: AsyncMutex::new(rx_diag),
            pending,
            next_id: AsyncMutex::new(1),
            language_id: language_id.to_string(),
        };
        let result = transport.request("initialize", json!({
            "processId": std::process::id(),
            "rootUri": uri_from_path(&workspace),
            "capabilities": {
                "general": { "positionEncodings": ["utf-16"] },
                "textDocument": {
                    "publishDiagnostics": { "relatedInformation": false, "versionSupport": true }
                }
            },
            "workspaceFolders": [{"uri": uri_from_path(&workspace), "name": "workspace"}]
        }), initialize_wait).await.context("LSP initialization failed")?;
        if !result.get("capabilities").is_some_and(Value::is_object) {
            return Err(anyhow!(
                "LSP initialize response is missing server capabilities"
            ));
        }
        if result
            .pointer("/capabilities/positionEncoding")
            .is_some_and(|encoding| encoding.as_str() != Some("utf-16"))
        {
            return Err(anyhow!("LSP server must use UTF-16 positions"));
        }
        timeout(
            initialize_wait,
            send_message(
                &transport.tx_outbound,
                &json!({
                    "jsonrpc": "2.0", "method": "initialized", "params": {}
                }),
            ),
        )
        .await
        .map_err(|_| anyhow!("LSP initialized notification timed out"))??;
        Ok(transport)
    }
}

impl Drop for StdioLspTransport {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
        if let Some(tree) = &self.tree {
            let _ = tree.kill();
        }
        if let Ok(mut child) = self.child.try_lock()
            && let Some(child) = child.as_mut()
        {
            let _ = child.start_kill();
        }
        // If shutdown/dispatcher currently owns the child, abort releases
        // its local Child and kill_on_drop remains the final fallback.
    }
}

impl StdioLspTransport {
    async fn open_or_change(
        &self,
        opened: &mut HashMap<PathBuf, OpenDocument>,
        path: &Path,
        text: &str,
        want_diagnostics: bool,
    ) -> Result<i64> {
        let text_hash = codewhale_runtime::hashing::sha256_hex(text.as_bytes());
        let uri = uri_from_path(path);
        let Some(doc) = opened.get_mut(path) else {
            let language_id = if self.language_id == "typescript"
                && path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("tsx"))
            {
                "typescriptreact"
            } else {
                &self.language_id
            };
            let payload = json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {
                    "textDocument": {
                        "uri": uri,
                        "languageId": language_id,
                        "version": 1,
                        "text": text
                    }
                }
            });
            send_message(&self.tx_outbound, &payload).await?;
            opened.insert(
                path.to_path_buf(),
                OpenDocument {
                    version: 1,
                    text_hash,
                    text_since: 1,
                    last_publication: None,
                    rebuild_requested: None,
                },
            );
            return Ok(1);
        };

        let version = doc.version + 1;
        let unchanged = doc.text_hash == text_hash;
        let force_rebuild = want_diagnostics
            && unchanged
            && doc.last_publication.is_some()
            && doc.rebuild_requested.is_none()
            && matches!(self.language_id.as_str(), "c" | "cpp");
        let mut payload = json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "version": version
                },
                "contentChanges": [{ "text": text }]
            }
        });
        if force_rebuild {
            payload["params"]["forceRebuild"] = json!(true);
        }
        send_message(&self.tx_outbound, &payload).await?;
        doc.version = version;
        if !unchanged {
            doc.text_hash = text_hash;
            doc.text_since = version;
            doc.last_publication = None;
            doc.rebuild_requested = None;
        }
        if force_rebuild {
            doc.rebuild_requested = Some(version);
        }
        Ok(version)
    }
}

#[async_trait]
impl LspTransport for StdioLspTransport {
    fn is_alive(&self) -> bool {
        // stderr may close independently. The writer, reader and dispatcher
        // are the protocol lifetime; none may have exited or been aborted.
        !self.tx_outbound.is_closed() && self.tasks.iter().skip(1).all(|task| !task.is_finished())
    }

    async fn diagnostics_for(
        &self,
        path: &Path,
        text: &str,
        wait: Duration,
    ) -> Result<DiagnosticPublication> {
        self.diagnostics_for_documents(&[(path, text)], wait)
            .await
            .pop()
            .unwrap_or_else(|| Err(anyhow!("LSP diagnostics returned no outcome")))
    }

    async fn diagnostics_for_documents(
        &self,
        documents: &[(&Path, &str)],
        wait: Duration,
    ) -> Vec<Result<DiagnosticPublication>> {
        // One receiver cannot serve concurrent polling safely: serialize the
        // open/version/send/wait transaction, including semantic ensure_open.
        let deadline = tokio::time::Instant::now() + wait;
        let Ok(mut opened) = timeout_at(deadline, self.diagnostics_gate.lock()).await else {
            return documents
                .iter()
                .map(|_| {
                    Err(anyhow!(
                        "LSP diagnostics timed out waiting for another document"
                    ))
                })
                .collect();
        };
        let mut rx = self.diagnostics_rx.lock().await;
        let mut sent = HashMap::with_capacity(documents.len());
        let mut unsent = HashMap::new();
        let mut published = HashMap::with_capacity(documents.len());
        for &(path, text) in documents {
            match timeout_at(deadline, self.open_or_change(&mut opened, path, text, true)).await {
                Ok(Ok(version)) => {
                    sent.insert(path, version);
                }
                Ok(Err(error)) => {
                    unsent.insert(path, error);
                }
                Err(_) => {
                    unsent.insert(path, anyhow!("LSP diagnostics timed out sending document"));
                }
            }
            while let Some(message) = rx.try_recv() {
                accept_publication(&mut opened, &sent, &mut published, message);
            }
        }
        let mut closed = false;
        while published.len() < sent.len() {
            match timeout_at(deadline, rx.recv()).await {
                Ok(Some(message)) => {
                    accept_publication(&mut opened, &sent, &mut published, message);
                }
                Ok(None) => {
                    closed = true;
                    break;
                }
                Err(_) => break,
            }
        }
        for message in rx.take_queued_for(&sent) {
            accept_publication(&mut opened, &sent, &mut published, message);
        }
        documents
            .iter()
            .map(|&(path, _)| {
                if let Some(error) = unsent.remove(path) {
                    Err(error)
                } else if let Some(publication) = published.remove(path) {
                    Ok(publication)
                } else if closed {
                    Err(anyhow!(
                        "LSP diagnostics channel closed before publishDiagnostics"
                    ))
                } else {
                    silent_reply(opened.get(path))
                }
            })
            .collect()
    }

    async fn request_for_document(
        &self,
        path: &Path,
        text: &str,
        method: &str,
        params: Value,
        wait: Duration,
    ) -> Result<SemanticReply> {
        let deadline = tokio::time::Instant::now() + wait;
        let mut opened = timeout(wait, self.diagnostics_gate.lock())
            .await
            .map_err(|_| anyhow!("LSP semantic request timed out waiting for another document"))?;
        let version = timeout(
            deadline.saturating_duration_since(tokio::time::Instant::now()),
            self.open_or_change(&mut opened, path, text, false),
        )
        .await
        .map_err(|_| anyhow!("LSP semantic request timed out sending document"))??;
        let result = self
            .request(
                method,
                params,
                deadline.saturating_duration_since(tokio::time::Instant::now()),
            )
            .await?;
        Ok(SemanticReply {
            result,
            document_version: Some(version),
        })
    }

    async fn ensure_open(&self, path: &Path, text: &str) -> Result<()> {
        let mut opened = self.diagnostics_gate.lock().await;
        self.open_or_change(&mut opened, path, text, false).await?;
        Ok(())
    }

    async fn request(&self, method: &str, params: Value, wait: Duration) -> Result<Value> {
        let id = {
            let mut next = self.next_id.lock().await;
            let id = *next;
            *next = next.saturating_add(1);
            id
        };
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().await;
            pending.insert(id, tx);
        }
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        // The deadline includes queue backpressure, not just the reply.
        let response = timeout(wait, async {
            send_message(&self.tx_outbound, &payload).await?;
            rx.await.map_err(|_| anyhow!("LSP request channel closed"))
        })
        .await;
        self.pending.lock().await.remove(&id);
        match response {
            Ok(Ok(reply)) => {
                if let Some(error) = reply.get("error") {
                    let message = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("LSP request failed");
                    return Err(anyhow!("{message}"));
                }
                reply
                    .get("result")
                    .cloned()
                    .ok_or_else(|| anyhow!("LSP response has no result"))
            }
            Ok(Err(error)) => Err(error),
            Err(_) => Err(anyhow!("LSP request timed out for {method}")),
        }
    }

    async fn shutdown(&self) {
        if let Some(tree) = &self.tree {
            let _ = tree.kill();
        }
        let mut child = self.child.lock().await;
        if let Some(mut c) = child.take() {
            let _ = c.start_kill();
            let _ = c.wait().await;
            if let Some(tree) = &self.tree {
                tree.disarm();
            }
        }
        for task in &self.tasks {
            task.abort();
        }
        self.pending.lock().await.clear();
    }
}

/// Send a JSON value as one Content-Length-framed JSON-RPC message.
async fn send_message(tx: &mpsc::Sender<Vec<u8>>, value: &Value) -> Result<()> {
    tx.send(frame_message(value)?)
        .await
        .map_err(|_| anyhow!("LSP outbound channel closed"))?;
    Ok(())
}

fn frame_message(value: &Value) -> Result<Vec<u8>> {
    let body = serde_json::to_vec(value).context("serialize LSP message")?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut frame = Vec::with_capacity(header.len() + body.len());
    frame.extend_from_slice(header.as_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

/// Background task that drains the outbound queue and writes each frame to
/// the LSP server's stdin. Exits cleanly when the channel closes.
async fn writer_task(mut stdin: tokio::process::ChildStdin, mut rx: mpsc::Receiver<Vec<u8>>) {
    while let Some(frame) = rx.recv().await {
        if stdin.write_all(&frame).await.is_err() {
            break;
        }
        if stdin.flush().await.is_err() {
            break;
        }
    }
}

/// Background task that parses `Content-Length`-framed JSON-RPC frames from
/// the LSP server's stdout. Pushes each parsed JSON value to `tx`. Exits
/// when stdout closes or a frame is malformed (we choose to fail closed
/// rather than risk hanging).
async fn reader_task(mut stdout: impl AsyncRead + Unpin, tx: mpsc::Sender<Value>) {
    let mut buf: Vec<u8> = Vec::with_capacity(8 * 1024);
    let mut tmp = [0u8; 4096];
    loop {
        let n = match stdout.read(&mut tmp).await {
            Ok(0) => return,
            Ok(n) => n,
            Err(_) => return,
        };
        buf.extend_from_slice(&tmp[..n]);
        loop {
            let (header_end, content_length) = match parse_header(&buf) {
                Ok(Some(frame)) => frame,
                Ok(None) => break,
                Err(_) => return,
            };
            // Both operands are bounded by parse_header.
            let frame_end = header_end + content_length;
            if buf.len() < frame_end {
                break;
            }
            let value = match serde_json::from_slice::<Value>(&buf[header_end..frame_end]) {
                Ok(value) => value,
                Err(_) => return,
            };
            buf.drain(..frame_end);
            if tx.send(value).await.is_err() {
                return;
            }
        }
    }
}

/// Distinguish incomplete headers from malformed or oversized frames so a
/// broken server cannot cause an indefinitely growing input buffer.
fn parse_header(buf: &[u8]) -> Result<Option<(usize, usize)>> {
    let Some(pos) = buf.windows(4).position(|window| window == b"\r\n\r\n") else {
        if buf.len() > MAX_LSP_HEADER_BYTES {
            return Err(anyhow!("LSP header exceeds size limit"));
        }
        return Ok(None);
    };
    if pos + 4 > MAX_LSP_HEADER_BYTES {
        return Err(anyhow!("LSP header exceeds size limit"));
    }
    let header = std::str::from_utf8(&buf[..pos]).context("invalid LSP header encoding")?;
    let mut content_length = None;
    for line in header.split("\r\n") {
        let (name, value) = line.split_once(':').context("malformed LSP header")?;
        if name.eq_ignore_ascii_case("Content-Length") {
            if content_length.is_some() {
                return Err(anyhow!("duplicate LSP Content-Length"));
            }
            let length = value
                .trim()
                .parse::<usize>()
                .context("invalid LSP Content-Length")?;
            if length == 0 || length > MAX_LSP_FRAME_BYTES {
                return Err(anyhow!("LSP frame exceeds size limit or is empty"));
            }
            content_length = Some(length);
        }
    }
    Ok(Some((
        pos + 4,
        content_length.context("missing LSP Content-Length")?,
    )))
}

/// Background task that consumes inbound JSON values, classifies them as
/// notifications/responses, and routes accordingly.
async fn dispatcher_task(
    mut rx: mpsc::Receiver<Value>,
    tx_diag: DiagnosticsSender,
    tx_outbound: mpsc::Sender<Vec<u8>>,
    pending: Arc<AsyncMutex<HashMap<i64, oneshot::Sender<Value>>>>,
) {
    while let Some(value) = rx.recv().await {
        // Notifications have a `method` and no `id`.
        let method = value.get("method").and_then(|v| v.as_str());
        if method == Some("textDocument/publishDiagnostics") {
            if let Some(publication) = parse_publish_diagnostics(&value) {
                // Do not let an unconsumed diagnostics burst prevent reply
                // delivery or EOF cleanup. Exceeding the unread byte limit
                // closes this transport's dispatcher, giving callers an
                // explicit channel error.
                if tx_diag.send(publication).is_err() {
                    break;
                }
            }
            continue;
        }
        if let Some(method) = method {
            if let Some(id) = value.get("id") {
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": format!("unsupported method {method}")},
                });
                if let Ok(frame) = frame_message(&reply) {
                    let _ = tx_outbound.try_send(frame);
                }
            }
            continue;
        }
        // Replies have an `id` and a `result` or `error`.
        if let Some(id) = value.get("id").and_then(|v| v.as_i64()) {
            let mut map = pending.lock().await;
            if let Some(slot) = map.remove(&id) {
                let _ = slot.send(value);
            }
        }
    }
    // Reader EOF/malformed frames and diagnostics overflow wake every pending
    // request immediately instead of leaving reply slots until their timeout.
    pending.lock().await.clear();
}

/// Decode a `textDocument/publishDiagnostics` notification.
fn parse_publish_diagnostics(value: &Value) -> Option<DiagnosticMessage> {
    let params = value.get("params")?;
    let uri = params.get("uri")?.as_str()?;
    let path = path_from_uri(uri)?;
    let version = match params.get("version") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_i64()?),
    };
    let raw = params.get("diagnostics")?.as_array()?;
    let mut out = Vec::with_capacity(raw.len());
    for d in raw {
        let range = d.get("range")?;
        let start = range.get("start")?;
        let line = u32::try_from(start.get("line")?.as_u64()?)
            .ok()?
            .checked_add(1)?;
        let column = u32::try_from(start.get("character")?.as_u64()?)
            .ok()?
            .checked_add(1)?;
        let severity = Severity::from_lsp(d.get("severity").and_then(|v| v.as_i64()))
            .unwrap_or(Severity::Error);
        let message = d
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        out.push(Diagnostic {
            line,
            column,
            severity,
            message,
        });
    }
    Some((path, version, out))
}

/// Encode an absolute filesystem path without following its links.
pub fn uri_from_path(path: &Path) -> String {
    reqwest::Url::from_file_path(path)
        .map(|url| url.to_string())
        .unwrap_or_default()
}

/// File URLs only: no network authority, query or fragment. Decoding happens
/// before the workspace no-follow opener validates the target path.
pub(super) fn path_from_uri(uri: &str) -> Option<PathBuf> {
    let url = reqwest::Url::parse(uri).ok()?;
    if url.scheme() != "file"
        || url.host_str().is_some_and(|host| !host.is_empty())
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    url.to_file_path().ok()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn fixture_path(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join("codewhale-lsp-fixture")
            .join(name)
    }

    #[test]
    fn parses_lsp_header() {
        let frame = b"Content-Length: 5\r\n\r\nhello";
        let (end, len) = parse_header(frame)
            .expect("valid header")
            .expect("header parses");
        assert_eq!(end, 21);
        assert_eq!(len, 5);
    }

    #[test]
    fn parse_header_returns_none_when_truncated() {
        let frame = b"Content-Length: 5\r\nMissingTerm";
        assert!(parse_header(frame).unwrap().is_none());
    }

    #[test]
    fn parses_publish_diagnostics_payload() {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": uri_from_path(&fixture_path("foo.rs")),
                "diagnostics": [
                    {
                        "range": {
                            "start": { "line": 11, "character": 7 },
                            "end":   { "line": 11, "character": 8 }
                        },
                        "severity": 1,
                        "message": "missing semicolon"
                    }
                ]
            }
        });
        let (path, version, diags) = parse_publish_diagnostics(&payload).expect("parses");
        assert_eq!(path, fixture_path("foo.rs"));
        assert_eq!(version, None);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].line, 12);
        assert_eq!(diags[0].column, 8);
        assert_eq!(diags[0].severity, Severity::Error);
        assert_eq!(diags[0].message, "missing semicolon");
    }

    #[tokio::test]
    async fn server_request_sharing_a_pending_id_is_answered_not_taken_as_the_reply() {
        let (tx_in, rx_in) = mpsc::channel(4);
        let (tx_out, mut rx_out) = mpsc::channel::<Vec<u8>>(4);
        let (tx_diag, _rx_diag) = diagnostics_channel(MAX_UNREAD_DIAGNOSTIC_BYTES);
        let pending = Arc::new(AsyncMutex::new(HashMap::new()));
        let (reply_tx, reply_rx) = oneshot::channel();
        pending.lock().await.insert(2, reply_tx);
        let dispatcher = tokio::spawn(dispatcher_task(rx_in, tx_diag, tx_out, pending));
        tx_in
            .send(json!({"jsonrpc":"2.0","id":2,"method":"workspace/configuration","params":{"items":[]}}))
            .await
            .unwrap();
        tx_in
            .send(json!({"jsonrpc":"2.0","id":2,"result":"definition"}))
            .await
            .unwrap();
        assert_eq!(reply_rx.await.unwrap()["result"], "definition");
        let answer = next_document(&mut rx_out).await;
        assert_eq!(answer["id"], 2);
        assert_eq!(answer["error"]["code"], -32601);
        drop(tx_in);
        dispatcher.await.unwrap();
    }

    #[test]
    fn round_trips_uri_path() {
        let path = fixture_path("example/foo.rs");
        let uri = uri_from_path(&path);
        assert_eq!(path_from_uri(&uri), Some(path));
    }

    #[tokio::test]
    async fn closed_diagnostics_channel_is_an_error_not_an_empty_result() {
        let (tx_outbound, _rx_outbound) = mpsc::channel(1);
        let (tx_diag, rx_diag) = diagnostics_channel(MAX_UNREAD_DIAGNOSTIC_BYTES);
        drop(tx_diag);
        let transport = StdioLspTransport {
            child: Arc::new(AsyncMutex::new(None)),
            tree: None,
            tasks: Vec::new(),
            tx_outbound,
            diagnostics_gate: AsyncMutex::new(HashMap::new()),
            diagnostics_rx: AsyncMutex::new(rx_diag),
            pending: Arc::new(AsyncMutex::new(HashMap::new())),
            next_id: AsyncMutex::new(1),
            language_id: "rust".to_string(),
        };

        let error = transport
            .diagnostics_for(
                &fixture_path("closed-channel.rs"),
                "fn main() {}\n",
                Duration::from_secs(5),
            )
            .await
            .expect_err("a closed transport must not look like an empty lint result");

        assert!(
            error.to_string().contains("diagnostics channel closed"),
            "unexpected error: {error}"
        );
    }

    pub(crate) fn diagnostic_fixture() -> (
        StdioLspTransport,
        mpsc::Receiver<Vec<u8>>,
        DiagnosticsSender,
    ) {
        let (tx_outbound, rx_outbound) = mpsc::channel(8);
        let (tx_diag, rx_diag) = diagnostics_channel(MAX_UNREAD_DIAGNOSTIC_BYTES);
        (
            StdioLspTransport {
                child: Arc::new(AsyncMutex::new(None)),
                tree: None,
                tasks: Vec::new(),
                tx_outbound,
                diagnostics_gate: AsyncMutex::new(HashMap::new()),
                diagnostics_rx: AsyncMutex::new(rx_diag),
                pending: Arc::new(AsyncMutex::new(HashMap::new())),
                next_id: AsyncMutex::new(1),
                language_id: "rust".into(),
            },
            rx_outbound,
            tx_diag,
        )
    }

    pub(crate) async fn next_document(rx: &mut mpsc::Receiver<Vec<u8>>) -> Value {
        let frame = rx.recv().await.unwrap();
        let (start, _) = parse_header(&frame).unwrap().unwrap();
        serde_json::from_slice::<Value>(&frame[start..]).unwrap()
    }

    pub(crate) fn diagnostic(line: u32) -> Diagnostic {
        Diagnostic {
            line,
            column: 1,
            severity: Severity::Error,
            message: "fixture".into(),
        }
    }

    async fn exchange(
        transport: &StdioLspTransport,
        outbound: &mut mpsc::Receiver<Vec<u8>>,
        diag: &DiagnosticsSender,
        (path, text): (&Path, &str),
        replies: Vec<DiagnosticMessage>,
    ) -> (Result<DiagnosticPublication>, Value) {
        let wait = if replies.iter().any(|(file, _, _)| file == path) {
            Duration::from_secs(5)
        } else {
            Duration::from_millis(50)
        };
        tokio::join!(transport.diagnostics_for(path, text, wait), async {
            let sent = next_document(outbound).await;
            for reply in replies {
                diag.send(reply).unwrap();
            }
            sent
        })
    }

    #[tokio::test]
    async fn diagnostic_freshness_silent_server_keeps_last_result_for_unchanged_text_only() {
        let (transport, mut outbound, diag) = diagnostic_fixture();
        let path = fixture_path("unchanged.rs");
        let (first, sent) = exchange(
            &transport,
            &mut outbound,
            &diag,
            (&path, "old text"),
            vec![(path.clone(), Some(1), vec![diagnostic(1)])],
        )
        .await;
        assert_eq!(sent["method"], "textDocument/didOpen");
        assert_eq!(first.unwrap().freshness(), "verified");

        let (repeated, sent) = exchange(
            &transport,
            &mut outbound,
            &diag,
            (&path, "old text"),
            vec![],
        )
        .await;
        let repeated = repeated.expect("silence about unchanged text is not a failure");
        assert_eq!(sent["method"], "textDocument/didChange");
        assert_eq!(sent["params"]["textDocument"]["version"], 2);
        assert!(sent["params"].get("forceRebuild").is_none());
        assert_eq!(repeated.items, vec![diagnostic(1)]);
        assert_eq!(repeated.document_version, Some(2));
        assert_eq!(repeated.diagnostic_version, Some(1));
        assert_eq!(repeated.freshness(), "unverified");

        diag.send((path.clone(), Some(2), vec![diagnostic(7)]))
            .unwrap();
        let (late, _) = exchange(
            &transport,
            &mut outbound,
            &diag,
            (&path, "old text"),
            vec![],
        )
        .await;
        let late = late.unwrap();
        assert_eq!(late.items, vec![diagnostic(7)]);
        assert_eq!(late.freshness(), "unverified");

        diag.send((path.clone(), Some(3), vec![diagnostic(8)]))
            .unwrap();
        let (changed, sent) = exchange(
            &transport,
            &mut outbound,
            &diag,
            (&path, "new text"),
            vec![],
        )
        .await;
        assert_eq!(sent["params"]["contentChanges"][0]["text"], "new text");
        assert!(changed.unwrap_err().to_string().contains("timed out"));
    }

    #[tokio::test]
    async fn diagnostic_freshness_unversioned_server_is_asked_again_for_unchanged_text() {
        let (transport, mut outbound, diag) = diagnostic_fixture();
        let path = fixture_path("retry.rs");
        for (version, line) in [(1, 1), (2, 2), (3, 3)] {
            let (reply, sent) = exchange(
                &transport,
                &mut outbound,
                &diag,
                (&path, "text"),
                vec![(path.clone(), None, vec![diagnostic(line)])],
            )
            .await;
            let reply = reply.expect("the resend makes the server publish again");
            assert_eq!(sent["params"]["textDocument"]["version"], version);
            assert_eq!(reply.items, vec![diagnostic(line)]);
            assert_eq!(reply.diagnostic_version, None);
            assert_eq!(reply.freshness(), "unverified");
        }
        let (silent, _) = exchange(&transport, &mut outbound, &diag, (&path, "text"), vec![]).await;
        assert!(silent.unwrap_err().to_string().contains("timed out"));
        let (recovered, _) = exchange(
            &transport,
            &mut outbound,
            &diag,
            (&path, "text"),
            vec![(path.clone(), Some(5), vec![])],
        )
        .await;
        assert_eq!(recovered.unwrap().freshness(), "verified");
    }

    #[tokio::test]
    async fn diagnostic_freshness_change_in_another_file_replaces_the_earlier_result() {
        let (transport, mut outbound, diag) = diagnostic_fixture();
        let a = fixture_path("a.rs");
        let b = fixture_path("b.rs");
        let (clean, _) = exchange(
            &transport,
            &mut outbound,
            &diag,
            (&a, "a"),
            vec![(a.clone(), Some(1), vec![])],
        )
        .await;
        assert!(clean.unwrap().items.is_empty());
        exchange(
            &transport,
            &mut outbound,
            &diag,
            (&b, "b"),
            vec![(b.clone(), Some(1), vec![])],
        )
        .await
        .0
        .unwrap();
        exchange(
            &transport,
            &mut outbound,
            &diag,
            (&b, "b breaks a"),
            vec![(b.clone(), Some(2), vec![])],
        )
        .await
        .0
        .unwrap();
        let (broken, sent) = exchange(
            &transport,
            &mut outbound,
            &diag,
            (&a, "a"),
            vec![(a.clone(), Some(2), vec![diagnostic(4)])],
        )
        .await;
        let broken = broken.unwrap();
        assert_eq!(sent["params"]["textDocument"]["version"], 2);
        assert_eq!(broken.items, vec![diagnostic(4)]);
        assert_eq!(broken.freshness(), "verified");
    }

    #[tokio::test]
    async fn diagnostic_freshness_c_family_rebuild_is_requested_once_until_answered() {
        let (mut transport, mut outbound, diag) = diagnostic_fixture();
        transport.language_id = "cpp".into();
        let path = fixture_path("main.cpp");
        for (version, published, forced) in [
            (1, None, false),
            (2, Some(2), false),
            (3, None, true),
            (4, None, false),
            (5, Some(5), false),
            (6, Some(6), true),
        ] {
            let replies = published
                .map(|published| (path.clone(), Some(published), vec![]))
                .into_iter()
                .collect();
            let (_, sent) =
                exchange(&transport, &mut outbound, &diag, (&path, "text"), replies).await;
            assert_eq!(sent["params"]["textDocument"]["version"], version);
            assert_eq!(
                sent["params"]["forceRebuild"] == json!(true),
                forced,
                "version {version}"
            );
        }
        transport.ensure_open(&path, "text").await.unwrap();
        let semantic = next_document(&mut outbound).await;
        assert!(semantic["params"].get("forceRebuild").is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "requires clangd on PATH"]
    async fn clangd_reports_unchanged_text_and_a_header_edited_on_disk() {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().canonicalize().unwrap();
        let path = workspace.join("main.cpp");
        let header = workspace.join("dep.h");
        let text = "#include \"dep.h\"\nint main() { return f(); }\n";
        std::fs::write(&path, text).unwrap();
        std::fs::write(&header, "#pragma once\nint f();\n").unwrap();
        let transport = StdioLspTransport::spawn("clangd", &[], "cpp", workspace)
            .await
            .unwrap();
        let wait = Duration::from_secs(20);
        for _ in 0..3 {
            let reply = transport.diagnostics_for(&path, text, wait).await.unwrap();
            assert_eq!(reply.freshness(), "verified");
            assert!(reply.items.is_empty());
        }
        std::fs::write(&header, "#pragma once\nint renamed(int);\n").unwrap();
        let broken = transport.diagnostics_for(&path, text, wait).await.unwrap();
        assert_eq!(broken.freshness(), "verified");
        assert!(
            broken
                .items
                .iter()
                .any(|item| item.severity == Severity::Error)
        );
        transport.shutdown().await;
    }

    #[tokio::test]
    async fn diagnostic_freshness_rejects_old_version_and_accepts_current_empty_publication() {
        let (transport, mut outbound, diag) = diagnostic_fixture();
        let server = tokio::spawn(async move {
            let first = next_document(&mut outbound).await;
            assert_eq!(first["method"], "textDocument/didOpen");
            assert_eq!(first["params"]["textDocument"]["version"], 1);
            let path =
                path_from_uri(first["params"]["textDocument"]["uri"].as_str().unwrap()).unwrap();
            diag.send((path.clone(), Some(1), vec![diagnostic(1)]))
                .unwrap();
            let second = next_document(&mut outbound).await;
            assert_eq!(second["method"], "textDocument/didChange");
            assert_eq!(second["params"]["textDocument"]["version"], 2);
            assert_eq!(second["params"]["contentChanges"][0]["text"], "new 🐋 text");
            diag.send((path.clone(), Some(1), vec![diagnostic(99)]))
                .unwrap();
            diag.send((path, Some(2), vec![])).unwrap();
        });
        let path = &fixture_path("freshness.rs");
        let first = transport
            .diagnostics_for(path, "old text", Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(first.freshness(), "verified");
        assert_eq!(first.items[0].line, 1);
        let second = transport
            .diagnostics_for(path, "new 🐋 text", Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(second.freshness(), "verified");
        assert_eq!(second.document_version, Some(2));
        assert_eq!(second.diagnostic_version, Some(2));
        assert!(
            second.items.is_empty(),
            "old error must not apply to the new text"
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn diagnostic_freshness_serializes_concurrent_file_requests() {
        let (transport, mut outbound, diag) = diagnostic_fixture();
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let request = next_document(&mut outbound).await;
                assert!(
                    matches!(outbound.try_recv(), Err(mpsc::error::TryRecvError::Empty)),
                    "second file must not advance before this publication"
                );
                let path =
                    path_from_uri(request["params"]["textDocument"]["uri"].as_str().unwrap())
                        .unwrap();
                let line = if path.ends_with("one.rs") { 1 } else { 2 };
                diag.send((fixture_path("unrelated.rs"), Some(1), vec![diagnostic(99)]))
                    .unwrap();
                diag.send((path, Some(1), vec![diagnostic(line)])).unwrap();
            }
        });
        let one_path = fixture_path("one.rs");
        let two_path = fixture_path("two.rs");
        let (one, two) = tokio::join!(
            transport.diagnostics_for(&one_path, "one", Duration::from_secs(1)),
            transport.diagnostics_for(&two_path, "two", Duration::from_secs(1)),
        );
        assert_eq!(one.unwrap().items[0].line, 1);
        assert_eq!(two.unwrap().items[0].line, 2);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn diagnostic_freshness_unversioned_is_unverified_and_silence_is_error() {
        let (transport, mut outbound, diag) = diagnostic_fixture();
        let server = tokio::spawn(async move {
            let request = next_document(&mut outbound).await;
            let path =
                path_from_uri(request["params"]["textDocument"]["uri"].as_str().unwrap()).unwrap();
            diag.send((path, None, vec![])).unwrap();
            // Keep the channels alive while the second request times out.
            let _ = next_document(&mut outbound).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        });
        let response = transport
            .diagnostics_for(
                &fixture_path("unversioned.rs"),
                "text",
                Duration::from_secs(1),
            )
            .await
            .unwrap();
        assert_eq!(response.freshness(), "unverified");
        assert_eq!(response.diagnostic_version, None);
        assert!(
            transport
                .diagnostics_for(
                    &fixture_path("silent.rs"),
                    "text",
                    Duration::from_millis(10)
                )
                .await
                .unwrap_err()
                .to_string()
                .contains("timed out")
        );
        server.abort();
    }

    #[test]
    fn diagnostic_freshness_parser_retains_version_and_rejects_malformed_version() {
        let mut payload = json!({"params":{"uri":uri_from_path(&fixture_path("version.rs")),"version":4,"diagnostics":[]}});
        assert_eq!(parse_publish_diagnostics(&payload).unwrap().1, Some(4));
        payload["params"]["version"] = json!("4");
        assert!(parse_publish_diagnostics(&payload).is_none());
    }
    #[cfg(unix)]
    pub const STDIO_FIXTURE: &str = r#"
import json, os, select, sys, time
mode, pid_path = sys.argv[1:]
input_stream = os.fdopen(0, 'rb', buffering=0)
with open(pid_path, 'a' if mode == 'cache' else 'w') as f:
    if mode == 'cwd':
        f.write(os.getcwd())
    else:
        f.write(str(os.getpid()) + ('\n' if mode == 'cache' else ''))
def read():
    headers = {}
    while True:
        line = input_stream.readline()
        if not line:
            raise SystemExit(0)
        if line == b'\r\n':
            break
        key, value = line.decode().split(':', 1)
        headers[key.lower()] = value.strip()
    body = b''
    length = int(headers['content-length'])
    while len(body) < length:
        chunk = input_stream.read(length - len(body))
        if not chunk:
            raise SystemExit(0)
        body += chunk
    return json.loads(body)
def send(value):
    body = json.dumps(value).encode()
    sys.stdout.buffer.write(('Content-Length: %d\r\n\r\n' % len(body)).encode() + body)
    sys.stdout.buffer.flush()
request = read()
assert request['method'] == 'initialize'
if mode == 'eof':
    raise SystemExit(0)
if mode == 'silence':
    time.sleep(60)
if mode == 'error':
    send({'jsonrpc':'2.0','id':request['id'],'error':{'code':-32002,'message':'fixture rejected initialization'}})
    time.sleep(60)
if mode == 'delayed' and select.select([input_stream], [], [], 0.1)[0]:
    send({'jsonrpc':'2.0','id':request['id'],'error':{'code':-32002,'message':'notification arrived before initialize reply'}})
    raise SystemExit(1)
if mode == 'stderr':
    for _ in range(64):
        os.write(2, b'x' * 32768)
send({'jsonrpc':'2.0','id':request['id'],'result':{'capabilities':{}}})
assert read()['method'] == 'initialized'
while True:
    request = read()
    if request.get('method') == 'fixture/exit':
        raise SystemExit(0)
    if request.get('method') == 'fixture/burst':
        for index in range(200):
            send({'jsonrpc':'2.0','method':'textDocument/publishDiagnostics','params':{'uri':'file:///tmp/burst-%d.rs' % index,'version':1,'diagnostics':[{'range':{'start':{'line':index,'character':0}},'message':'burst'}]}})
    if 'id' in request:
        send({'jsonrpc':'2.0','id':request['id'],'result':{'ready':True}})
"#;

    #[cfg(unix)]
    async fn spawn_stdio_fixture(
        mode: &str,
        root: &Path,
        wait: Duration,
    ) -> Result<StdioLspTransport> {
        StdioLspTransport::spawn_with_timeout(
            "python3",
            &[
                "-u".into(),
                "-c".into(),
                STDIO_FIXTURE.into(),
                mode.into(),
                root.join("pid").to_string_lossy().into_owned(),
            ],
            "rust",
            root.to_path_buf(),
            wait,
        )
        .await
    }

    #[cfg(unix)]
    async fn assert_fixture_exited(root: &Path) {
        let pid = std::fs::read_to_string(root.join("pid"))
            .expect("fixture started")
            .parse::<i32>()
            .unwrap();
        for _ in 0..100 {
            // Signal zero probes only this fixture PID; it never sends a signal.
            if unsafe { libc::kill(pid, 0) } == -1 {
                assert_eq!(
                    std::io::Error::last_os_error().raw_os_error(),
                    Some(libc::ESRCH)
                );
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("fixture child remained alive after transport termination");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdio_startup_waits_for_initialize_and_drains_stderr_pressure() {
        for mode in ["delayed", "stderr"] {
            let root = tempfile::tempdir().unwrap();
            let transport = spawn_stdio_fixture(mode, root.path(), Duration::from_secs(3))
                .await
                .unwrap();
            let result = transport
                .request("fixture/ready", json!({}), Duration::from_secs(1))
                .await
                .unwrap();
            assert_eq!(result["ready"], true, "{mode}");
            transport.shutdown().await;
            assert_fixture_exited(root.path()).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdio_startup_error_eof_and_silence_fail_and_terminate_child() {
        for (mode, expected, initialize_wait) in [
            (
                "error",
                "fixture rejected initialization",
                Duration::from_secs(10),
            ),
            ("eof", "channel closed", Duration::from_secs(10)),
            ("silence", "timed out", Duration::from_secs(2)),
        ] {
            let root = tempfile::tempdir().unwrap();
            let error = match timeout(
                initialize_wait + Duration::from_secs(5),
                spawn_stdio_fixture(mode, root.path(), initialize_wait),
            )
            .await
            .unwrap()
            {
                Ok(_) => panic!("{mode} unexpectedly initialized"),
                Err(error) => error,
            };
            assert!(format!("{error:#}").contains(expected), "{mode}: {error:#}");
            assert_fixture_exited(root.path()).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdio_unread_diagnostics_burst_keeps_the_server_and_every_result() {
        let root = tempfile::tempdir().unwrap();
        let transport = spawn_stdio_fixture("ready", root.path(), Duration::from_secs(3))
            .await
            .unwrap();
        let paths: Vec<PathBuf> = (0..200)
            .map(|index| PathBuf::from(format!("/tmp/burst-{index}.rs")))
            .collect();
        for path in &paths {
            transport.ensure_open(path, "text").await.unwrap();
        }
        let reply = transport
            .request("fixture/burst", json!({}), Duration::from_secs(5))
            .await
            .expect("unread diagnostics must not block or close the reply path");
        assert_eq!(reply["ready"], true);
        assert!(transport.is_alive());
        let documents: Vec<(&Path, &str)> =
            paths.iter().map(|path| (path.as_path(), "text")).collect();
        let replies = transport
            .diagnostics_for_documents(&documents, Duration::from_secs(2))
            .await;
        assert_eq!(replies.len(), 200);
        for (line, reply) in (1..).zip(replies) {
            let reply = reply.unwrap();
            assert_eq!(reply.items[0].line, line);
            assert_eq!(reply.diagnostic_version, Some(1));
        }
        assert!(transport.is_alive());
        transport.shutdown().await;
        assert_fixture_exited(root.path()).await;
    }

    #[tokio::test]
    async fn unread_diagnostics_over_the_byte_limit_close_the_channel_and_pending_replies() {
        let (tx_in, rx_in) = mpsc::channel(256);
        let (tx_out, _rx_out) = mpsc::channel(1);
        let (tx_diag, mut unread) = diagnostics_channel(8 * 1024);
        let pending = Arc::new(AsyncMutex::new(HashMap::new()));
        let (reply_tx, reply_rx) = oneshot::channel();
        pending.lock().await.insert(1, reply_tx);
        let publish = |name: &str| {
            json!({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": { "uri": uri_from_path(&fixture_path(name)), "diagnostics": [] }
            })
        };
        for _ in 0..100 {
            tx_in.try_send(publish("same.rs")).unwrap();
        }
        tx_in
            .try_send(json!({"jsonrpc":"2.0","id":1,"result":"after one busy path"}))
            .unwrap();
        let dispatcher = tokio::spawn(dispatcher_task(rx_in, tx_diag, tx_out, pending.clone()));
        assert_eq!(reply_rx.await.unwrap()["result"], "after one busy path");

        let (reply_tx, reply_rx) = oneshot::channel();
        pending.lock().await.insert(2, reply_tx);
        for index in 0..200 {
            if tx_in
                .send(publish(&format!("distinct-{index}.rs")))
                .await
                .is_err()
            {
                break;
            }
        }
        assert!(
            timeout(Duration::from_secs(1), reply_rx)
                .await
                .unwrap()
                .is_err()
        );
        dispatcher.await.unwrap();
        assert!(pending.lock().await.is_empty());
        let mut kept = 0;
        while unread.recv().await.is_some() {
            kept += 1;
        }
        assert!((2..200).contains(&kept), "{kept}");
    }

    #[tokio::test]
    async fn unread_diagnostics_coalesce_by_path_without_losing_what_a_poll_accepts() {
        let (transport, mut outbound, diag) = diagnostic_fixture();
        let path = fixture_path("coalesced.rs");
        let publish = |version, line| {
            diag.send((path.clone(), version, vec![diagnostic(line)]))
                .unwrap();
        };
        let (first, _) = exchange(
            &transport,
            &mut outbound,
            &diag,
            (&path, "text"),
            vec![(path.clone(), Some(1), vec![diagnostic(1)])],
        )
        .await;
        assert_eq!(first.unwrap().freshness(), "verified");
        transport.ensure_open(&path, "text").await.unwrap();
        next_document(&mut outbound).await;

        publish(Some(2), 2);
        publish(Some(1), 1);
        let (silent, _) = exchange(&transport, &mut outbound, &diag, (&path, "text"), vec![]).await;
        let silent = silent.unwrap();
        assert_eq!(silent.items, vec![diagnostic(2)]);
        assert_eq!(silent.diagnostic_version, Some(2));
        assert_eq!(silent.document_version, Some(3));

        publish(None, 9);
        publish(Some(3), 3);
        publish(Some(2), 2);
        let (unversioned, _) =
            exchange(&transport, &mut outbound, &diag, (&path, "text"), vec![]).await;
        let unversioned = unversioned.unwrap();
        assert_eq!(unversioned.items, vec![diagnostic(9)]);
        assert_eq!(unversioned.diagnostic_version, None);

        let (current, _) = exchange(
            &transport,
            &mut outbound,
            &diag,
            (&path, "new text"),
            vec![
                (path.clone(), Some(5), vec![diagnostic(5)]),
                (path.clone(), Some(4), vec![diagnostic(4)]),
            ],
        )
        .await;
        let current = current.unwrap();
        assert_eq!(current.items, vec![diagnostic(5)]);
        assert_eq!(current.freshness(), "verified");
    }

    #[tokio::test]
    async fn out_of_order_version_does_not_regress_cached_publication_and_unversioned_does_not_overwrite_verified()
     {
        let (transport, mut outbound, diag) = diagnostic_fixture();
        let path_a = fixture_path("ordered_a.rs");
        let path_b = fixture_path("ordered_b.rs");
        let path_c = fixture_path("unrelated_c.rs");

        let (v1, _) = exchange(
            &transport,
            &mut outbound,
            &diag,
            (&path_a, "same text"),
            vec![(path_a.clone(), Some(1), vec![diagnostic(1)])],
        )
        .await;
        assert_eq!(v1.unwrap().diagnostic_version, Some(1));

        let (v2, _) = exchange(
            &transport,
            &mut outbound,
            &diag,
            (&path_a, "same text"),
            vec![(path_a.clone(), Some(2), vec![diagnostic(20)])],
        )
        .await;
        let v2 = v2.unwrap();
        assert_eq!(v2.items, vec![diagnostic(20)]);
        assert_eq!(v2.diagnostic_version, Some(2));

        let stale_poll = transport.diagnostics_for(&path_a, "same text", Duration::from_millis(40));
        let stale_reply = async {
            let msg = next_document(&mut outbound).await;
            assert_eq!(msg["params"]["textDocument"]["version"], 3);
            diag.send((path_a.clone(), Some(1), vec![diagnostic(10)]))
                .unwrap();
        };
        let (silent_after_stale, ()) = tokio::join!(stale_poll, stale_reply);
        let silent_after_stale = silent_after_stale.unwrap();
        assert_eq!(silent_after_stale.items, vec![diagnostic(20)]);
        assert_eq!(silent_after_stale.diagnostic_version, Some(2));
        assert_eq!(silent_after_stale.document_version, Some(3));

        let refine_poll =
            transport.diagnostics_for(&path_a, "same text", Duration::from_millis(40));
        let refine_reply = async {
            let msg = next_document(&mut outbound).await;
            assert_eq!(msg["params"]["textDocument"]["version"], 4);
            diag.send((path_a.clone(), Some(2), vec![diagnostic(22)]))
                .unwrap();
        };
        let (refined_same_version, ()) = tokio::join!(refine_poll, refine_reply);
        let refined_same_version = refined_same_version.unwrap();
        assert_eq!(refined_same_version.items, vec![diagnostic(22)]);
        assert_eq!(refined_same_version.diagnostic_version, Some(2));

        let documents = [
            (path_a.as_path(), "same text"),
            (path_b.as_path(), "other text"),
        ];
        let poll = transport.diagnostics_for_documents(&documents, Duration::from_millis(500));
        let responder = async {
            let msg_a = next_document(&mut outbound).await;
            let ver_a = msg_a["params"]["textDocument"]["version"].as_i64().unwrap();
            let msg_b = next_document(&mut outbound).await;
            let ver_b = msg_b["params"]["textDocument"]["version"].as_i64().unwrap();
            diag.send((path_a.clone(), Some(ver_a), vec![diagnostic(50)]))
                .unwrap();
            diag.send((path_a.clone(), None, vec![diagnostic(99)]))
                .unwrap();
            diag.send((path_b.clone(), None, vec![diagnostic(77)]))
                .unwrap();
            diag.send((path_b.clone(), Some(ver_b), vec![diagnostic(88)]))
                .unwrap();
            diag.send((path_c.clone(), None, vec![diagnostic(33)]))
                .unwrap();
            (ver_a, ver_b)
        };
        let (results, (ver_a, ver_b)) = tokio::join!(poll, responder);
        let pub_a = results[0].as_ref().unwrap();
        assert_eq!(pub_a.diagnostic_version, Some(ver_a));
        assert_eq!(pub_a.items, vec![diagnostic(50)]);
        assert_eq!(pub_a.freshness(), "verified");
        let pub_b = results[1].as_ref().unwrap();
        assert_eq!(pub_b.diagnostic_version, Some(ver_b));
        assert_eq!(pub_b.items, vec![diagnostic(88)]);
        assert_eq!(pub_b.freshness(), "verified");

        let (preserved_c, _) = exchange(
            &transport,
            &mut outbound,
            &diag,
            (&path_c, "unrelated"),
            vec![],
        )
        .await;
        let preserved_c = preserved_c.unwrap();
        assert_eq!(preserved_c.items, vec![diagnostic(33)]);
        assert_eq!(preserved_c.diagnostic_version, None);

        let mut opened = HashMap::new();
        opened.insert(
            path_a.clone(),
            OpenDocument {
                version: 6,
                text_hash: String::new(),
                text_since: 1,
                last_publication: None,
                rebuild_requested: None,
            },
        );
        let sent = HashMap::from([(path_a.as_path(), 6)]);
        let mut published = HashMap::new();
        accept_publication(
            &mut opened,
            &sent,
            &mut published,
            (path_a.clone(), Some(6), vec![diagnostic(60)]),
        );
        accept_publication(
            &mut opened,
            &sent,
            &mut published,
            (path_a.clone(), None, vec![diagnostic(61)]),
        );
        let kept = published.get(&path_a).unwrap();
        assert_eq!(kept.diagnostic_version, Some(6));
        assert_eq!(kept.items, vec![diagnostic(60)]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn language_server_does_not_inherit_parent_secret_env() {
        use codewhale_runtime::test_support::{EnvVarGuard, lock_test_env};
        let _env_lock = lock_test_env();
        let _secret = EnvVarGuard::set("CODEWHALE_TEST_LSP_SECRET", "lsp-secret-value");
        let root = tempfile::tempdir().unwrap();
        let report = root.path().join("env");
        // A fake server that records what it can see and exits before
        // answering `initialize`.
        let script = format!(
            "printf 'secret=%s\\n' \"${{CODEWHALE_TEST_LSP_SECRET-unset}}\" > '{}'; \
             [ -n \"$PATH\" ] && printf 'path-ok\\n' >> '{}'",
            report.display(),
            report.display()
        );
        let result = StdioLspTransport::spawn_with_timeout(
            "/bin/sh",
            &["-c".into(), script],
            "rust",
            root.path().to_path_buf(),
            Duration::from_secs(3),
        )
        .await;
        assert!(result.is_err(), "fake server exits without initializing");
        let seen = std::fs::read_to_string(&report).expect("fake server ran");
        assert!(seen.contains("secret=unset"), "{seen}");
        assert!(!seen.contains("lsp-secret-value"), "{seen}");
        assert!(seen.contains("path-ok"), "{seen}");
    }

    #[tokio::test]
    async fn semantic_request_holds_document_gate_until_reply_before_diagnostics() {
        timeout(Duration::from_secs(2), async {
            let (transport, mut outbound, diag) = diagnostic_fixture();
            let transport = Arc::new(transport);
            let semantic = {
                let transport = transport.clone();
                tokio::spawn(async move {
                    transport
                        .request_for_document(
                            &fixture_path("semantic.rs"),
                            "before",
                            "textDocument/definition",
                            json!({}),
                            Duration::from_secs(1),
                        )
                        .await
                })
            };
            let open = next_document(&mut outbound).await;
            assert_eq!(open["method"], "textDocument/didOpen");
            let request = next_document(&mut outbound).await;
            assert_eq!(request["method"], "textDocument/definition");
            let diagnostics = {
                let transport = transport.clone();
                tokio::spawn(async move {
                    transport
                        .diagnostics_for(
                            &fixture_path("semantic.rs"),
                            "after",
                            Duration::from_secs(1),
                        )
                        .await
                })
            };
            assert!(
                timeout(Duration::from_millis(20), outbound.recv())
                    .await
                    .is_err()
            );
            transport
                .pending
                .lock()
                .await
                .remove(&request["id"].as_i64().unwrap())
                .unwrap()
                .send(json!({"result":[]}))
                .unwrap();
            assert_eq!(semantic.await.unwrap().unwrap().document_version, Some(1));
            let change = next_document(&mut outbound).await;
            assert_eq!(change["params"]["textDocument"]["version"], 2);
            diag.send((fixture_path("semantic.rs"), Some(2), vec![]))
                .unwrap();
            assert_eq!(
                diagnostics.await.unwrap().unwrap().document_version,
                Some(2)
            );
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn semantic_deadline_includes_gate_wait_and_cleans_pending_request() {
        let (transport, _outbound, _diag) = diagnostic_fixture();
        let gate = transport.diagnostics_gate.lock().await;
        let result = timeout(
            Duration::from_millis(250),
            transport.request_for_document(
                &fixture_path("a.rs"),
                "a",
                "textDocument/definition",
                json!({}),
                Duration::from_millis(20),
            ),
        )
        .await
        .unwrap();
        assert!(result.unwrap_err().to_string().contains("timed out"));
        drop(gate);
        assert!(transport.pending.lock().await.is_empty());
        let result = transport
            .request_for_document(
                &fixture_path("a.rs"),
                "a",
                "textDocument/definition",
                json!({}),
                Duration::from_millis(20),
            )
            .await;
        assert!(result.unwrap_err().to_string().contains("timed out"));
        assert!(transport.pending.lock().await.is_empty());
    }

    #[test]
    fn semantic_file_uris_decode_spaces_and_reject_authority_and_query() {
        let path = &fixture_path("a b#🐋.rs");
        assert_eq!(
            path_from_uri(&uri_from_path(path)).as_deref(),
            Some(path.as_path())
        );
        for uri in [
            "https://example.test/a.rs",
            "file://remote/tmp/a.rs",
            "file:///tmp/a.rs?q=1",
            "file:///tmp/a.rs#fragment",
        ] {
            assert!(path_from_uri(uri).is_none(), "{uri}");
        }
    }

    #[tokio::test]
    async fn stdio_request_deadline_includes_full_outbound_queue() {
        let (transport, _outbound, _diag) = diagnostic_fixture();
        for _ in 0..8 {
            transport.tx_outbound.try_send(vec![]).unwrap();
        }
        let error = timeout(
            Duration::from_millis(250),
            transport.request("fixture/blocked", json!({}), Duration::from_millis(20)),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert!(error.to_string().contains("timed out"));
        assert!(transport.pending.lock().await.is_empty());
    }

    #[tokio::test]
    async fn stdio_reader_bounds_and_malformed_frames_close_pending_replies() {
        let frames = [
            vec![b'x'; MAX_LSP_HEADER_BYTES + 1],
            format!("Content-Length: {}\r\n\r\n", MAX_LSP_FRAME_BYTES + 1).into_bytes(),
            b"Content-Length: 999999999999999999999999999999999\r\n\r\n".to_vec(),
            b"Content-Length: 1\r\nContent-Length: 1\r\n\r\nx".to_vec(),
            b"Missing-Length: 1\r\n\r\nx".to_vec(),
            b"Content-Length: 1\r\n\r\n{".to_vec(),
        ];
        for frame in frames {
            let (mut producer, reader) = tokio::io::duplex(MAX_LSP_HEADER_BYTES * 2);
            let (tx, rx) = mpsc::channel(8);
            let (diag, _diagnostics) = diagnostics_channel(MAX_UNREAD_DIAGNOSTIC_BYTES);
            let (outbound, _outbound_rx) = mpsc::channel(8);
            let pending = Arc::new(AsyncMutex::new(HashMap::new()));
            let (reply, receiver) = oneshot::channel();
            pending.lock().await.insert(1, reply);
            let read_task = tokio::spawn(reader_task(reader, tx));
            let dispatch = tokio::spawn(dispatcher_task(rx, diag, outbound, pending.clone()));
            producer.write_all(&frame).await.unwrap();
            assert!(
                timeout(Duration::from_secs(1), receiver)
                    .await
                    .unwrap()
                    .is_err()
            );
            read_task.await.unwrap();
            dispatch.await.unwrap();
            assert!(pending.lock().await.is_empty());
        }
    }

    #[tokio::test]
    async fn stdio_reader_preserves_fragmented_and_coalesced_valid_frames() {
        let (mut producer, reader) = tokio::io::duplex(128);
        let (tx, mut rx) = mpsc::channel(8);
        let task = tokio::spawn(reader_task(reader, tx));
        producer.write_all(b"content-length: 2\r\n").await.unwrap();
        producer
            .write_all(b"\r\n{}Content-Length: 2\r\n\r\n[]")
            .await
            .unwrap();
        assert_eq!(
            timeout(Duration::from_secs(1), rx.recv()).await.unwrap(),
            Some(json!({}))
        );
        assert_eq!(
            timeout(Duration::from_secs(1), rx.recv()).await.unwrap(),
            Some(json!([]))
        );
        drop(producer);
        task.await.unwrap();
        assert!(rx.recv().await.is_none());
    }

    #[test]
    fn parse_publish_diagnostics_rejects_overflowing_positions() {
        for (line, character) in [
            (u64::from(u32::MAX), 0_u64),
            (0_u64, u64::from(u32::MAX)),
            (u64::from(u32::MAX) + 1, 0_u64),
            (0_u64, u64::from(u32::MAX) + 1),
        ] {
            let payload = json!({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {
                    "uri": uri_from_path(&fixture_path("overflow.rs")),
                    "diagnostics": [{
                        "range": {
                            "start": { "line": line, "character": character },
                            "end": { "line": line, "character": character }
                        },
                        "severity": 1,
                        "message": "bad position"
                    }]
                }
            });
            assert!(
                parse_publish_diagnostics(&payload).is_none(),
                "position ({line}, {character}) must not panic or wrap"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdio_transport_shutdown_kills_grandchild_processes() {
        let root = tempfile::tempdir().unwrap();
        let pid_file = root.path().join("grandchild.pid");
        let script = [
            "import json, subprocess, sys",
            "p = subprocess.Popen(['sleep', '60'])",
            &format!("open({:?}, 'w').write(str(p.pid))", pid_file.to_string_lossy()),
            "raw = b''",
            "while b'\\r\\n\\r\\n' not in raw:",
            "    raw += sys.stdin.buffer.read(1)",
            "hdr, rest = raw.split(b'\\r\\n\\r\\n', 1)",
            "n = int([l.split(b':', 1)[1] for l in hdr.split(b'\\r\\n') if l.lower().startswith(b'content-length')][0])",
            "body = rest + sys.stdin.buffer.read(n - len(rest))",
            "req = json.loads(body)",
            "rep = json.dumps({'jsonrpc':'2.0','id':req['id'],'result':{'capabilities':{}}}).encode()",
            "sys.stdout.buffer.write(f'Content-Length: {len(rep)}\\r\\n\\r\\n'.encode() + rep)",
            "sys.stdout.buffer.flush()",
            "sys.stdin.buffer.read()",
        ]
        .join("\n");
        let args = vec!["-u".to_string(), "-c".to_string(), script];
        let transport =
            StdioLspTransport::spawn("python3", &args, "python", root.path().to_path_buf())
                .await
                .expect("spawn fixture lsp");
        let grandchild =
            codewhale_runtime::process_tree::read_pid_file(&pid_file, Duration::from_secs(5));
        transport.shutdown().await;
        assert!(
            codewhale_runtime::process_tree::wait_for_pid_exit(grandchild, Duration::from_secs(5),),
            "grandchild pid {grandchild} must exit when LSP transport shuts down"
        );
    }
}
