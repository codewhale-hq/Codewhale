//! Which typed permission rule decides a call.

use super::*;

fn rank(layer: RulesetLayer, rule: &ToolAskRule) -> impl Ord + use<> {
    (layer, rule.action, ask_rule_specificity(rule))
}

impl ExecPolicyEngine {
    /// True when a word a deny rule needs is only known at run time.
    pub(super) fn deny_rules_cannot_be_checked(
        &self,
        rulesets: &[Ruleset],
        denied_prefixes: &[String],
        ctx: &ExecPolicyContext<'_>,
        expansion: &shell_expand::Expansion,
    ) -> bool {
        let tool = ctx.tool.unwrap_or("exec_shell");
        let mut typed = rulesets
            .iter()
            .flat_map(|ruleset| &ruleset.ask_rules)
            .filter(|rule| {
                rule.action == PermissionAction::Deny && rule_tool_matches(&rule.tool, tool, false)
            });
        if expansion.dynamic {
            return !denied_prefixes.is_empty() || typed.next().is_some();
        }
        denied_prefixes
            .iter()
            .any(|rule| expansion.may_complete_rule(rule))
            || typed.any(|rule| {
                !rule.command_exact
                    && rule
                        .workspace
                        .as_deref()
                        .is_none_or(|workspace| workspace_scope_matches(workspace, ctx.cwd))
                    && rule
                        .command
                        .as_deref()
                        .is_some_and(|command| expansion.may_complete_rule(command))
            })
    }

    pub(super) fn matching_ask_rule_internal(
        &self,
        rulesets: &[Ruleset],
        ctx: &ExecPolicyContext<'_>,
        exclude_broad_allows: bool,
    ) -> Option<ToolAskRule> {
        self.ranked_rule(rulesets, ctx, exclude_broad_allows, |_| true)
            .map(|(_, rule)| rule)
    }

    /// The deciding rule for the command as written, unless an `ask` rule that
    /// ranks above it matches one of the commands the shell would actually run.
    /// A command or subcommand word that is only known at run time counts as a match for
    /// every `ask` command rule, except over an exact grant of this same text.
    pub(super) fn matching_rule_in_any_spelling<'a>(
        &self,
        rulesets: &[Ruleset],
        ctx: &ExecPolicyContext<'_>,
        exclude_broad_allows: bool,
        spellings: impl Iterator<Item = &'a String>,
        expansion: &shell_expand::Expansion,
    ) -> Option<ToolAskRule> {
        let written = self.ranked_rule(rulesets, ctx, exclude_broad_allows, |_| true);
        let exact_grant = written
            .as_ref()
            .is_some_and(|(_, rule)| rule.action == PermissionAction::Allow && rule.command_exact);
        let is_ask = |rule: &ToolAskRule| rule.action == PermissionAction::Ask;
        let mut matches = written.into_iter().collect::<Vec<_>>();
        for spelling in spellings {
            let mut ctx = ctx.clone();
            ctx.command = spelling.as_str();
            matches.extend(self.ranked_rule(rulesets, &ctx, exclude_broad_allows, is_ask));
        }
        if !exact_grant {
            let tool = ctx.tool.unwrap_or("exec_shell");
            matches.extend(rulesets.iter().flat_map(|ruleset| {
                ruleset
                    .ask_rules
                    .iter()
                    .filter(|rule| {
                        is_ask(rule)
                            && rule.command.as_deref().is_some_and(|command| {
                                expansion.dynamic || expansion.may_complete_rule(command)
                            })
                            && !rule.command_exact
                            && rule.path.is_none()
                            && rule_tool_matches(&rule.tool, tool, !exclude_broad_allows)
                            && rule
                                .workspace
                                .as_deref()
                                .is_none_or(|workspace| workspace_scope_matches(workspace, ctx.cwd))
                    })
                    .map(|rule| (ruleset.layer, rule.clone()))
            }));
        }
        matches
            .into_iter()
            .max_by_key(|(layer, rule)| rank(*layer, rule))
            .map(|(_, rule)| rule)
    }

    fn ranked_rule(
        &self,
        rulesets: &[Ruleset],
        ctx: &ExecPolicyContext<'_>,
        exclude_broad_allows: bool,
        candidate: impl Fn(&ToolAskRule) -> bool,
    ) -> Option<(RulesetLayer, ToolAskRule)> {
        let tool = ctx.tool.unwrap_or("exec_shell");
        let call_path = ctx
            .path
            .map(|path| path_target::CallPath::new(path, ctx.cwd));

        rulesets
            .iter()
            .flat_map(|ruleset| {
                ruleset
                    .ask_rules
                    .iter()
                    .map(move |rule| (ruleset.layer, rule))
            })
            .filter(|(_, rule)| candidate(rule))
            .filter(|(_, rule)| {
                !(exclude_broad_allows
                    && rule.action == PermissionAction::Allow
                    && is_broad_allow_rule(rule))
            })
            .filter(|(_, rule)| {
                rule_tool_matches(
                    &rule.tool,
                    tool,
                    !exclude_broad_allows && rule.action != PermissionAction::Deny,
                )
            })
            .filter(|(_, rule)| {
                rule.workspace
                    .as_deref()
                    .is_none_or(|workspace| workspace_scope_matches(workspace, ctx.cwd))
            })
            .filter(|(_, rule)| match rule.command.as_deref() {
                Some(command) if rule.command_exact => command.trim() == ctx.command.trim(),
                Some(command) if rule.action != PermissionAction::Allow => {
                    denied_prefix_matches(command, ctx.command)
                        || self.arity_dict.allow_rule_matches(command, ctx.command)
                }
                Some(command) => self.allow_pattern_matches(
                    command,
                    ctx.command,
                    !exclude_broad_allows,
                ),
                None => true,
            })
            .filter(|(_, rule)| match (rule.path.as_deref(), &call_path) {
                (Some(pattern), Some(call_path)) => call_path.matched_by(rule.action, pattern),
                (Some(_), None) => false,
                (None, _) => true,
            })
            .max_by_key(|(layer, rule)| rank(*layer, rule))
            .map(|(layer, rule)| (layer, rule.clone()))
    }
}
