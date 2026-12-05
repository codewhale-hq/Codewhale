use std::io::{self, Read};
use std::path::{Component, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{SkillSource, ToolContext, ToolError, discover_for_workspace, spawn_skill_task};

const SOURCE_LIMIT: u64 = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    name: String,
    path: PathBuf,
    sha256: Option<String>,
}

pub(in crate::tools) struct ScriptLaunch {
    pub program: String,
    pub args: Vec<String>,
    pub input: String,
    pub witness: LaunchWitness,
    receipt: Value,
}

#[derive(Clone)]
pub(in crate::tools) struct LaunchWitness {
    bytes: Vec<u8>,
    observed: Arc<AtomicBool>,
}

impl LaunchWitness {
    pub(in crate::tools) fn consume_prefix(&self, reader: &mut impl Read) -> io::Result<Vec<u8>> {
        let mut prefix = Vec::new();
        for byte in &self.bytes {
            let mut next = [0];
            match reader.read_exact(&mut next) {
                Ok(()) => prefix.push(next[0]),
                Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(prefix),
                Err(err) => return Err(err),
            }
            if next[0] != *byte {
                return Ok(prefix);
            }
        }
        self.observed.store(true, Ordering::Release);
        Ok(Vec::new())
    }

    pub(in crate::tools) fn observed(&self) -> bool {
        self.observed.load(Ordering::Acquire)
    }
}

impl ScriptLaunch {
    pub(in crate::tools) async fn prepare(
        request: Value,
        command: String,
        context: &ToolContext,
    ) -> Result<Self, ToolError> {
        let request: Request = serde_json::from_value(request)
            .map_err(|err| ToolError::invalid_input(format!("invalid skill_script: {err}")))?;
        let discovery_context = context.clone();
        let name = request.name.clone();
        let companion = request.path.clone();
        let (skill_name, skill_path) =
            spawn_skill_task(move || Self::locate(&name, &companion, &discovery_context))
                .await
                .map_err(|err| ToolError::execution_failed(err.to_string()))??;
        let root = skill_path
            .parent()
            .ok_or_else(|| ToolError::invalid_input("missing skill directory"))?;
        let root = tokio::fs::canonicalize(root)
            .await
            .map_err(|err| ToolError::execution_failed(err.to_string()))?;
        let context = context.clone();
        spawn_skill_task(move || {
            Self::resolve(request, &command, &context, skill_name, skill_path, root)
        })
        .await
        .map_err(|err| ToolError::execution_failed(err.to_string()))?
    }

    fn locate(
        name: &str,
        companion: &std::path::Path,
        context: &ToolContext,
    ) -> Result<(String, PathBuf), ToolError> {
        let registry = discover_for_workspace(
            &context.workspace,
            context.skills_dir.as_deref(),
            &context.skills_config,
            context.plugin_registry.as_deref(),
        );
        let state =
            codewhale_runtime::skill_state::SkillStateStore::load_default().map_err(|e| {
                ToolError::permission_denied(format!("cannot verify skill activation: {e}"))
            })?;
        let skill = registry
            .get(name)
            .filter(|skill| {
                matches!(skill.source, SkillSource::Native)
                    && skill.invocation.model_invocable()
                    && state.is_enabled_with_legacy(
                        &skill.name,
                        skill.legacy_activation_name.as_deref(),
                    )
            })
            .ok_or_else(|| {
                ToolError::permission_denied(
                    "skill_script requires an enabled, model-invocable native skill",
                )
            })?;
        super::ensure_loadable_skill(
            skill,
            &context.workspace,
            context.plugin_registry.as_deref(),
        )?;
        let root = skill
            .path
            .parent()
            .ok_or_else(|| ToolError::invalid_input("missing skill directory"))?;
        if companion
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
            || !super::collect_companion_files(skill).contains(&root.join(companion))
        {
            return Err(ToolError::invalid_input(
                "skill_script.path must name a listed companion relative to the skill directory",
            ));
        }
        Ok((skill.name.clone(), skill.path.clone()))
    }

    fn resolve(
        request: Request,
        command: &str,
        context: &ToolContext,
        skill_name: String,
        skill_path: PathBuf,
        root: PathBuf,
    ) -> Result<Self, ToolError> {
        let path = root.join(&request.path);
        let path = PathBuf::from(crate::mcp::strip_windows_verbatim_for_child(&path));
        let path_text = path
            .to_str()
            .ok_or_else(|| ToolError::invalid_input("skill script path must be UTF-8"))?;
        let argv =
            shell_words::split(command).map_err(|e| ToolError::invalid_input(e.to_string()))?;
        let interpreter = argv.first().map(String::as_str).unwrap_or_default();
        let extension = request.path.extension().and_then(|ext| ext.to_str());
        if !matches!(
            (interpreter, extension),
            ("node", Some("mjs")) | ("bash" | "sh", Some("sh"))
        ) {
            return Err(ToolError::invalid_input(
                "skill_script requires node for .mjs or bash/sh for .sh",
            ));
        }
        if !cfg!(unix) && interpreter != "node" {
            return Err(ToolError::not_available(
                "verified shell script launches require Unix file descriptors",
            ));
        }
        let expected_command = shell_words::join(
            [interpreter, path_text]
                .into_iter()
                .chain(argv.iter().skip(2).map(String::as_str)),
        );
        if expected_command != command {
            return Err(ToolError::invalid_input(format!(
                "use the exact command {expected_command}"
            )));
        }
        let mut bytes = Vec::new();
        codewhale_util::fs_confined::open_read(&root, &root.join(&request.path))
            .and_then(|file| file.take(SOURCE_LIMIT + 1).read_to_end(&mut bytes))
            .map_err(|e| {
                ToolError::execution_failed(format!("could not read skill companion: {e}"))
            })?;
        if bytes.len() as u64 > SOURCE_LIMIT {
            return Err(ToolError::invalid_input("skill script exceeds 256 KiB"));
        }
        let digest = codewhale_runtime::hashing::sha256_hex(bytes);
        if request
            .sha256
            .as_ref()
            .is_some_and(|expected| expected != &digest)
        {
            return Err(ToolError::permission_denied("skill script digest changed"));
        }
        let executable = crate::tools::shell::resolve_readonly_program("node", &context.workspace)
            .map_err(|e| ToolError::not_available(e.to_string()))?;
        let runtime =
            crate::tools::shell::resolve_readonly_program(interpreter, &context.workspace)
                .map_err(|e| ToolError::not_available(e.to_string()))?;
        let marker = format!("codewhale-skill-launch-{}", uuid::Uuid::new_v4().simple());
        let settings = json!({"sha256":digest, "marker":marker, "maxBytes":SOURCE_LIMIT, "runtime":interpreter, "executable":runtime});
        let entry = include_str!("script-entry.mjs");
        let mut args = if interpreter == "node" {
            let encoded = base64::engine::general_purpose::STANDARD.encode(entry);
            vec![
                "--preserve-symlinks-main".into(),
                "--import".into(),
                format!("data:text/javascript;base64,{encoded}"),
            ]
        } else {
            vec![
                "--input-type=module".into(),
                "--eval".into(),
                entry.into(),
                "--".into(),
            ]
        };
        args.extend(argv.into_iter().skip(1));
        Ok(Self {
            program: executable
                .into_os_string()
                .into_string()
                .map_err(|_| ToolError::not_available("Node path must be UTF-8"))?,
            args,
            input: settings.to_string(),
            witness: LaunchWitness {
                bytes: format!("\u{1e}{marker}\u{1f}\n").into_bytes(),
                observed: Arc::default(),
            },
            receipt: json!({"skill_name": skill_name, "skill_path":skill_path, "skill_source":"native", "skill_invocation":"script", "script_path":path, "script_sha256":digest}),
        })
    }

    pub(in crate::tools) fn receipt(&self) -> Option<&Value> {
        self.witness.observed().then_some(&self.receipt)
    }
}
