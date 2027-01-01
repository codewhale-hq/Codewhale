use super::*;

impl SessionMetadata {
    pub(super) fn is_latest_candidate_for(&self, workspace: &Path) -> bool {
        !self.archived
            && workspace_scope_matches(&self.workspace, workspace)
            && !is_empty_auto_created_session(self)
    }
}

impl SessionManager {
    pub fn latest_saved_session_id_for_workspace(
        &self,
        workspace: &Path,
    ) -> io::Result<Option<String>> {
        let catalog =
            self.scan_session_records_until(|_| true, catalog::CatalogRead::Headers, &|| false)?;
        Ok(catalog
            .into_complete()?
            .into_iter()
            .find(|(_, session)| session.is_latest_candidate_for(workspace))
            .map(|(_, session)| session.id))
    }

    pub fn list_session_headers(
        &self,
    ) -> std::io::Result<(
        Vec<SessionMetadata>,
        std::collections::HashSet<String>,
        Option<String>,
    )> {
        self.catalog_with_recovery(false)
    }

    pub(super) fn catalog_with_recovery(
        &self,
        include_usage: bool,
    ) -> std::io::Result<(
        Vec<SessionMetadata>,
        std::collections::HashSet<String>,
        Option<String>,
    )> {
        let catalog = if include_usage {
            self.scan_session_records()?
        } else {
            self.scan_session_records_until(|_| true, catalog::CatalogRead::Headers, &|| false)?
        };
        let mut warning = catalog.warning();
        let mut sessions: Vec<_> = catalog
            .records
            .into_iter()
            .map(|(_, metadata)| metadata)
            .collect();
        if include_usage {
            self.apply_late_usage_to_all(&mut sessions);
        }
        let mut positions: std::collections::HashMap<String, usize> = sessions
            .iter()
            .enumerate()
            .map(|(index, session)| (session.id.clone(), index))
            .collect();
        let saved: std::collections::HashSet<String> = positions.keys().cloned().collect();
        let mut recovery = std::collections::HashSet::new();
        let checkpoints = match self.list_checkpoints() {
            Ok(checkpoints) => checkpoints,
            Err(error) => {
                warning.get_or_insert_with(|| error.to_string());
                Vec::new()
            }
        };
        for checkpoint in checkpoints {
            if let CheckpointSource::Session(id) = &checkpoint.source
                && self.is_session_live_anywhere(id)
            {
                continue;
            }
            let metadata = match self.checkpoint_metadata(&checkpoint) {
                Ok(Some(metadata)) => metadata,
                Ok(None) => continue,
                Err(error) => {
                    warning.get_or_insert_with(|| error.to_string());
                    continue;
                }
            };
            let id = &metadata.id;
            if self.is_session_live_anywhere(id) {
                continue;
            }
            if let Some(index) = positions.get(id).copied() {
                let existing = &mut sessions[index];
                if saved.contains(id) && metadata.updated_at > existing.updated_at {
                    if !workspace_scope_matches(&metadata.workspace, &existing.workspace) {
                        warning.get_or_insert_with(|| "recovery checkpoint and saved session belong to different workspaces".to_string());
                        continue;
                    }
                    recovery.insert(id.clone());
                    let mut metadata = metadata;
                    metadata.title = existing.title.clone();
                    metadata.title_is_custom = existing.title_is_custom;
                    metadata.archived = existing.archived;
                    metadata.created_at = existing.created_at;
                    metadata.parent_session_id = existing.parent_session_id.clone();
                    metadata.forked_from_message_count = existing.forked_from_message_count;
                    metadata.runtime_store = existing.runtime_store.clone();
                    *existing = metadata;
                } else if recovery.contains(id)
                    && !saved.contains(id)
                    && metadata.updated_at > existing.updated_at
                {
                    *existing = metadata;
                }
                continue;
            }
            let Ok(path) = self.validated_session_path(id) else {
                continue;
            };
            if !matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
            {
                continue;
            }
            recovery.insert(id.clone());
            positions.insert(id.clone(), sessions.len());
            sessions.push(metadata);
        }
        if !include_usage {
            for session in &mut sessions {
                if metadata_index::needs_hydration(&session.cost) {
                    session.cost.accounted_usage_sources.clear();
                    session.cost.usage_source_fingerprints = Default::default();
                }
            }
        }
        sessions.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
        Ok((sessions, recovery, warning))
    }

    /// Second pass for one highlighted row: load the full saved metadata and
    /// the late-usage overlay. Never opens a transcript body or recovery
    /// checkpoint document; recovery headers are merged by the listing.
    pub fn hydrate_session_metadata(&self, id: &str) -> io::Result<SessionMetadata> {
        let mut metadata = self.load_session_metadata_by_id(id)?;
        self.apply_late_usage_to_metadata(&mut metadata);
        Ok(metadata)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, title: &str, model: &str, messages: usize) -> SavedSession {
        serde_json::from_value(serde_json::json!({
            "metadata": {
                "id": id,
                "title": title,
                "created_at": Utc::now(),
                "updated_at": Utc::now(),
                "message_count": messages,
                "total_tokens": 0,
                "model": model,
                "workspace": "/repo",
            },
            "messages": [],
            "system_prompt": null,
        }))
        .expect("saved session fixture")
    }

    #[test]
    fn headers_keep_sort_and_search_fields_before_hydration() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let manager = SessionManager::new(root.path().join("sessions"))?;
        let mut first = session("session-a", "Alpha work", "model-a", 7);
        first.metadata.updated_at = Utc::now() - chrono::Duration::minutes(2);
        first.metadata.archived = true;
        let second = session("session-b", "Beta work", "model-b", 3);
        manager.save_session(&first)?;
        manager.save_session(&second)?;

        let (headers, recovery, warning) = manager.list_session_headers()?;
        assert!(recovery.is_empty());
        assert!(warning.is_none());
        assert_eq!(headers.len(), 2);
        let beta = headers
            .iter()
            .find(|header| header.id == "session-b")
            .expect("beta header");
        assert_eq!(beta.title, "Beta work");
        assert_eq!(beta.workspace, PathBuf::from("/repo"));
        assert!(!beta.archived);
        assert_eq!(beta.message_count, 3);
        assert_eq!(beta.model, "model-b");
        let alpha = headers
            .iter()
            .find(|header| header.id == "session-a")
            .expect("alpha header");
        assert!(alpha.archived, "archive flag stays in the header pass");

        let hydrated = manager.hydrate_session_metadata("session-b")?;
        assert_eq!(hydrated.message_count, 3);
        assert_eq!(hydrated.model, "model-b");
        let hydrated_first = manager.hydrate_session_metadata("session-a")?;
        assert_eq!(hydrated_first.message_count, 7);
        Ok(())
    }
}
