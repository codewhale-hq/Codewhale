use super::{COMPLETION_ALIAS_NAME, COMPLETION_BIN_NAME};
use clap_complete::Shell;

/// Extend a clap_complete script so the `codew` shorthand completes too.
///
/// Each shell gets its own idiomatic hook rather than a second copy of the
/// script: bash re-binds the generated function, zsh widens the `#compdef`
/// tag line, fish wraps the primary command, PowerShell registers an array
/// of command names, and Elvish aliases the completer map entry. `Shell` is
/// non-exhaustive, so any future variant falls through unchanged.
pub(super) fn register_completion_alias(shell: Shell, script: String) -> String {
    let bin = COMPLETION_BIN_NAME;
    let alias = COMPLETION_ALIAS_NAME;
    match shell {
        Shell::Bash => format!(
            "{script}\n\
             if [[ \"${{BASH_VERSINFO[0]}}\" -eq 4 && \"${{BASH_VERSINFO[1]}}\" -ge 4 || \"${{BASH_VERSINFO[0]}}\" -gt 4 ]]; then\n    \
             complete -F _{bin} -o nosort -o bashdefault -o default {alias}\n\
             else\n    \
             complete -F _{bin} -o bashdefault -o default {alias}\n\
             fi\n"
        ),
        // Two install paths, two hooks. Autoloaded from `fpath` the tag line
        // on the first line is what binds the names; sourced directly, the
        // `compdef` call clap emits at the bottom is. Cover both, and reuse
        // clap's own `funcstack` guard so the appended call is skipped when
        // the body runs as the completion function itself.
        Shell::Zsh => {
            let tagged = match script.strip_prefix(&format!("#compdef {bin}\n")) {
                Some(rest) => format!("#compdef {bin} {alias}\n{rest}"),
                None => script,
            };
            format!(
                "{tagged}\nif [ \"$funcstack[1]\" != \"_{bin}\" ]; then\n    \
                 compdef _{bin} {alias}\n\
                 fi\n"
            )
        }
        Shell::Fish => format!("{script}\ncomplete -c {alias} -w {bin}\n"),
        Shell::PowerShell => script.replacen(
            &format!("-CommandName '{bin}'"),
            &format!("-CommandName '{bin}','{alias}'"),
            1,
        ),
        Shell::Elvish => format!(
            "{script}\n\
             set edit:completion:arg-completer[{alias}] = $edit:completion:arg-completer[{bin}]\n"
        ),
        _ => script,
    }
}
