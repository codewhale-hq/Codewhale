//! Which Codewhale is running, and which other builds could run instead.

use std::path::PathBuf;

use codewhale_release::other_builds::{OtherBuild, other_builds};
use codewhale_util::utils::display_path;

pub(crate) struct DoctorExecutable {
    pub(crate) path: Option<PathBuf>,
    pub(crate) others: Vec<OtherBuild>,
}

impl DoctorExecutable {
    pub(crate) fn inspect() -> Self {
        let path = std::env::current_exe().ok();
        let others = path.as_deref().map(other_builds).unwrap_or_default();
        Self { path, others }
    }

    pub(crate) fn running_line(&self) -> String {
        format!(
            "Codewhale {} is running from {}",
            env!("CODEWHALE_BUILD_VERSION"),
            self.path
                .as_deref()
                .map_or_else(|| "an unknown path".to_string(), display_path)
        )
    }

    pub(crate) fn other_lines(&self) -> Vec<String> {
        self.others
            .iter()
            .map(|other| {
                format!(
                    "{}{} is a different build: {}",
                    display_path(&other.path),
                    if other.first_on_path {
                        ", which your shell runs,"
                    } else {
                        ""
                    },
                    match other.build.as_deref() {
                        Some(build) if build == env!("CODEWHALE_BUILD_VERSION") =>
                            format!("{build}, same version but different file"),
                        Some(build) => build.to_string(),
                        None => "version unknown (not run)".to_string(),
                    }
                )
            })
            .collect()
    }

    pub(crate) fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "path": self.path,
            "build": env!("CODEWHALE_BUILD_VERSION"),
            "other_builds": self.others.iter().map(|other| serde_json::json!({
                "path": other.path,
                "build": other.build,
                "first_on_path": other.first_on_path,
            })).collect::<Vec<_>>(),
        })
    }
}
