use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::artifact::Artifact;
use super::{VerifiedCandidateEvaluator, candidate_id, git_text, hash, validate_scope};

pub(super) struct ParentSeed {
    pub(super) candidate_id: String,
    pub(super) artifact_id: String,
    pub(super) worktree: Option<PathBuf>,
}

impl VerifiedCandidateEvaluator {
    pub(in crate::tools::workflow) fn has_staged_parent(&self, child_id: &str) -> bool {
        self.parents
            .get(child_id)
            .is_some_and(|parent| parent.worktree.is_none())
    }

    pub(in crate::tools::workflow) fn stage_parent(
        &mut self,
        child_id: &str,
        parent_id: &str,
    ) -> Result<Value, String> {
        candidate_id(child_id)?;
        candidate_id(parent_id)?;
        if child_id == parent_id
            || self.evaluated.contains_key(child_id)
            || self.parents.contains_key(child_id)
            || self
                .root
                .join(format!("{child_id}-evaluation.json"))
                .exists()
        {
            return Err("child candidate identifier is invalid or already claimed".to_string());
        }
        let artifact = self.load_seedable_parent(parent_id)?;
        self.verify_frozen_inputs()?;
        let receipt = json!({
            "candidate_id": child_id,
            "parent_candidate_id": parent_id,
            "parent_artifact_id": artifact.artifact_id,
        });
        self.parents.insert(
            child_id.to_string(),
            ParentSeed {
                candidate_id: parent_id.to_string(),
                artifact_id: artifact.artifact_id,
                worktree: None,
            },
        );
        Ok(receipt)
    }

    pub(in crate::tools::workflow) fn seed_worktree(
        &mut self,
        child_id: &str,
        worktree: &Path,
    ) -> Result<(), String> {
        let parent = self
            .parents
            .get(child_id)
            .filter(|parent| parent.worktree.is_none())
            .ok_or("candidate has no staged parent waiting for a worktree")?;
        self.verify_frozen_inputs()?;
        let worktree = self.verify_candidate_worktree(worktree)?;
        let top = PathBuf::from(git_text(&worktree, &["rev-parse", "--show-toplevel"])?);
        if top.canonicalize().map_err(|error| error.to_string())? != worktree {
            return Err("parent seed target is not a worktree root".to_string());
        }
        let status = git_text(
            &worktree,
            &["status", "--porcelain", "--untracked-files=normal"],
        )?;
        if status.lines().any(|line| line != "?? .codewhale/") {
            return Err("child worktree is not clean before its parent seed".to_string());
        }
        let artifact = self.load_seedable_parent(&parent.candidate_id)?;
        if artifact.artifact_id != parent.artifact_id {
            return Err("sealed parent artifact identity changed before seed".to_string());
        }
        self.store.seed_worktree(&artifact, &worktree)?;
        if let Some(parent) = self.parents.get_mut(child_id) {
            parent.worktree = Some(worktree);
        }
        Ok(())
    }

    pub(super) fn parent_artifact_ids(
        &self,
        child_id: &str,
        worktree: &Path,
    ) -> Result<Vec<String>, String> {
        let Some(parent) = self.parents.get(child_id) else {
            return Ok(Vec::new());
        };
        match &parent.worktree {
            Some(seeded) if seeded == worktree => Ok(vec![parent.artifact_id.clone()]),
            Some(_) => Err("candidate worktree is not the one its parent was seeded into".into()),
            None => Err("staged parent was never written into a candidate worktree".into()),
        }
    }

    fn load_seedable_parent(&self, parent_id: &str) -> Result<Artifact, String> {
        let receipt = self
            .evaluated
            .get(parent_id)
            .ok_or("missing verified parent evaluation")?;
        if !matches!(
            receipt.get("status").and_then(Value::as_str),
            Some("PASS" | "FAIL")
        ) {
            return Err("only in-scope PASS or FAIL candidates can seed a child".to_string());
        }
        let artifact = self.load_sealed(parent_id, receipt)?;
        validate_scope(
            &artifact,
            &self.spec.allowed_write_roots,
            &self.spec.protected_paths,
        )?;
        Ok(artifact)
    }

    pub(super) fn load_sealed(&self, id: &str, receipt: &Value) -> Result<Artifact, String> {
        let bytes = fs::read(self.root.join("artifacts").join(format!("{id}.json")))
            .map_err(|error| error.to_string())?;
        if receipt
            .get("artifact_manifest_sha256")
            .and_then(Value::as_str)
            != Some(hash(&bytes).as_str())
        {
            return Err("sealed artifact manifest changed".to_string());
        }
        self.store.load(id)
    }

    pub(super) fn verify_candidate_worktree(&self, worktree: &Path) -> Result<PathBuf, String> {
        let worktree = worktree.canonicalize().map_err(|error| error.to_string())?;
        if worktree == self.repo
            || git_text(&worktree, &["rev-parse", "HEAD"])? != self.spec.baseline_sha
        {
            return Err(
                "candidate worktree starting HEAD differs from frozen baseline".to_string(),
            );
        }
        let common_dir = |cwd: &Path| -> Result<PathBuf, String> {
            let raw = git_text(cwd, &["rev-parse", "--git-common-dir"])?;
            let path = PathBuf::from(raw);
            let path = if path.is_absolute() {
                path
            } else {
                cwd.join(path)
            };
            path.canonicalize().map_err(|error| error.to_string())
        };
        if common_dir(&worktree)? != common_dir(&self.repo)? {
            return Err("candidate worktree does not belong to frozen repository".to_string());
        }
        Ok(worktree)
    }
}
