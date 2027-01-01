use std::collections::BTreeSet;
use std::process::Command;

use super::{LONG_WAIT, Sandbox, run};

#[derive(Default)]
pub struct Surface {
    pub flags: BTreeSet<String>,
    pub commands: BTreeSet<String>,
}

pub fn advertised(help: &str) -> Surface {
    let mut surface = Surface::default();
    let mut in_commands = false;
    for line in help.lines() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.is_empty() {
            continue;
        }
        if indent == 0 {
            in_commands = trimmed.starts_with("Commands:");
            continue;
        }
        if in_commands && indent == 2 {
            let name = trimmed.split_whitespace().next().unwrap_or_default();
            if name != "help" {
                surface.commands.insert(name.to_string());
            }
        }
        if !matches!(indent, 2 | 6) || !trimmed.starts_with('-') {
            continue;
        }
        let entry = trimmed.split("  ").next().unwrap_or_default();
        for word in entry.split([' ', ',', '=', '[']) {
            if word.len() > 2 && word.starts_with("--") {
                surface.flags.insert(word.to_string());
            }
        }
    }
    surface
}

pub fn install_bash_script(sandbox: &Sandbox) {
    let output = sandbox.cli(&["completion", "bash"]);
    assert_eq!(output.code, Some(0), "{}", output.dump());
    std::fs::write(sandbox.sealed.home().join("completion.bash"), output.stdout)
        .expect("write the bash completion script");
}

const ASK_BASH: &str = r#"
source "$HOME/completion.bash" 2>/dev/null
prefix=$1; shift
COMP_WORDS=(codewhale "$@" "$prefix")
COMP_CWORD=$((${#COMP_WORDS[@]} - 1))
_codewhale codewhale "$prefix" "${COMP_WORDS[$((COMP_CWORD - 1))]}" 2>/dev/null
printf '%s\n' "${COMPREPLY[@]}"
"#;

pub fn bash_offers(sandbox: &Sandbox, path: &[&str], prefix: &str) -> BTreeSet<String> {
    let mut command = Command::new("/bin/bash");
    command
        .args(["--noprofile", "--norc", "-c", ASK_BASH, "bash", prefix])
        .args(path)
        .env_clear()
        .env("HOME", sandbox.sealed.home())
        .env("PATH", "/usr/bin:/bin");
    run(command, None, LONG_WAIT)
        .stdout
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn missing(sandbox: &Sandbox, path: &[&str]) -> (Surface, Vec<String>) {
    let mut help = path.to_vec();
    help.push("--help");
    let output = sandbox.cli(&help);
    assert_eq!(output.code, Some(0), "{path:?} --help\n{}", output.dump());
    let surface = advertised(&output.stdout);
    let flags = bash_offers(sandbox, path, "--");
    let commands = bash_offers(sandbox, path, "");
    let absent = surface
        .flags
        .iter()
        .filter(|flag| !flags.contains(*flag))
        .chain(
            surface
                .commands
                .iter()
                .filter(|name| !commands.contains(*name)),
        )
        .map(|name| format!("codewhale {} {name}", path.join(" ")))
        .collect();
    (surface, absent)
}
