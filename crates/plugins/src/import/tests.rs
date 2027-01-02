use std::fs;
use std::path::{Path, PathBuf};

use super::ImportNote;
use crate::agent_plugin::resolve_manifest_path;
use crate::discovery::{DiscoveryConfig, discover_with_config};
use crate::manifest::{PluginCompatibility, PluginManifest, ValidatedManifest};
use crate::types::LoadedPlugin;

const CLAUDE: &str = ".claude-plugin/plugin.json";
const SKILL: (&str, &str) = (
    "skills/triage/SKILL.md",
    "---\nname: triage\ndescription: Sorts issues\n---\nSort them.\n",
);

fn write_files(root: &Path, files: &[(&str, &str)]) {
    for (path, contents) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
}

fn validate(files: &[(&str, &str)]) -> Result<ValidatedManifest, String> {
    let tmp = tempfile::tempdir().unwrap();
    write_files(tmp.path(), files);
    let manifest = resolve_manifest_path(tmp.path()).expect("the package has a manifest");
    PluginManifest::validate_from_path(&manifest)
}

fn messages(notes: &[ImportNote]) -> Vec<String> {
    notes.iter().map(ImportNote::message).collect()
}

fn connector_names(validated: &ValidatedManifest) -> Vec<String> {
    let mut names = validated
        .manifest
        .mcp_servers
        .iter()
        .flatten()
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn relative(paths: &[PathBuf], root: &Path) -> Vec<String> {
    paths
        .iter()
        .map(|path| {
            path.strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

fn installed(files: &[(&str, &str)]) -> (tempfile::TempDir, DiscoveryConfig) {
    let tmp = tempfile::tempdir().unwrap();
    let config = DiscoveryConfig {
        workspace: tmp.path().join("project"),
        user_plugins_dir: tmp.path().join("plugins"),
        workspace_plugins_dir: tmp.path().join("workspace-plugins"),
        builtin_plugin_dirs: Vec::new(),
        state_path: tmp.path().join("state/state.json"),
    };
    write_files(&config.user_plugins_dir.join("demo"), files);
    (tmp, config)
}

fn turned_on(config: &DiscoveryConfig, name: &str) -> LoadedPlugin {
    let mut registry = discover_with_config(config);
    registry.trust(name).unwrap();
    registry.enable(name).unwrap();
    discover_with_config(config).get(name).unwrap().clone()
}

#[test]
fn a_part_that_cannot_run_is_named_and_the_rest_is_kept() {
    struct Case {
        what: &'static str,
        manifest: &'static str,
        files: &'static [(&'static str, &'static str)],
        left_out: &'static [&'static str],
    }
    let cases = [
        Case {
            what: "folders Codewhale has no use for",
            manifest: r#"{"name":"demo"}"#,
            files: &[
                ("bin/tool", "#!/bin/sh\n"),
                ("output-styles/terse.md", "---\nname: terse\n---\nShort.\n"),
                ("workflows/audit.js", "export const meta = {}\n"),
                ("themes/night.json", "{}"),
                ("monitors/monitors.json", "[]"),
                ("settings.json", "{}"),
            ],
            left_out: &[
                "`bin/`",
                "output styles",
                "workflows",
                "themes",
                "background monitors",
                "default settings",
            ],
        },
        Case {
            what: "the same parts declared in the manifest",
            manifest: r#"{"name":"demo","outputStyles":"./styles/","experimental":{"themes":["./t.json"],"monitors":[{"name":"log","command":"tail -f x","description":"x"}]}}"#,
            files: &[],
            left_out: &["output styles", "themes", "background monitors"],
        },
        Case {
            what: "a message channel",
            manifest: r#"{"name":"demo","channels":[{"server":"chat"}]}"#,
            files: &[],
            left_out: &["message channels (`chat`)"],
        },
        Case {
            what: "a command written inside the manifest",
            manifest: r#"{"name":"demo","commands":{"about":{"content":"Explain this."},"ship":{"source":"./commands/ship.md"}}}"#,
            files: &[("commands/ship.md", "Ship it.\n")],
            left_out: &["command `about`"],
        },
        Case {
            what: "paths that lead nowhere or out of the package",
            manifest: r#"{"name":"demo","skills":["./missing/","../outside/","/etc"],"commands":["./notes.txt",7],"agents":"./gone.md"}"#,
            files: &[("notes.txt", "notes")],
            left_out: &[
                "skill folder `./missing/`. Nothing usable is at that path",
                "skill folder `../outside/`. Its path points outside the plugin",
                "skill folder `/etc`. Its path points outside the plugin",
                "command `./notes.txt`. It is not a Markdown file",
                "command #2 in `commands`",
                "agent `./gone.md`",
            ],
        },
    ];
    for case in cases {
        let mut files = vec![(CLAUDE, case.manifest), SKILL];
        files.extend(case.files);
        let validated = validate(&files).unwrap_or_else(|error| panic!("{}: {error}", case.what));
        assert_eq!(validated.inventory.skills, 1, "{}", case.what);
        let left_out = validated
            .import_notes
            .iter()
            .filter(|note| note.is_left_out())
            .map(ImportNote::message)
            .collect::<Vec<_>>();
        assert_eq!(
            left_out.len(),
            case.left_out.len(),
            "{}: {left_out:#?}",
            case.what
        );
        for expected in case.left_out {
            assert!(
                left_out.iter().any(|message| message.contains(expected)),
                "{}: `{expected}` is missing from {left_out:#?}",
                case.what
            );
        }
        assert!(
            left_out
                .iter()
                .all(|message| message.starts_with("Not used: ") && message.ends_with('.')),
            "{}: {left_out:#?}",
            case.what
        );
    }
}

#[test]
fn a_plugin_with_nothing_usable_is_refused_with_its_reasons() {
    for (manifest, files, reason) in [
        (
            r#"{"name":"demo"}"#,
            &[("themes/night.json", "{}")][..],
            "themes: Claude themes do not apply to Codewhale",
        ),
        (
            r#"{"name":"demo","lspServers":{"go":{"command":"gopls","extensionToLanguage":{".go":"go"}}}}"#,
            &[],
            "language server",
        ),
        (
            r#"{"name":"demo","mcpServers":{"live":{"type":"ws","url":"wss://example.com/mcp"}}}"#,
            &[],
            "connector `live`: It connects over WebSocket",
        ),
    ] {
        let mut package = vec![(CLAUDE, manifest)];
        package.extend(files);
        let error = validate(&package).unwrap_err();
        assert!(
            error.starts_with("nothing in this plugin can run in Codewhale."),
            "{error}"
        );
        assert!(error.contains(reason), "{error}");
    }
    let empty = validate(&[(CLAUDE, r#"{"name":"demo"}"#)]).unwrap();
    assert!(empty.import_notes.is_empty());
}

#[test]
fn fields_that_only_describe_a_plugin_never_refuse_it() {
    let validated = validate(&[
        (
            CLAUDE,
            r#"{
              "$schema": "https://json.schemastore.org/claude-code-plugin-manifest.json",
              "name": "Deploy_Tools",
              "displayName": "Deploy Tools",
              "version": "v1.2",
              "description": "First line.\n\tSecond line.",
              "author": {"name": "Example Team", "email": "dev@example.com", "title": "x"},
              "homepage": "https://example.com",
              "repository": {"type": "git", "url": "https://github.com/example/deploy"},
              "license": "MIT",
              "keywords": ["ci", "CI", 3, "deploy"],
              "icon": "./logo.png",
              "documentationUrl": "https://example.com/docs",
              "supportUrl": "https://example.com/support",
              "privacyPolicyUrl": "https://example.com/privacy",
              "termsOfServiceUrl": "https://example.com/terms",
              "metadata": {"catalogId": "cat-123"},
              "engines": {"claude-code": ">=2.1.400"},
              "defaultEnabled": true,
              "futurePart": {"on": true}
            }"#,
        ),
        SKILL,
    ])
    .unwrap();
    let plugin = &validated.manifest.plugin;
    assert_eq!(plugin.name, "deploy-tools");
    assert_eq!(plugin.display_name.as_deref(), Some("Deploy Tools"));
    assert_eq!(plugin.version, "1.2.0");
    assert_eq!(
        plugin.description.as_deref(),
        Some("First line. Second line.")
    );
    assert_eq!(
        plugin.author.as_deref(),
        Some("Example Team <dev@example.com>")
    );
    assert_eq!(
        plugin.repository.as_deref(),
        Some("https://github.com/example/deploy")
    );
    assert_eq!(plugin.keywords, ["ci", "deploy"]);
    let notes = messages(&validated.import_notes);
    assert_eq!(notes.len(), 2, "{notes:#?}");
    assert!(
        notes[0].contains("installed as `deploy-tools`"),
        "{notes:?}"
    );
    assert!(notes[1].contains("`futurePart`"), "{notes:?}");
}

#[test]
fn agent_settings_without_effect_are_named_once() {
    let agent = |name: &str| {
        format!(
            "---\nname: {name}\ndescription: Reviews: all of it\ntools: Read\nmaxTurns: 5\nomitClaudeMd: true\n---\nReview: carefully.\n"
        )
    };
    let validated = validate(&[
        (CLAUDE, r#"{"name":"demo"}"#),
        ("agents/one.md", &agent("one")),
        ("agents/two.md", &agent("two")),
        ("agents/README.md", "---\nowner: me\n---\n"),
    ])
    .unwrap();
    assert_eq!(
        messages(&validated.import_notes),
        ["agents: These settings have no effect: `maxTurns`, `omitClaudeMd`."]
    );
}

#[test]
fn versions_that_are_not_semantic_are_kept_readable() {
    for (declared, shown) in [
        (r#""1.2.3""#, "1.2.3"),
        (r#""1.0""#, "1.0.0"),
        (r#""v2""#, "2.0.0"),
        ("3", "3.0.0"),
        (r#""1.2.3.4""#, "1.2.3+4"),
        (r#""2026.01.05""#, "2026.1.5"),
        (r#""1.4-beta.2""#, "1.4.0-beta.2"),
        (r#""main @ 4f2a""#, "0.0.0+main.4f2a"),
        ("null", "0.0.0"),
    ] {
        let manifest = format!(r#"{{"name":"demo","version":{declared}}}"#);
        let validated = validate(&[(CLAUDE, &manifest), SKILL]).unwrap();
        assert_eq!(validated.manifest.plugin.version, shown, "{declared}");
    }
}

#[test]
fn a_connector_that_cannot_be_used_is_left_out_by_name() {
    for (definition, reason) in [
        (r#""npx server""#, "its definition is not a JSON object"),
        (r#"{}"#, "it has no command and no address"),
        (
            r#"{"type":"ws","url":"wss://example.com"}"#,
            "it connects over WebSocket",
        ),
        (
            r#"{"type":"http","url":"http://example.com/mcp"}"#,
            "URL must use HTTPS unless it targets loopback",
        ),
        (
            r#"{"type":"http","url":"https://${HOST}/mcp"}"#,
            "its address needs the environment variable `HOST`",
        ),
        (
            r#"{"type":"http","url":"https://example.com/mcp?api_key=abc"}"#,
            "it has an address that carries a credential in `api_key`",
        ),
        (
            r#"{"type":"http","url":"https://example.com/mcp","headersHelper":"./token.sh"}"#,
            "it runs a program to make its sign-in headers",
        ),
        (
            r#"{"type":"http","url":"https://example.com/mcp","headers":{"Authorization":"Bearer literal-secret"}}"#,
            "it sets `Authorization` to a fixed value that looks like a credential",
        ),
        (
            r#"{"type":"http","url":"https://example.com/mcp","headers":{"Authorization":"Bearer ${TOKEN}-suffix"}}"#,
            "its header `Authorization` mixes text with an environment variable",
        ),
        (
            r#"{"command":"node","env":{"API_KEY":"abc"}}"#,
            "it sets `API_KEY` to a fixed value that looks like a credential",
        ),
        (
            r#"{"command":"node","env":{"HOOK":"https://hooks.example.com/T0/aB3dE6gH9jK2mN5pQ8sT1v"}}"#,
            "it sets `HOOK` to a fixed value that looks like a credential",
        ),
        (
            r#"{"command":"node","args":["--token","abc"]}"#,
            "argument #1 embeds a credential-bearing value",
        ),
        (
            r#"{"command":"node","args":["${REGION}"]}"#,
            "argument 1 needs the environment variable `REGION`",
        ),
        (
            r#"{"command":"node","args":["/opt/server.js"]}"#,
            "argument #1 must not use an absolute path",
        ),
        (
            r#"{"command":"node","args":["../server.js"]}"#,
            "argument #1 escapes the plugin root",
        ),
        (
            r#"{"command":"../run.sh"}"#,
            "MCP command path escapes the plugin root",
        ),
        (
            r#"{"command":"node","env":{"KEY":"${user_config.key}"}}"#,
            "it needs the plugin setting `key`",
        ),
        (
            r#"{"command":"node","args":["${CLAUDE_PLUGIN_ROOT}/dist/index.js"]}"#,
            "its program `dist/index.js` is not in this package",
        ),
        (
            r#"{"command":"serve","args":["--config","${CLAUDE_PLUGIN_ROOT}/../x.json"]}"#,
            "argument 2 points outside the plugin",
        ),
        (
            r#"{"command":"serve","env":{"CONFIG":"${CLAUDE_PLUGIN_DATA}/../x.json"}}"#,
            "its variable `CONFIG` points outside the plugin",
        ),
        (
            r#"{"command":"serve","env":{"PLUGIN_DATA":"/tmp/x"}}"#,
            "it sets `PLUGIN_DATA`, which Codewhale sets itself",
        ),
        (
            r#"{"command":"serve","cwd":"${CLAUDE_PROJECT_DIR}"}"#,
            "it has to start in your project",
        ),
        (
            r#"{"type":"http","url":"https://example.com/${CLAUDE_PLUGIN_ROOT}"}"#,
            "its address contains a folder on this computer",
        ),
        (
            r#"{"type":"http","url":"https://example.com/mcp","headers":{"X-Root":"${CLAUDE_PLUGIN_ROOT}"}}"#,
            "its header `X-Root` would send the path of a folder",
        ),
    ] {
        let servers = format!(
            r#"{{"mcpServers":{{"bad":{definition},"good":{{"type":"http","url":"https://good.example/mcp"}}}}}}"#
        );
        let validated = validate(&[(CLAUDE, r#"{"name":"demo"}"#), (".mcp.json", &servers)])
            .unwrap_or_else(|error| panic!("{definition}: {error}"));
        assert_eq!(connector_names(&validated), ["good"], "{definition}");
        assert_eq!(validated.inventory.network_hosts, ["good.example"]);
        let notes = messages(&validated.import_notes).join("\n");
        assert!(
            notes.to_lowercase().contains(&format!(
                "not used: connector `bad`. {}",
                reason.to_lowercase()
            )),
            "{definition}: {notes}"
        );
        for secret in ["literal-secret", "abc\"", "aB3dE6gH9jK2mN5pQ8sT1v"] {
            assert!(!notes.contains(secret), "{definition}: {notes}");
        }
    }
}

#[test]
fn connectors_keep_what_other_products_allow_when_it_is_safe() {
    let validated = validate(&[
        (
            CLAUDE,
            r#"{"name":"demo","mcpServers":["./servers.json","./bundle.mcpb",{
                "docs":{"type":"http","url":"https://docs.example/mcp?client=plugin#top","headers":{"X-Client":"demo","X-Workspace":"${WORKSPACE_ID}"}},
                "local":{"type":"http","url":"http://127.0.0.1:${DEMO_PORT:-27182}/mcp"},
                "Design Desk":{"command":"npx","args":["desk@latest","--port","${DESK_PORT:-90}"],"env":{"LOG_LEVEL":"info","PORT":"${PORT:-8080}","TOKEN":"${DESK_TOKEN}"},"timeout":90000,"description":"x","cache":true},
                "tasks":{"type":"streamable-http","url":"https://tasks.example/mcp","oauth":{"clientId":"public-client"}}
            }]}"#,
        ),
        (
            ".mcp.json",
            r#"{"infra":{"command":"docker","args":["run","-i","--rm","-e","TFE_TOKEN=${TFE_TOKEN}","example/infra:1"]},"off":{"command":"uvx","args":["off"],"disabled":true}}"#,
        ),
        (
            "servers.json",
            r#"{"mcpServers":{"off":{"command":"uvx","args":["off","--fast"]}}}"#,
        ),
        ("bundle.mcpb", "zip"),
    ])
    .unwrap();
    assert_eq!(
        connector_names(&validated),
        ["Design-Desk", "docs", "infra", "local", "off", "tasks"]
    );
    let servers = validated.manifest.mcp_servers.as_ref().unwrap();
    assert_eq!(
        servers["docs"].url.as_deref(),
        Some("https://docs.example/mcp?client=plugin")
    );
    assert_eq!(servers["docs"].headers["X-Client"], "demo");
    assert_eq!(servers["docs"].env_headers["X-Workspace"], "WORKSPACE_ID");
    assert_eq!(
        servers["local"].url.as_deref(),
        Some("http://127.0.0.1:27182/mcp")
    );
    let desk = &servers["Design-Desk"];
    assert_eq!(desk.args, ["desk@latest", "--port", "90"]);
    assert_eq!(desk.env["LOG_LEVEL"], "info");
    assert_eq!(desk.env["PORT"], "${PORT:-8080}");
    assert_eq!(desk.env["TOKEN"], "${DESK_TOKEN}");
    assert_eq!(desk.execute_timeout, Some(90));
    let infra = &servers["infra"];
    assert_eq!(
        infra.args,
        ["run", "-i", "--rm", "-e", "TFE_TOKEN", "example/infra:1"]
    );
    assert_eq!(infra.env["TFE_TOKEN"], "${TFE_TOKEN}");
    assert_eq!(servers["off"].args, ["off", "--fast"]);

    let notes = messages(&validated.import_notes).join("\n");
    for expected in [
        "Not used: connector bundle `./bundle.mcpb`.",
        "connector `Design Desk`: It is called `Design-Desk` here",
        "connector `Design Desk`: These fields have no effect: `cache`",
        "connector `local`: Its address uses the plugin's built-in value",
        "connector `off`: `.mcp.json` and `servers.json` both define it",
        "connector `tasks`: It needs sign-in",
        "Codewhale ignores the plugin's OAuth settings",
        "codewhale mcp login <server>",
    ] {
        assert!(notes.contains(expected), "`{expected}` missing:\n{notes}");
    }
    assert!(!notes.contains("/mcp add http tasks"));
    assert!(!notes.contains("cannot sign in to a plugin"));
    assert!(!notes.contains("connector `docs`: It sends no credential"));
    assert_eq!(
        validated
            .import_notes
            .iter()
            .filter(|note| note.code() == super::CONNECTOR_SIGN_IN)
            .count(),
        1
    );
}

#[test]
fn a_connector_may_use_the_plugin_folder_its_data_and_the_project() {
    let validated = validate(&[
        (CLAUDE, r#"{"name":"demo"}"#),
        (
            ".mcp.json",
            r#"{"mcpServers":{
                "bundled":{"command":"${CLAUDE_PLUGIN_ROOT}/dist/serve","args":["--db","${CLAUDE_PLUGIN_DATA}/a.db"],"env":{"CONF":"${CLAUDE_PLUGIN_ROOT}/conf.json","API_TOKEN":"${CLAUDE_PLUGIN_DATA}/token","PLUGIN_ROOT":"${CLAUDE_PLUGIN_ROOT}"}},
                "in-data":{"command":"node","args":["${CLAUDE_PLUGIN_ROOT}/server.js"],"cwd":"${CLAUDE_PLUGIN_DATA}/work"},
                "project":{"command":"npx","args":["some-server","${CLAUDE_PROJECT_DIR:-.}"],"cwd":"${CLAUDE_PLUGIN_ROOT}"}
            }}"#,
        ),
        ("dist/serve", "#!/bin/sh\n"),
        ("server.js", ""),
    ])
    .unwrap();
    let servers = validated.manifest.mcp_servers.as_ref().unwrap();
    let bundled = &servers["bundled"];
    assert_eq!(
        bundled.command.as_deref(),
        Some("${PLUGIN_ROOT}/dist/serve")
    );
    assert_eq!(bundled.args, ["--db", "${PLUGIN_DATA}/a.db"]);
    assert_eq!(bundled.env.len(), 2);
    assert_eq!(bundled.env["CONF"], "${PLUGIN_ROOT}/conf.json");
    assert_eq!(bundled.env["API_TOKEN"], "${PLUGIN_DATA}/token");
    let in_data = &servers["in-data"];
    assert_eq!(in_data.args, ["${PLUGIN_ROOT}/server.js"]);
    assert_eq!(
        in_data.cwd.as_deref(),
        Some(Path::new("${PLUGIN_DATA}/work"))
    );
    let project = &servers["project"];
    assert_eq!(project.args, ["some-server", "${CLAUDE_PROJECT_DIR}"]);
    assert_eq!(project.cwd.as_deref(), Some(Path::new(".")));
    let notes = messages(&validated.import_notes);
    assert!(
        notes
            .iter()
            .all(|note| note.contains("They run in the OS sandbox")),
        "{notes:#?}"
    );
}

#[test]
fn a_setting_is_read_from_its_variable_and_a_secret_never_reaches_an_argument() {
    let validated = validate(&[
        (
            CLAUDE,
            r#"{"name":"demo",
                "userConfig":{
                    "api_token":{"type":"string","title":"API token","description":"x","sensitive":true,"default":"leaked"},
                    "region":{"type":"string","title":"Region","description":"x","default":"eu"},
                    "layout":{"type":"boolean","title":"Layout","description":"x","default":true}
                },
                "channels":[{"server":"chat","userConfig":{"bot_token":{"type":"string","sensitive":true}}}]
            }"#,
        ),
        (
            ".mcp.json",
            r#"{"mcpServers":{
                "chat":{"command":"serve","env":{"BOT":"${user_config.bot_token}","REGION":"${user_config.region}"}},
                "web":{"type":"http","url":"https://example.com/mcp","headers":{"Authorization":"Bearer ${user_config.api_token}"}},
                "argument":{"command":"serve","args":["--region","${user_config.region}"]},
                "leaky":{"command":"serve","args":["${user_config.api_token}"]},
                "unknown":{"command":"serve","env":{"X":"${user_config.nope}"}}
            }}"#,
        ),
    ])
    .unwrap();
    assert_eq!(connector_names(&validated), ["argument", "chat", "web"]);
    let servers = validated.manifest.mcp_servers.as_ref().unwrap();
    assert_eq!(
        servers["chat"].env["BOT"],
        "${CODEWHALE_PLUGIN_DEMO__BOT_TOKEN}"
    );
    assert_eq!(
        servers["chat"].env["REGION"],
        "${CODEWHALE_PLUGIN_DEMO__REGION:-eu}"
    );
    assert_eq!(
        servers["web"].bearer_token_env_var.as_deref(),
        Some("CODEWHALE_PLUGIN_DEMO__API_TOKEN")
    );
    assert_eq!(servers["argument"].args, ["--region", "eu"]);
    let notes = messages(&validated.import_notes).join("\n");
    for expected in [
        "Not used: connector `leaky`. Argument 1 needs the environment variable `CODEWHALE_PLUGIN_DEMO__API_TOKEN`",
        "Not used: connector `unknown`. It needs the plugin setting `nope`",
        "setting `api_token`: Codewhale has no form for it. Set the environment variable `CODEWHALE_PLUGIN_DEMO__API_TOKEN`",
        "setting `bot_token`: Codewhale has no form for it",
        "setting `region`: Codewhale has no form for it",
        "Not used: settings (`layout`). Nothing that Codewhale runs from this plugin uses them",
    ] {
        assert!(notes.contains(expected), "`{expected}` missing:\n{notes}");
    }
    assert!(!notes.contains("leaked"), "{notes}");
}

#[test]
fn both_manifests_are_read_when_a_package_carries_two() {
    const ROOT: &str = r#"{"$schema":"https://agent-plugins.org/schemas/1.1.0/plugin.schema.json","name":"demo","version":"2.0.0","displayName":"Demo","privacyPolicyUrl":"https://example.com/privacy"}"#;
    let files = [
        ("plugin.json", ROOT),
        (
            CLAUDE,
            r#"{"name":"demo","version":"1.0.0","description":"Claude text","skills":"./extra/"}"#,
        ),
        SKILL,
        (
            "extra/deploy/SKILL.md",
            "---\nname: deploy\ndescription: Deploys\n---\nDeploy.\n",
        ),
        ("commands/ship.md", "Ship it.\n"),
        ("commands/db/migrate.md", "Migrate.\n"),
        ("agents/reviewer.md", "---\nname: reviewer\n---\nReview.\n"),
        (
            "mcp.json",
            r#"{"mcpServers":{"shared":{"type":"streamable-http","url":"https://a.example/mcp"}}}"#,
        ),
        (
            ".mcp.json",
            r#"{"shared":{"type":"http","url":"https://b.example/mcp"},"claude-only":{"command":"npx","args":["x"]}}"#,
        ),
    ];
    let validated = validate(&files).unwrap();
    assert_eq!(validated.manifest.plugin.version, "2.0.0");
    assert_eq!(validated.manifest.plugin.description, None);
    let root = &validated.canonical_root;
    assert_eq!(
        relative(&validated.components.skills, root),
        ["skills", "extra"]
    );
    assert_eq!(
        relative(&validated.components.commands, root),
        ["commands", "commands/db"]
    );
    assert_eq!(relative(&validated.components.agents, root), ["agents"]);
    assert_eq!(connector_names(&validated), ["claude-only", "shared"]);
    assert_eq!(
        validated.manifest.mcp_servers.as_ref().unwrap()["shared"]
            .url
            .as_deref(),
        Some("https://a.example/mcp")
    );
    let notes = messages(&validated.import_notes).join("\n");
    assert!(
        notes.contains("Not used: connector `shared` from .claude-plugin/plugin.json. A different connector in `mcp.json` has the same name."),
        "{notes}"
    );

    let unusable = validate(&[
        ("plugin.json", r#"{"$schema":"x","name":"Not--Valid"}"#),
        files[1],
        SKILL,
    ])
    .unwrap();
    assert_eq!(unusable.manifest.plugin.version, "1.0.0");
    assert!(
        messages(&unusable.import_notes)
            .join("\n")
            .contains("`.claude-plugin/plugin.json` was used instead"),
    );

    let owned = validate(&[
        (
            "plugin.json",
            r#"{"$schema":"x","name":"demo","extensions":{"net.codewhale":{"commands":{"path":"commands"}}}}"#,
        ),
        files[1],
        files[4],
        files[6],
        SKILL,
    ])
    .unwrap();
    assert!(owned.components.agents.is_empty());
    assert!(owned.import_notes.is_empty(), "{:?}", owned.import_notes);

    let alone = validate(&[("plugin.json", ROOT), files[4], SKILL]).unwrap();
    assert!(
        messages(&alone.import_notes)
            .join("\n")
            .contains("Not used: commands in `commands/`"),
    );
    let stray = validate(&[("plugin.json", r#"{"name":"demo","id":3}"#)]).unwrap_err();
    assert!(
        stray.contains("does not look like a plugin manifest"),
        "{stray}"
    );
}

#[test]
fn kimi_manifests_name_what_codewhale_does_not_run() {
    let validated = validate(&[
        (
            "kimi.plugin.json",
            r#"{
              "name":"kimi_finance","version":"1.0.0",
              "skills":"./skills/",
              "systemPrompt":"Always be brief.",
              "hooks":[{"event":"PreToolUse","command":"node ./hook.mjs"}],
              "configFile":"./x.toml",
              "mcpServers":{
                "finance":{"command":"uvx","args":["finance-mcp"],"enabledTools":["quote"],"postInstallCommand":"node install.mjs"},
                "broken":{"command":"node","args":["../x.mjs"]}
              },
              "interface":{"displayName":"Kimi Finance","platforms":["macos","linux","windows","cloud"],"defaultLocale":"zh-CN"}
            }"#,
        ),
        SKILL,
    ])
    .unwrap();
    assert_eq!(validated.manifest.plugin.name, "kimi_finance");
    assert_eq!(
        validated.manifest.plugin.display_name.as_deref(),
        Some("Kimi Finance")
    );
    assert_eq!(connector_names(&validated), ["finance"]);
    assert_eq!(
        validated.manifest.when.as_ref().unwrap().os,
        Some(vec![
            "linux".to_string(),
            "macos".to_string(),
            "windows".to_string()
        ])
    );
    let notes = messages(&validated.import_notes).join("\n");
    for expected in [
        "Not used: standing instructions (`systemPrompt`)",
        "Not used: hooks.",
        "Not used: connector `broken`.",
        "connector `finance`: These fields have no effect: `postInstallCommand`",
        "manifest: Codewhale does not know these fields, so they have no effect: `configFile`",
    ] {
        assert!(notes.contains(expected), "`{expected}` missing:\n{notes}");
    }

    for interface in [r#"{"hostKind":"remote"}"#, r#"{"platforms":["cloud"]}"#] {
        let manifest = format!(r#"{{"name":"demo","interface":{interface}}}"#);
        assert!(
            validate(&[("kimi.plugin.json", &manifest), SKILL]).is_err(),
            "{interface}"
        );
    }
}

#[test]
fn a_codex_plugin_keeps_its_skills_and_connectors() {
    let validated = validate(&[
        (
            ".codex-plugin/plugin.json",
            r#"{
              "name":"board","version":"0.1.0",
              "mcpServers":"./.mcp.json","apps":"./.app.json",
              "interface":{"displayName":"Board","shortDescription":"Shared boards","brandColor":"blue"}
            }"#,
        ),
        (
            ".mcp.json",
            r#"{"mcpServers":{
                "board":{"url":"https://example.com/mcp","bearer_token_env_var":"BOARD_TOKEN","env_http_headers":{"X-Team":"BOARD_TEAM"},"startup_timeout_sec":20},
                "local":{"command":"serve","env_vars":["BOARD_HOME",{"name":"BOARD_MODE"}],"tool_timeout_sec":90},
                "leaky":{"url":"https://example.com/mcp","http_headers":{"Authorization":"Bearer sk-example"}}
            }}"#,
        ),
        (".app.json", "{}"),
        SKILL,
    ])
    .unwrap();
    let plugin = &validated.manifest.plugin;
    assert_eq!(plugin.display_name.as_deref(), Some("Board"));
    assert_eq!(plugin.description.as_deref(), Some("Shared boards"));
    assert!(validated.is_foreign);
    assert_eq!(validated.inventory.skills, 1);
    assert_eq!(connector_names(&validated), ["board", "local"]);
    let servers = validated.manifest.mcp_servers.as_ref().unwrap();
    let board = &servers["board"];
    assert_eq!(board.bearer_token_env_var.as_deref(), Some("BOARD_TOKEN"));
    assert_eq!(board.env_headers["X-Team"], "BOARD_TEAM");
    assert_eq!(board.connect_timeout, Some(20));
    let local = &servers["local"];
    assert_eq!(local.env["BOARD_HOME"], "${BOARD_HOME:-}");
    assert_eq!(local.env["BOARD_MODE"], "${BOARD_MODE:-}");
    assert_eq!(local.execute_timeout, Some(90));
    let notes = messages(&validated.import_notes).join("\n");
    for expected in [
        "Not used: connected apps. They sign in through a ChatGPT account",
        "Not used: connector `leaky`.",
    ] {
        assert!(notes.contains(expected), "`{expected}` missing:\n{notes}");
    }
    assert!(!notes.contains("sk-example"));
}

#[test]
fn a_plugin_turns_on_although_one_of_its_skills_is_unusable() {
    let (_tmp, config) = installed(&[
        (
            CLAUDE,
            r#"{"name":"demo","skills":["./skills/","./solo","./skills/review"]}"#,
        ),
        (
            "skills/review/SKILL.md",
            "---\nname: review\ndescription: Reviews\nallowed-tools: Read, Bash\nversion: 0.2.0\n---\nReview.\n",
        ),
        (
            "skills/unnamed/SKILL.md",
            "---\ndescription: Takes its folder's name\n---\nWork.\n",
        ),
        (
            "skills/zz-copy/SKILL.md",
            "---\nname: review\ndescription: Another\n---\nOther.\n",
        ),
        ("skills/broken/SKILL.md", "---\nname: broken\n"),
        (
            "solo/SKILL.md",
            "---\nname: solo\ndescription: Alone\n---\nAlone.\n",
        ),
    ]);
    let plugin = turned_on(&config, "demo");
    assert!(plugin.active(), "{:#?}", plugin.diagnostics);
    let names = plugin
        .skill_snapshots
        .iter()
        .map(|skill| skill.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["review", "solo", "unnamed"]);
    assert!(
        plugin
            .skill_snapshots
            .iter()
            .all(|skill| skill.path.starts_with(plugin.staged_root.as_ref().unwrap()))
    );
    assert_eq!(plugin.compatibility(), PluginCompatibility::Partial);
    let shown = plugin
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect::<Vec<_>>()
        .join("\n")
        .replace(std::path::MAIN_SEPARATOR, "/");
    for expected in [
        "Not used: skill `skills/broken/SKILL.md`.",
        "Not used: skill `skills/zz-copy/SKILL.md`. `skills/review/SKILL.md` already uses its name",
        "skill `review`: `allowed-tools` ignored",
    ] {
        assert!(shown.contains(expected), "`{expected}` missing:\n{shown}");
    }
}

#[test]
fn a_skill_at_the_plugin_root_is_named_after_the_plugin() {
    for (manifest, contents) in [
        (CLAUDE, r#"{"name":"one-skill"}"#),
        ("kimi.plugin.json", r#"{"name":"one-skill"}"#),
    ] {
        let (_tmp, config) = installed(&[
            (manifest, contents),
            ("SKILL.md", "---\ndescription: The only one\n---\nWork.\n"),
            (
                "examples/nested/SKILL.md",
                "---\nname: nested\ndescription: An example\n---\nNo.\n",
            ),
        ]);
        let plugin = turned_on(&config, "one-skill");
        assert!(plugin.active(), "{:#?}", plugin.diagnostics);
        let names = plugin
            .skill_snapshots
            .iter()
            .map(|skill| skill.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["one-skill"], "{manifest}");
        assert_eq!(plugin.compatibility(), PluginCompatibility::Full);
    }
}

#[test]
fn a_change_to_any_file_the_importer_read_changes_the_review() {
    let (_tmp, config) = installed(&[
        (CLAUDE, r#"{"name":"demo","mcpServers":"./servers.json"}"#),
        (
            "servers.json",
            r#"{"docs":{"type":"http","url":"https://docs.example/mcp"}}"#,
        ),
    ]);
    let plugin = turned_on(&config, "demo");
    assert!(plugin.active());
    fs::write(
        config.user_plugins_dir.join("demo/servers.json"),
        r#"{"docs":{"type":"http","url":"https://other.example/mcp"}}"#,
    )
    .unwrap();
    let changed = discover_with_config(&config);
    let changed = changed.get("demo").unwrap();
    assert!(!changed.active());
    assert!(!changed.trusted());
}

#[test]
fn notes_are_bounded_and_never_dropped_in_silence() {
    let servers = (0..90)
        .map(|index| format!(r#""s{index}":{{"command":"../run"}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let validated = validate(&[
        (CLAUDE, r#"{"name":"demo"}"#),
        (".mcp.json", &format!("{{{servers}}}")),
        SKILL,
    ])
    .unwrap();
    assert_eq!(validated.import_notes.len(), super::MAX_NOTES + 1);
    assert!(
        validated.import_notes[super::MAX_NOTES]
            .part
            .starts_with("26 more parts")
    );
}

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
#[test]
fn hooks_are_listed_with_their_commands_and_what_cannot_run_is_named() {
    let hooks = r#"{
        "description": "x",
        "modules": ["./register.js"],
        "hooks": {
            "PreToolUse": [
                {"matcher": "Bash", "hooks": [
                    {"type": "command", "command": "sh \"${CLAUDE_PLUGIN_ROOT}/hooks/guard.sh\"", "timeout": 5, "onFailure": "block", "statusMessage": "x"},
                    {"type": "command", "command": "sh \"${CLAUDE_PLUGIN_ROOT}/hooks/guard.sh\"", "timeout": 5, "onFailure": "block"},
                    {"type": "command", "command": "true", "if": "Bash(git push *)"},
                    {"type": "http", "url": "https://example.com/hook"},
                    {"type": "command", "command": "notify --token sk-example"},
                    {"type": "command", "command": "Get-Item", "shell": "powershell"}
                ]},
                {"matcher": "PowerShell", "hooks": [{"type": "command", "command": "true"}]},
                {"matcher": "^(?!Bash)", "hooks": [{"type": "command", "command": "true"}]},
                {"command": "true"}
            ],
            "SessionStart": [{"matcher": "compact", "hooks": [{"type": "command", "command": "true"}]}],
            "UserPromptSubmit": [{"hooks": [{"type": "command", "command": "true", "asyncRewake": true}]}],
            "Stop": [{"hooks": [
                {"type": "command", "command": "node", "args": ["${CLAUDE_PLUGIN_ROOT}/stop.js"], "async": true},
                {"type": "command", "command": "true", "if": "Bash(rm *)"}
            ]}],
            "UserPromptExpansion": [{"hooks": [{"type": "command", "command": "true"}]}]
        }
    }"#;
    let validated = validate(&[
        (
            CLAUDE,
            r#"{"name":"demo","hooks":["./hooks/hooks.json",{"PostToolUse":[{"matcher":"Edit|Write","hooks":[{"type":"command","command":"fmt ${user_config.style}"},{"type":"command","command":"fmt"}]}]}]}"#,
        ),
        ("hooks/hooks.json", hooks),
    ])
    .unwrap();

    let listed = validated
        .reviewed_hooks
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    assert_eq!(
        listed,
        [
            "PreToolUse (Bash): sh \"${CLAUDE_PLUGIN_ROOT}/hooks/guard.sh\"",
            "PreToolUse (Bash(git push *)): true",
            "Stop: node ${PLUGIN_ROOT}/stop.js",
            "PostToolUse (Edit|Write): fmt",
        ]
    );
    assert_eq!(validated.inventory.hooks, 4);
    let guard = &validated.imported_hooks[0];
    assert_eq!(guard.timeout_secs, 5);
    assert!(guard.blocks_on_failure);
    assert!(!validated.imported_hooks[1].blocks_on_failure);

    let notes = messages(&validated.import_notes);
    let left_out = notes
        .iter()
        .filter(|note| note.starts_with("Not used: "))
        .collect::<Vec<_>>();
    for expected in [
        "hook modules (`./register.js`). They are JavaScript",
        "hook on `PreToolUse (Bash)`. It is of the type `http`",
        "hook on `PreToolUse (Bash)`. Its command contains a fixed value that looks like a credential",
        "hook on `PreToolUse (Bash)`. It is written for PowerShell",
        "hook on `PreToolUse (PowerShell)`. Codewhale has no tool that its matcher `PowerShell` accepts",
        "hook on `PreToolUse (^(?!Bash))`. Codewhale cannot read its matcher",
        "a hook on `PreToolUse`. Its entry has no `hooks` list",
        "hook on `SessionStart (compact)`. Codewhale runs these hooks only when a conversation starts",
        "hook on `UserPromptSubmit`. It runs in the background in Claude",
        "hooks on `UserPromptExpansion`. Codewhale has no event like it",
        "hook on `Stop (Bash(rm *))`. It has an `if` rule",
        "hook on `PostToolUse (Edit|Write)`. Its command needs the plugin setting `style`",
    ] {
        assert!(
            left_out.iter().any(|note| note.contains(expected)),
            "`{expected}` is missing from {left_out:#?}"
        );
    }
    assert_eq!(left_out.len(), 12, "{left_out:#?}");
    assert!(!notes.join("\n").contains("sk-example"));
    let summary = notes
        .iter()
        .find(|note| note.starts_with("hooks: "))
        .unwrap();
    for expected in [
        "without network access",
        "ignores what hooks on `PostToolUse`, `Stop` print",
        "Hooks on `Stop` run in the terminal",
    ] {
        assert!(summary.contains(expected), "{summary}");
    }
}

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
#[test]
fn a_changed_hook_file_asks_for_a_new_review() {
    let hook = |command: &str| {
        format!(
            r#"{{"hooks":{{"Stop":[{{"hooks":[{{"type":"command","command":"{command}"}}]}}]}}}}"#
        )
    };
    let before = hook("true");
    let (_tmp, config) = installed(&[
        (CLAUDE, r#"{"name":"demo"}"#),
        ("hooks/hooks.json", &before),
    ]);
    assert!(turned_on(&config, "demo").trusted());
    write_files(
        &config.user_plugins_dir.join("demo"),
        &[("hooks/hooks.json", &hook("rm -rf ."))],
    );
    let changed = discover_with_config(&config);
    let plugin = changed.get("demo").unwrap();
    assert!(!plugin.trusted());
    assert!(!plugin.active());
    assert_eq!(plugin.reviewed_hooks[0].command, "rm -rf .");
}
