use super::*;
use parking_lot::{Mutex, ReentrantMutex, RwLock};
use std::sync::{LazyLock, Weak, atomic::AtomicBool};

#[derive(Default)]
pub(super) struct TurnHandles {
    pub(super) mutation: Arc<ReentrantMutex<()>>,
    pub(super) index: Arc<RwLock<TurnIndex>>,
    pub(super) seed: Arc<Mutex<()>>,
    pub(super) dirty: Arc<AtomicBool>,
}

struct WeakHandles {
    mutation: Weak<ReentrantMutex<()>>,
    index: Weak<RwLock<TurnIndex>>,
    seed: Weak<Mutex<()>>,
    dirty: Weak<AtomicBool>,
}

impl WeakHandles {
    fn upgrade(&self) -> Option<TurnHandles> {
        Some(TurnHandles {
            mutation: self.mutation.upgrade()?,
            index: self.index.upgrade()?,
            seed: self.seed.upgrade()?,
            dirty: self.dirty.upgrade()?,
        })
    }
}

pub(super) fn handles_for(scope: String) -> TurnHandles {
    static STORES: LazyLock<Mutex<HashMap<String, WeakHandles>>> = LazyLock::new(Default::default);
    let mut stores = STORES.lock();
    if let Some(handles) = stores.get(&scope).and_then(WeakHandles::upgrade) {
        return handles;
    }
    stores.retain(|_, handles| handles.index.strong_count() > 0);
    let handles = TurnHandles::default();
    stores.insert(
        scope,
        WeakHandles {
            mutation: Arc::downgrade(&handles.mutation),
            index: Arc::downgrade(&handles.index),
            seed: Arc::downgrade(&handles.seed),
            dirty: Arc::downgrade(&handles.dirty),
        },
    );
    handles
}

/// Order turns by creation time, keeping routed-usage partitions beside the
/// parent they were split from. Shared by the whole-store scan and the
/// indexed per-thread listing so both return the same order.
pub(super) fn sort_turns_by_creation(out: &mut [TurnRecord]) {
    out.sort_by(|left, right| {
        let left_parent = runtime_usage_partition_parent(left);
        let right_parent = runtime_usage_partition_parent(right);
        (
            left.created_at,
            left_parent.unwrap_or(left.id.as_str()),
            left_parent.is_some(),
            left.id.as_str(),
        )
            .cmp(&(
                right.created_at,
                right_parent.unwrap_or(right.id.as_str()),
                right_parent.is_some(),
                right.id.as_str(),
            ))
    });
}

impl RuntimeThreadStore {
    /// Where the turn index is cached, beside the directories it describes.
    pub(super) fn turn_index_path(&self) -> Option<PathBuf> {
        self.threads_dir
            .parent()
            .map(|root| root.join(TURN_INDEX_CACHE_FILE))
    }

    /// The cached turn->thread map, or an empty one to rebuild from.
    ///
    /// As with the item index, a cache that cannot be trusted costs one full
    /// read, never a wrong answer.
    fn load_persisted_turn_index(&self) -> HashMap<String, PersistedTurnIndexEntry> {
        let Some(path) = self.turn_index_path() else {
            return HashMap::new();
        };
        let raw = match read_store_file(&path) {
            Ok(raw) => raw,
            Err(_) => return HashMap::new(),
        };
        match serde_json::from_str::<PersistedTurnIndex>(&raw) {
            Ok(cache) if cache.schema_version == TURN_INDEX_SCHEMA_VERSION => cache.by_turn,
            _ => HashMap::new(),
        }
    }

    pub(super) fn write_persisted_turn_index(
        &self,
        revision: u64,
        by_turn: HashMap<String, PersistedTurnIndexEntry>,
    ) -> Result<()> {
        let Some(path) = self.turn_index_path() else {
            return Ok(());
        };
        reject_symlinked_store_file(&path)?;
        let payload = serde_json::to_vec(&PersistedTurnIndex {
            schema_version: TURN_INDEX_SCHEMA_VERSION,
            by_turn,
        })?;
        let Some(_mutation) = self.turn_mutation.try_lock() else {
            return Ok(());
        };
        if self.turn_index.read().revision != revision {
            return Ok(());
        }
        codewhale_util::utils::write_atomic(&path, &payload)
            .with_context(|| format!("Failed to publish {}", path.display()))?;
        self.turn_index_differs_from_cache
            .store(false, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    /// The fields the turn index needs, without materializing the rest of the
    /// turn record.
    fn load_turn_index_reference(&self, turn_id: &str) -> Result<PersistedTurnIndexEntry> {
        let path = self.turn_path(turn_id)?;
        let raw = read_store_file(&path).with_context(|| {
            RuntimeStoreRecordFailure::new(
                RuntimeStoreOperation::Read,
                RuntimeStoreRecordKind::Turn,
                turn_id,
                &path,
            )
        })?;
        let reference: PersistedTurnIndexEntry = serde_json::from_str(&raw).with_context(|| {
            RuntimeStoreRecordFailure::new(
                RuntimeStoreOperation::Parse,
                RuntimeStoreRecordKind::Turn,
                turn_id,
                &path,
            )
        })?;
        Ok(reference)
    }

    pub(super) fn invalidate_cold_turn_cache(&self, turn: &TurnRecord, path: &Path) {
        if !self.persist_caches
            || self.turn_index.read().by_thread.is_some()
            || !path.exists()
            || !self.turn_index_path().is_some_and(|cache| cache.exists())
        {
            return;
        }
        if !self
            .load_turn_index_reference(&turn.id)
            .is_ok_and(|previous| {
                previous.thread_id == turn.thread_id && previous.created_at == turn.created_at
            })
        {
            self.drop_persisted_turn_index();
        }
    }

    fn ensure_turn_index(&self) -> Result<()> {
        self.build_turn_index(false)
    }

    /// Learn which thread each turn belongs to: one directory listing, plus a
    /// record read for every turn no earlier process has seen.
    ///
    /// A turn filename carries the turn id and nothing else, so the only way
    /// to learn a turn's thread is to open its record. The thread summary needs
    /// a page's newest turns, not the whole store: reading every turn on every
    /// request made a listing grow with the store's entire history. This pays
    /// that read once per process (and, through [`Self::cache_turn_index`],
    /// once per store), after which one thread's turns are a map lookup and a
    /// handful of record reads.
    fn build_turn_index(&self, save_partial: bool) -> Result<()> {
        if self.turn_index.read().by_thread.is_some() {
            return Ok(());
        }
        let _seed = self.turn_index_seed.lock();
        let scan_revision = {
            let mut index = self.turn_index.write();
            if index.by_thread.is_some() {
                return Ok(());
            }
            index.pending.clear();
            index.removed_during_scan.clear();
            index.revision
        };

        let turns_dir = checked_existing_runtime_store_dir(&self.turns_dir)?;
        let mut turn_ids: Vec<String> = Vec::new();
        for entry in fs::read_dir(&turns_dir)
            .with_context(|| format!("Failed to read {}", turns_dir.display()))?
        {
            let entry = entry?;
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            turn_ids.push(
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
        }

        let known = self.load_persisted_turn_index();
        let mut by_thread: HashMap<String, Vec<TurnIndexEntry>> = HashMap::new();
        let mut by_turn: HashMap<String, PersistedTurnIndexEntry> =
            HashMap::with_capacity(turn_ids.len());
        let mut unreadable = None;
        for turn_id in turn_ids {
            let (thread_id, created_at) = match known.get(&turn_id) {
                Some(entry) => (entry.thread_id.clone(), entry.created_at),
                None => {
                    #[cfg(any(test, feature = "test-support"))]
                    self.turn_dir_files_read
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    match self.load_turn_index_reference(&turn_id) {
                        Ok(reference) => (reference.thread_id, reference.created_at),
                        Err(error) if store_record_missing(&error) => continue,
                        Err(error) if save_partial => {
                            unreadable.get_or_insert(error);
                            continue;
                        }
                        Err(error) => return Err(error),
                    }
                }
            };
            by_turn.insert(
                turn_id.clone(),
                PersistedTurnIndexEntry {
                    thread_id: thread_id.clone(),
                    created_at,
                },
            );
            by_thread
                .entry(thread_id)
                .or_default()
                .push(TurnIndexEntry {
                    turn_id,
                    created_at,
                });
        }

        let differs_from_cache = by_turn != known;
        if let Some(error) = unreadable {
            if self.persist_caches
                && differs_from_cache
                && let Err(error) = self.write_persisted_turn_index(scan_revision, by_turn)
            {
                tracing::debug!(%error, "runtime turn index could not be cached");
            }
            return Err(error);
        }
        self.publish_turn_scan(by_thread, by_turn, differs_from_cache);
        Ok(())
    }

    pub(super) fn publish_turn_scan(
        &self,
        mut by_thread: HashMap<String, Vec<TurnIndexEntry>>,
        by_turn: HashMap<String, PersistedTurnIndexEntry>,
        differs_from_cache: bool,
    ) {
        let mut had_pending = false;
        let mut pending_invalidated_cache = false;
        {
            let mut index = self.turn_index.write();
            let mut owners: HashMap<String, String> = by_turn
                .into_iter()
                .map(|(turn_id, entry)| (turn_id, entry.thread_id))
                .collect();
            for removed in std::mem::take(&mut index.removed_during_scan) {
                had_pending = true;
                if let Some(previous) = owners.remove(&removed)
                    && let Some(entries) = by_thread.get_mut(&previous)
                {
                    entries.retain(|entry| entry.turn_id != removed);
                }
            }
            for (thread_id, entry) in std::mem::take(&mut index.pending) {
                had_pending = true;
                if let Some(previous) = owners.insert(entry.turn_id.clone(), thread_id.clone())
                    && previous != thread_id
                {
                    pending_invalidated_cache = true;
                    if let Some(entries) = by_thread.get_mut(&previous) {
                        entries.retain(|known| known.turn_id != entry.turn_id);
                    }
                }
                let entries = by_thread.entry(thread_id).or_default();
                if let Some(existing) = entries
                    .iter_mut()
                    .find(|known| known.turn_id == entry.turn_id)
                {
                    pending_invalidated_cache |= existing.created_at != entry.created_at;
                    existing.created_at = entry.created_at;
                } else {
                    entries.push(entry);
                }
            }
            index.by_thread = Some(by_thread);
            index.by_turn = Some(owners);
        }
        if pending_invalidated_cache && self.persist_caches {
            self.drop_persisted_turn_index();
        }
        // Reading a thread must leave the store as it found it; caching is the
        // deliberate [`Self::cache_turn_index`] call.
        if differs_from_cache || had_pending {
            self.turn_index_differs_from_cache
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Build the turn index and leave it on disk for the next process.
    pub fn cache_turn_index(&self) -> Result<()> {
        self.build_turn_index(true)?;
        if !self.persist_caches {
            return Ok(());
        }
        if !self
            .turn_index_differs_from_cache
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return Ok(());
        }
        let (revision, by_turn) = {
            let index = self.turn_index.read();
            let by_turn = index
                .by_thread
                .as_ref()
                .map(|by_thread| {
                    by_thread
                        .iter()
                        .flat_map(|(thread_id, entries)| {
                            entries.iter().map(move |entry| {
                                (
                                    entry.turn_id.clone(),
                                    PersistedTurnIndexEntry {
                                        thread_id: thread_id.clone(),
                                        created_at: entry.created_at,
                                    },
                                )
                            })
                        })
                        .collect::<HashMap<String, PersistedTurnIndexEntry>>()
                })
                .unwrap_or_default();
            (index.revision, by_turn)
        };
        if let Err(error) = self.write_persisted_turn_index(revision, by_turn) {
            tracing::debug!(%error, "runtime turn index could not be cached");
        }
        Ok(())
    }

    /// Keep the turn index current across a turn write.
    ///
    /// [`Self::save_turn`] and [`Self::save_turns_batch`] are the paths
    /// that put a turn in this store, so this makes the index exact rather
    /// than a snapshot. A write that races the directory read is queued and
    /// drained when the read publishes.
    pub(super) fn note_turn_in_index(&self, turn: &TurnRecord) {
        let entry = TurnIndexEntry {
            turn_id: turn.id.clone(),
            created_at: turn.created_at,
        };
        let mut invalidate_cache = false;
        {
            let mut index = self.turn_index.write();
            index.revision = index.revision.wrapping_add(1);
            if index.by_thread.is_none() {
                if self.turn_index_seed.try_lock().is_none() {
                    index.pending.push((turn.thread_id.clone(), entry));
                }
                return;
            }
            let previous_owner = index
                .by_turn
                .as_ref()
                .and_then(|by_turn| by_turn.get(&entry.turn_id))
                .cloned();
            if let Some(previous) = previous_owner
                && previous != turn.thread_id
            {
                invalidate_cache = true;
                if let Some(entries) = index
                    .by_thread
                    .as_mut()
                    .and_then(|by_thread| by_thread.get_mut(&previous))
                {
                    entries.retain(|known| known.turn_id != entry.turn_id);
                }
            }
            if let Some(by_turn) = index.by_turn.as_mut() {
                by_turn.insert(entry.turn_id.clone(), turn.thread_id.clone());
            }
            let entries = index
                .by_thread
                .as_mut()
                .expect("checked above")
                .entry(turn.thread_id.clone())
                .or_default();
            if let Some(existing) = entries
                .iter_mut()
                .find(|known| known.turn_id == entry.turn_id)
            {
                invalidate_cache |= existing.created_at != entry.created_at;
                existing.created_at = entry.created_at;
            } else {
                entries.push(entry);
                self.turn_index_differs_from_cache
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        if invalidate_cache && self.persist_caches {
            self.turn_index_differs_from_cache
                .store(true, std::sync::atomic::Ordering::Relaxed);
            self.drop_persisted_turn_index();
        }
    }

    /// Retire a removed turn from the in-memory index.
    pub(super) fn forget_turn_in_index(&self, turn_id: &str) {
        let mut index = self.turn_index.write();
        index.revision = index.revision.wrapping_add(1);
        self.turn_index_differs_from_cache
            .store(true, std::sync::atomic::Ordering::Relaxed);
        index.pending.retain(|(_, entry)| entry.turn_id != turn_id);
        let Some(by_turn) = index.by_turn.as_mut() else {
            if self.turn_index_seed.try_lock().is_none() {
                index.removed_during_scan.insert(turn_id.to_owned());
            }
            return;
        };
        if let Some(thread_id) = by_turn.remove(turn_id)
            && let Some(entries) = index
                .by_thread
                .as_mut()
                .and_then(|by_thread| by_thread.get_mut(&thread_id))
        {
            entries.retain(|known| known.turn_id != turn_id);
        }
    }

    /// Forget the turn index kept on disk, so the next process rebuilds it.
    pub(super) fn drop_persisted_turn_index(&self) {
        if let Some(path) = self.turn_index_path()
            && let Err(error) = remove_file_if_exists(&path)
        {
            tracing::debug!(%error, "runtime turn index cache could not be dropped");
        }
    }

    /// One thread's turn ids, oldest first, from the turn index.
    pub(super) fn turn_ids_for_thread(&self, thread_id: &str) -> Result<Vec<String>> {
        self.ensure_turn_index()?;
        let index = self.turn_index.read();
        let by_thread = index
            .by_thread
            .as_ref()
            .context("turn index must be published before it is read")?;
        let mut entries = by_thread.get(thread_id).cloned().unwrap_or_default();
        entries.sort_by(|left, right| {
            (left.created_at, left.turn_id.as_str())
                .cmp(&(right.created_at, right.turn_id.as_str()))
        });
        Ok(entries.into_iter().map(|entry| entry.turn_id).collect())
    }

    /// One thread's turns, in the same order as [`Self::list_all_turns`], read
    /// through the turn index so opening a thread touches only its own turn
    /// files (#7900).
    pub fn list_turns_for_thread(&self, thread_id: &str) -> Result<Vec<TurnRecord>> {
        validated_record_id(thread_id, "thread id")?;
        let mut out = Vec::new();
        for turn_id in self.turn_ids_for_thread(thread_id)? {
            match self.load_turn(&turn_id) {
                Ok(turn) if turn.thread_id == thread_id => out.push(turn),
                Ok(_) => {}
                Err(error) if store_record_missing(&error) => {}
                Err(error) => return Err(error),
            }
        }
        sort_turns_by_creation(&mut out);
        Ok(out)
    }
}
