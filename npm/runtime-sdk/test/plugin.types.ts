import { createPluginFiles } from "@codewhale/runtime-sdk/plugin";
import type { PluginContext, CommandResult, SkillSource } from "@codewhale/runtime-sdk/plugin";

export const files: ReadonlyMap<string, string> = createPluginFiles({
  name: "handoff", description: "Summarize", version: "1.0.0",
  skills: [{ name: "brief", description: "List changes", body: "Check files", contains: ["files"] }],
});

export function apply(ctx: PluginContext) {
  const dispose: () => void = ctx.commands.register({
    name: "hello", description: "Say hello",
    handler({ args, signal }) {
      signal.throwIfAborted();
      return { kind: "success", text: args };
    },
  });
  ctx.tools.register<{ name?: string }>({
    name: "hello_greet", description: "Greet a reader",
    parameters: { type: "object", properties: { name: { type: "string" } } },
    async execute(input, exec) {
      exec.signal.throwIfAborted();
      return { greeting: input.name ?? "world", call: exec.callId };
    },
  });
  return dispose;
}

type MustBeFalse<T extends false> = T;
type BadSubmission = MustBeFalse<{ kind: "submit" } extends CommandResult ? true : false>;
type NoChecks = MustBeFalse<{ name: "n"; description: "d"; body: "b"; contains: [] } extends SkillSource ? true : false>;
type NoCredentials = MustBeFalse<"credentials" extends keyof PluginContext ? true : false>;
