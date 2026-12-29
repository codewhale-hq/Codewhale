use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use serde::Serialize;
use serde_json::Value;

use super::acp::offered_value;
use crate::fleet::agents::ExternalAgentLaunch;

const MAX_METHODS: usize = 8;
const MAX_ARGS: usize = 32;
const MAX_ENV: usize = 16;
const MAX_ARG_BYTES: usize = 1024;
const MAX_NAME_CHARS: usize = 80;
const MAX_DESCRIPTION_CHARS: usize = 400;

const GUARDED_ENV: &[&str] = &[
    "PATH",
    "PATHEXT",
    "COMSPEC",
    "SHELL",
    "HOME",
    "USERPROFILE",
    "ENV",
    "BASH_ENV",
    "NODE_OPTIONS",
    "NODE_PATH",
    "NODE_EXTRA_CA_CERTS",
    "RUBYOPT",
    "RUBYLIB",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
];
const GUARDED_ENV_PREFIXES: &[&str] = &[
    "LD_",
    "DYLD_",
    "PYTHON",
    "PERL5",
    "SSL_",
    "NODE_TLS_",
    "CODEWHALE_",
    "DEEPSEEK_",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SignInKind {
    Agent,
    Terminal {
        args: Vec<String>,
        env: BTreeMap<String, String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SignInMethod {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(flatten)]
    pub kind: SignInKind,
}

impl SignInMethod {
    pub fn needs_terminal(&self) -> bool {
        matches!(self.kind, SignInKind::Terminal { .. })
    }

    fn parse(value: &Value) -> Option<Self> {
        let id = offered_value(value.get("id"))?;
        let kind = match value.get("type") {
            None | Some(Value::Null) => SignInKind::Agent,
            Some(Value::String(kind)) if kind == "agent" => SignInKind::Agent,
            Some(Value::String(kind)) if kind == "terminal" => SignInKind::Terminal {
                args: terminal_args(value.get("args"))?,
                env: terminal_env(value.get("env"))?,
            },
            Some(_) => return None,
        };
        Some(Self {
            name: shown(value.get("name"), MAX_NAME_CHARS).unwrap_or_else(|| id.clone()),
            description: shown(value.get("description"), MAX_DESCRIPTION_CHARS),
            id,
            kind,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentSignInOffer {
    pub agent_id: String,
    pub agent_name: String,
    #[serde(rename = "login_command", skip_serializing_if = "Option::is_none")]
    pub login: Option<&'static str>,
    pub methods: Vec<SignInMethod>,
    #[serde(skip)]
    pub(crate) launch: Option<ExternalAgentLaunch>,
    #[serde(skip)]
    pub(crate) cwd: PathBuf,
}

impl AgentSignInOffer {
    pub fn method(&self, id: &str) -> Option<&SignInMethod> {
        self.methods.iter().find(|method| method.id == id)
    }

    fn terminal_parts(
        &self,
        id: &str,
    ) -> Option<(
        &ExternalAgentLaunch,
        &Vec<String>,
        &BTreeMap<String, String>,
    )> {
        let SignInKind::Terminal { args, env } = &self.method(id)?.kind else {
            return None;
        };
        Some((self.launch.as_ref()?, args, env))
    }

    pub fn terminal_command(&self, id: &str) -> Option<Command> {
        let (launch, args, env) = self.terminal_parts(id)?;
        let mut command = Command::new(&launch.program);
        codewhale_runtime::child_env::apply_to_command(&mut command, launch.env.iter().chain(env));
        command.args(&launch.args).args(args).current_dir(&self.cwd);
        Some(command)
    }

    pub fn terminal_command_text(&self, id: &str) -> Option<String> {
        let (launch, args, env) = self.terminal_parts(id)?;
        let quote = |text: &str| {
            shlex::try_quote(text)
                .map(|quoted| quoted.into_owned())
                .unwrap_or_else(|_| text.to_string())
        };
        Some(
            env.iter()
                .map(|(name, value)| format!("{name}={}", quote(value)))
                .chain(std::iter::once(quote(&launch.program.to_string_lossy())))
                .chain(launch.args.iter().chain(args).map(|arg| quote(arg)))
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
}

fn shown(value: Option<&Value>, max_chars: usize) -> Option<String> {
    let text: String = value?
        .as_str()?
        .chars()
        .filter(|ch| !ch.is_control() && !crate::session_manager::is_title_format_char(*ch))
        .take(max_chars)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

pub fn parse_methods(value: Option<&Value>) -> Vec<SignInMethod> {
    let mut methods: Vec<SignInMethod> = Vec::new();
    for method in value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(SignInMethod::parse)
    {
        if methods.len() == MAX_METHODS {
            break;
        }
        if methods.iter().all(|known| known.id != method.id) {
            methods.push(method);
        }
    }
    methods
}

fn plain(text: &str) -> bool {
    text.len() <= MAX_ARG_BYTES
        && !text
            .chars()
            .any(|ch| ch.is_control() || crate::session_manager::is_title_format_char(ch))
}

fn terminal_args(value: Option<&Value>) -> Option<Vec<String>> {
    let args = match value {
        None | Some(Value::Null) => return Some(Vec::new()),
        Some(value) => value.as_array()?,
    };
    if args.len() > MAX_ARGS {
        return None;
    }
    args.iter()
        .map(|arg| arg.as_str().filter(|arg| plain(arg)).map(str::to_string))
        .collect()
}

fn terminal_env(value: Option<&Value>) -> Option<BTreeMap<String, String>> {
    let env = match value {
        None | Some(Value::Null) => return Some(BTreeMap::new()),
        Some(value) => value.as_object()?,
    };
    if env.len() > MAX_ENV {
        return None;
    }
    env.iter()
        .map(|(name, value)| {
            let value = value.as_str().filter(|value| plain(value))?;
            allowed_env_name(name).then(|| (name.clone(), value.to_string()))
        })
        .collect()
}

fn allowed_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with(|ch: char| ch.is_ascii_digit())
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        && !GUARDED_ENV.contains(&upper.as_str())
        && !GUARDED_ENV_PREFIXES
            .iter()
            .any(|prefix| upper.starts_with(prefix))
        && !upper.ends_with("_PROXY")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_methods_codewhale_can_run_without_a_credential_are_offered() {
        let methods = parse_methods(Some(&json!([
            { "id": "browser", "name": "Browser\u{1b}[31m", "description": "Opens a page" },
            { "id": "browser", "name": "Duplicate" },
            { "id": "typed", "type": "agent" },
            { "id": "tty", "type": "terminal", "name": "Setup", "args": ["--setup"], "env": { "AGENT_MODE": "setup" } },
            { "id": "key", "type": "env_var", "name": "API key", "vars": [{ "name": "AGENT_KEY" }] },
            { "id": "later", "type": "something_new", "name": "Later" },
            { "id": "", "name": "No id" },
            { "name": "Missing id" },
        ])));
        let ids: Vec<&str> = methods.iter().map(|method| method.id.as_str()).collect();
        assert_eq!(ids, ["browser", "typed", "tty"]);
        assert_eq!(methods[0].name, "Browser[31m");
        assert_eq!(methods[1].name, "typed");
        assert_eq!(
            methods[2].kind,
            SignInKind::Terminal {
                args: vec!["--setup".to_string()],
                env: BTreeMap::from([("AGENT_MODE".to_string(), "setup".to_string())]),
            }
        );
        assert!(parse_methods(None).is_empty());
        assert!(parse_methods(Some(&json!("browser"))).is_empty());
    }

    #[test]
    fn a_terminal_method_cannot_change_what_runs_or_where_it_connects() {
        for name in [
            "PATH",
            "Path",
            "LD_PRELOAD",
            "DYLD_INSERT_LIBRARIES",
            "NODE_OPTIONS",
            "PYTHONPATH",
            "https_proxy",
            "SSL_CERT_FILE",
            "CODEWHALE_HOME",
            "BAD=NAME",
            "",
        ] {
            let offered = json!([
                { "id": "tty", "type": "terminal", "name": "Setup", "env": { name: "x" } }
            ]);
            assert!(parse_methods(Some(&offered)).is_empty(), "{name}");
        }
        for args in [json!("--setup"), json!([1]), json!(["a\nb"])] {
            let offered = json!([{ "id": "tty", "type": "terminal", "name": "S", "args": args }]);
            assert!(parse_methods(Some(&offered)).is_empty(), "{args}");
        }
    }
}
