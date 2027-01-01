use super::*;

impl AutomationManager {
    pub(super) fn automation_path(&self, id: &str) -> Result<PathBuf> {
        ensure_safe_storage_id("automation id", id)?;
        Ok(self.automations_dir.join(format!("{id}.json")))
    }

    pub(super) fn runs_dir_for(&self, automation_id: &str) -> Result<PathBuf> {
        ensure_safe_storage_id("automation id", automation_id)?;
        Ok(self.runs_dir.join(automation_id))
    }

    pub(super) fn trigger_path(&self, trigger_id: &str) -> Result<PathBuf> {
        ensure_safe_storage_id("trigger id", trigger_id)?;
        Ok(self.triggers_dir.join(format!("{trigger_id}.json")))
    }

    pub(super) fn stored_run(
        &self,
        run: &AutomationRunRecord,
    ) -> Result<Option<AutomationRunRecord>> {
        let sortable = self.run_path(run)?;
        if sortable.try_exists()? {
            return read_run_file(&sortable).map(Some);
        }
        let legacy = self.legacy_run_path(&run.automation_id, &run.id)?;
        if legacy.try_exists()? {
            return read_run_file(&legacy).map(Some);
        }
        Ok(None)
    }

    pub(super) fn run_path(&self, run: &AutomationRunRecord) -> Result<PathBuf> {
        ensure_safe_storage_id("run id", &run.id)?;
        Ok(self.runs_dir_for(&run.automation_id)?.join(format!(
            "{}-{}.json",
            run_file_stamp(run.created_at),
            run.id
        )))
    }

    /// Pre-sortable-name run file: `{run_id}.json` (run ids are UUIDs, so
    /// these carry no ordering hint and must be read to learn `created_at`).
    pub(super) fn legacy_run_path(&self, automation_id: &str, run_id: &str) -> Result<PathBuf> {
        ensure_safe_storage_id("run id", run_id)?;
        Ok(self
            .runs_dir_for(automation_id)?
            .join(format!("{run_id}.json")))
    }

    /// Terminal-run archive for one automation. Lives beside — never inside —
    /// the live `runs/` tree so `list_runs` and scheduler scans cannot see it.
    pub(super) fn archive_dir_for(&self, automation_id: &str) -> Result<PathBuf> {
        ensure_safe_storage_id("automation id", automation_id)?;
        Ok(self.archive_dir.join(automation_id))
    }

    /// Archived run file name: the same sortable `{stamp}-{run_id}.json` shape
    /// as live runs, so legacy-named runs are normalized when archived.
    pub(super) fn archive_run_path(&self, run: &AutomationRunRecord) -> Result<PathBuf> {
        ensure_safe_storage_id("run id", &run.id)?;
        Ok(self.archive_dir_for(&run.automation_id)?.join(format!(
            "{}-{}.json",
            run_file_stamp(run.created_at),
            run.id
        )))
    }
}
