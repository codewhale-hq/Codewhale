use std::path::{Path, PathBuf};

use super::Bundle;
use super::variables::{Folder, folder_path, mentions_folder};
use crate::manifest::{looks_windows_absolute, resolve_contained_path};

const MAX_QUOTED_COMMAND_CHARS: usize = 200;

const PLAIN_FLAGS: &[&str] = &[
    "-A",
    "-B",
    "-u",
    "--enable-source-maps",
    "--no-warnings",
    "--quiet",
    "--silent",
    "--smol",
];

const FLAGS_WITH_VALUE: &[&str] = &[
    "-W",
    "-X",
    "-d",
    "--config",
    "--cwd",
    "--env-file",
    "--experimental-loader",
    "--import",
    "--loader",
    "--require",
    "-r",
];

pub(super) struct Launch<'a> {
    pub(super) name: &'a str,
    pub(super) command: &'a str,
    pub(super) args: &'a [String],
    pub(super) cwd: Option<&'a str>,
}

struct PackageScript<'a> {
    folder: Option<&'a str>,
    name: &'a str,
}

impl Launch<'_> {
    pub(super) fn check(&self, bundle: &mut Bundle<'_>) -> Result<(), String> {
        if let Some((folder, path)) = folder_path(self.command) {
            require_reviewed(folder, "starts a program")?;
            require_file(bundle.root, path)?;
        } else if self.command.contains("${") {
            return Err("its command is neither a program name nor a path in the package".into());
        }
        if let Some(script) = self.package_script() {
            return self.check_package_script(bundle, &script);
        }
        let Some(script) = self.interpreted_script() else {
            return Ok(());
        };
        if let Some((folder, path)) = folder_path(script) {
            require_reviewed(folder, "runs a script")?;
            return require_script(bundle.root, path);
        }
        let is_elsewhere = script.contains("://")
            || Path::new(script).is_absolute()
            || looks_windows_absolute(script)
            || script.split(['/', '\\']).any(|part| part == "..");
        if is_elsewhere || require_script(&self.start_folder(bundle.root), script).is_ok() {
            return Ok(());
        }
        Err(format!(
            "its program `{script}` is not in this package, and Codewhale starts a plugin's connector in the plugin's own folder. If the program belongs to your project, {}",
            self.own_connector()
        ))
    }

    pub(super) fn misses_the_project(&self) -> bool {
        let uses_plugin_or_project = [self.command]
            .into_iter()
            .chain(self.args.iter().map(String::as_str))
            .any(|text| {
                mentions_folder(text, Folder::Plugin) || mentions_folder(text, Folder::Project)
            });
        !uses_plugin_or_project
            && self.cwd.is_none()
            && !self.command.contains(['/', '\\'])
            && self.interpreted_script().is_none()
            && !matches!(program_name(self.command).as_str(), "docker" | "podman")
    }

    pub(super) fn own_connector(&self) -> String {
        let line = [self.name, self.command]
            .into_iter()
            .chain(self.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        if line.chars().count() > MAX_QUOTED_COMMAND_CHARS || line.contains("${") {
            "add it as your own connector with `/mcp add stdio`".to_string()
        } else {
            format!("add it as your own connector: `/mcp add stdio {line}`")
        }
    }

    fn start_folder(&self, root: &Path) -> PathBuf {
        match self.cwd {
            Some(cwd) if folder_path(cwd).is_none() => root.join(cwd),
            _ => root.to_path_buf(),
        }
    }

    fn interpreted_script(&self) -> Option<&str> {
        let program = program_name(self.command);
        let mut args = self.args.iter().map(String::as_str).peekable();
        match program.as_str() {
            "bash" | "node" | "nodejs" | "perl" | "php" | "python" | "pythonw" | "ruby" | "sh"
            | "ts-node" | "tsx" | "zsh" => {}
            "deno" => {
                args.next_if_eq(&"run")?;
            }
            "bun" => {
                if args.next_if_eq(&"run").is_none()
                    && args.peek().is_some_and(|word| !looks_like_file(word))
                {
                    return None;
                }
            }
            _ => return None,
        }
        while let Some(arg) = args.next() {
            if !arg.starts_with('-') {
                return (program != "bun" || looks_like_file(arg)).then_some(arg);
            }
            if FLAGS_WITH_VALUE.contains(&arg) {
                args.next();
            } else if !PLAIN_FLAGS.contains(&arg)
                && !arg.contains('=')
                && !arg.starts_with("--allow-")
            {
                return None;
            }
        }
        None
    }

    fn package_script(&self) -> Option<PackageScript<'_>> {
        let program = program_name(self.command);
        if !matches!(program.as_str(), "bun" | "npm" | "pnpm" | "yarn") {
            return None;
        }
        let mut folder = None;
        let mut words = Vec::new();
        let mut args = self.args.iter().map(String::as_str);
        while let Some(arg) = args.next() {
            match arg {
                "--" => break,
                "--cwd" | "--dir" | "--prefix" | "-C" => folder = args.next(),
                flag if flag.starts_with('-') => {
                    if let Some(("--cwd" | "--dir" | "--prefix", value)) = flag.split_once('=') {
                        folder = Some(value);
                    }
                }
                word => words.push(word),
            }
        }
        let name = match words.as_slice() {
            ["run" | "run-script", name, ..] => *name,
            [name @ "start", ..] if program != "bun" => *name,
            _ => return None,
        };
        (!looks_like_file(name)).then_some(PackageScript { folder, name })
    }

    fn check_package_script(
        &self,
        bundle: &mut Bundle<'_>,
        script: &PackageScript<'_>,
    ) -> Result<(), String> {
        let folder = script.folder.or(self.cwd).unwrap_or(".");
        let folder = match folder_path(folder) {
            Some((named, path)) => {
                require_reviewed(named, "runs a script")?;
                path
            }
            None => folder,
        };
        let package = match folder.trim_start_matches("./").trim_end_matches('/') {
            "" | "." => "package.json".to_string(),
            folder => format!("{folder}/package.json"),
        };
        let commands = bundle
            .read_json(&package)
            .ok()
            .flatten()
            .and_then(|package| package["scripts"][script.name].as_str().map(str::to_string));
        let Some(commands) = commands else {
            return Err(format!(
                "its start script `{}` is not in this package. If the script belongs to your project, {}",
                script.name,
                self.own_connector()
            ));
        };
        if installs_packages(&commands) {
            return Err(
                "it installs packages into its own folder each time it starts, and Codewhale keeps a reviewed plugin's folder read-only. To use it, start it from your own copy of the plugin with `/mcp add stdio`"
                    .to_string(),
            );
        }
        Ok(())
    }
}

fn require_reviewed(folder: Folder, action: &str) -> Result<(), String> {
    let place = match folder {
        Folder::Plugin => return Ok(()),
        Folder::Data => "the plugin's data folder",
        Folder::Project => "your project",
    };
    Err(format!(
        "it {action} from {place}, and Codewhale runs only what came with the reviewed package"
    ))
}

fn require_file(root: &Path, path: &str) -> Result<(), String> {
    resolve_contained_path(root, path, "program")
        .ok()
        .filter(|path| path.is_file())
        .map(|_| ())
        .ok_or_else(|| missing_program(path))
}

fn require_script(root: &Path, path: &str) -> Result<(), String> {
    let path = path.trim_start_matches("./");
    let is_there = root.join(path).exists() || root.join(format!("{path}.js")).is_file();
    if is_there {
        Ok(())
    } else {
        Err(missing_program(path))
    }
}

fn missing_program(path: &str) -> String {
    format!(
        "its program `{path}` is not in this package. The author may have to build it before publishing"
    )
}

fn program_name(command: &str) -> String {
    let file = command.rsplit(['/', '\\']).next().unwrap_or(command);
    let name = file.to_ascii_lowercase();
    let name = name
        .strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".cmd"))
        .unwrap_or(&name);
    name.trim_end_matches(|ch: char| ch.is_ascii_digit() || ch == '.')
        .to_string()
}

fn looks_like_file(word: &str) -> bool {
    word.contains(['/', '\\'])
        || [".cjs", ".js", ".jsx", ".mjs", ".mts", ".ts", ".tsx"]
            .iter()
            .any(|extension| word.ends_with(extension))
}

fn installs_packages(commands: &str) -> bool {
    let words = commands
        .split(|ch: char| ch.is_whitespace() || "&;|()".contains(ch))
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    words.windows(2).any(|pair| {
        matches!(pair[0], "bun" | "npm" | "pip" | "pip3" | "pnpm" | "yarn")
            && matches!(pair[1], "add" | "ci" | "i" | "install")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(command: &str, args: &[&str]) -> Result<(), String> {
        let package = tempfile::tempdir().unwrap();
        let root = package.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("dist")).unwrap();
        for (file, text) in [
            ("server.js", ""),
            ("dist/index.js", ""),
            (
                "package.json",
                r#"{"scripts":{"serve":"node server.js","start":"bun install --no-summary && bun server.ts"}}"#,
            ),
        ] {
            std::fs::write(root.join(file), text).unwrap();
        }
        let args = args.iter().map(ToString::to_string).collect::<Vec<_>>();
        Launch {
            name: "demo",
            command,
            args: &args,
            cwd: None,
        }
        .check(&mut Bundle::new(&root))
    }

    #[test]
    fn a_connector_that_cannot_start_says_why() {
        for (command, args, reason) in [
            (
                "${PLUGIN_ROOT}/bin/serve",
                &[][..],
                "is not in this package",
            ),
            ("${PLUGIN_DATA}/venv/bin/python", &[], "data folder"),
            ("${CLAUDE_PROJECT_DIR}/serve", &[], "your project"),
            (
                "python3",
                &["-u", "${PLUGIN_DATA}/server.py"],
                "data folder",
            ),
            ("node", &["${PLUGIN_ROOT}/build/index.js"], "build it"),
            (
                "php",
                &["artisan", "boost:mcp"],
                "`/mcp add stdio demo php artisan boost:mcp`",
            ),
            (
                "bun",
                &["run", "--cwd", "${PLUGIN_ROOT}", "--silent", "start"],
                "read-only",
            ),
            ("npm", &["--prefix", "${PLUGIN_ROOT}", "start"], "read-only"),
            (
                "npm",
                &["run", "missing"],
                "`missing` is not in this package",
            ),
        ] {
            let error = check(command, args).expect_err(&format!("{command} {args:?}"));
            assert!(error.contains(reason), "{command} {args:?}: {error}");
        }
    }

    #[test]
    fn a_connector_whose_program_is_known_or_cannot_be_judged_is_kept() {
        for (command, args) in [
            ("npx", &["-y", "some-server"][..]),
            ("uvx", &["--from", "git+https://example.test/x", "serve"]),
            ("node", &["${PLUGIN_ROOT}/server.js", "--stdio"]),
            ("node", &["--no-warnings", "${PLUGIN_ROOT}/dist/index"]),
            ("node", &["-e", "0"]),
            ("node", &["server.js"]),
            ("python3", &["-m", "serve"]),
            ("deno", &["run", "-A", "https://example.test/serve.ts"]),
            ("bun", &["x", "some-server"]),
            ("npm", &["--prefix", "${PLUGIN_ROOT}", "run", "serve"]),
            ("${PLUGIN_ROOT}/dist/index.js", &[]),
        ] {
            assert_eq!(check(command, args), Ok(()), "{command} {args:?}");
        }
    }
}
