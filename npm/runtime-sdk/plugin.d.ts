export type SkillSource = {
  readonly name: string;
  readonly description: string;
  readonly body: string;
} & (
  | { readonly contains: readonly [string, ...string[]]; readonly excludes?: readonly string[] }
  | { readonly contains?: never; readonly excludes?: never }
);

export interface PluginSource {
  readonly name: string;
  readonly version: string;
  readonly description: string;
  readonly license?: string;
  readonly native?: { readonly path: string; readonly source: string };
  readonly skills?: readonly SkillSource[];
}

export function createPluginFiles(options: PluginSource): ReadonlyMap<string, string>;

export interface Invocation {
  readonly signal: AbortSignal;
  readonly workspace?: string;
  readonly dataDir?: string;
  readonly sessionId?: string;
  readonly agentId?: string;
  readonly originTurnId?: string;
}

export interface CommandInvocation extends Invocation {
  readonly commandId: string;
  readonly args: string;
  readonly rawInput: string;
  readonly attachments: readonly never[];
}

export type CommandResult =
  | string
  | null
  | undefined
  | { readonly kind: "success"; readonly text?: string }
  | { readonly kind: "error"; readonly text: string }
  | { readonly kind: "submit"; readonly prompt: string; readonly text?: string };

export interface CommandDefinition {
  readonly name: string;
  readonly description: string;
  readonly argumentHint?: string;
  handler(invocation: CommandInvocation): CommandResult | Promise<CommandResult>;
}

export interface ToolExecution<Input> extends Invocation {
  readonly callId: string;
  readonly args: Input;
}

export type Json = string | number | boolean | null | readonly Json[] | { readonly [key: string]: Json };

export interface ToolDefinition<Input> {
  readonly name: string;
  readonly description: string;
  readonly parameters: { readonly type: "object"; readonly [key: string]: Json };
  readonly timeoutMs?: number;
  readonly deferLoading?: boolean;
  execute(input: Input, execution: ToolExecution<Input>): Json | Promise<Json>;
}

export interface PluginContext {
  readonly commands: {
    register(definition: CommandDefinition): () => void;
  };
  readonly tools: {
    register<Input extends object>(definition: ToolDefinition<Input>): () => void;
  };
}
