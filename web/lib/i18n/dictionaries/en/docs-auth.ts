import type { DocsAuthDict } from "../types";

/**
 * English reference dictionary for `app/[locale]/docs/auth/page.tsx`
 * ("Connect a provider"). Every command and lookup order is checked against
 * docs/INSTALL.md §8, docs/PROVIDERS.md (local models), and the CLI
 * definitions in crates/cli/src/lib.rs (`auth`, `login`) and
 * crates/account-cli/src/lib.rs (`account`).
 */
export const docsAuth: DocsAuthDict = {
  metaTitle: "Connect a provider · Codewhale Docs",
  metaDescription:
    "Give Codewhale a model: save a provider key, check which key is in use, or run a local model with no key.",
  bodyClassName: "text-ink-soft leading-relaxed",
  title: "Connect a provider",
  lede:
    "Codewhale needs a model to answer. Save a key for a hosted provider, or point Codewhale at a model running on your own machine. You pay the provider directly.",
  sections: [
    {
      id: "save-key",
      title: "Save a provider key",
      blocks: [
        {
          p: "Get a key from your provider. This example uses DeepSeek. Paste the key at the hidden prompt.",
        },
        {
          code: `codewhale auth set --provider deepseek
codewhale auth status --provider deepseek`,
          lang: "Terminal",
        },
        {
          p: "`auth status` shows which source is in use. For a script, pass the key on standard input with `--api-key-stdin`.",
        },
        {
          p: "In the terminal app, type `/connect` and choose a provider. Follow the prompt to sign in or save a key. Use `/model` to pick a model. In 0.10.6, search for `vibe` in the provider list or type `/connect mistral` to enter a Mistral API key or start a new session with the installed Vibe agent. Vibe handles its own sign-in.",
        },
        {
          p: "In 0.10.6, run `/connect openai-codex` to sign in with ChatGPT. If you’re already signed in, you can use the current account, switch accounts, reauthorize or sign out. Codewhale asks you to confirm before signing out.",
        },
      ],
    },
    {
      id: "which-key",
      title: "Know which key is used",
      blocks: [
        { p: "For a built-in provider that uses an API key at its official address, the first match wins. OAuth and local routes have their own rules." },
        {
          steps: [
            "`--api-key` on the command line, for one run.",
            "`api_key` under `[providers.<name>]` in `~/.codewhale/config.toml`.",
            "The variable named by `api_key_env` in that provider’s settings.",
            "The secret store written by `codewhale auth set`.",
            "The provider's environment variable, such as `DEEPSEEK_API_KEY`.",
          ],
        },
        {
          p: "If a rotated key fails, check `auth status` first. Change the active source or clear the old saved key. A provider’s default environment variable comes last.",
        },
        { code: "codewhale auth clear --provider deepseek", lang: "Terminal" },
        { note: "A reported credential source is not proof that a key is accepted by the provider. `doctor --json` is an offline structural report; `doctor --probe-api` explicitly contacts the selected service and may incur provider usage." },
        {
          p: "By default, `auth set` uses a private file with mode 0600 under `~/.codewhale/secrets/`. The official Linux downloads use this file store. To use the system keyring on Linux, use a GNU build with Secret Service and set `CODEWHALE_SECRET_BACKEND=system`. Check the `secret store` line in `codewhale auth status --provider deepseek`.",
        },
      ],
    },
    {
      id: "other-providers",
      title: "Use another provider or a local model",
      blocks: [
        {
          p: "`codewhale auth list` shows the credential state Codewhale reports for each provider. For an API-key route, use `codewhale auth set --provider <name>` or its documented environment variable; OAuth and local routes have their own setup.",
        },
        {
          p: "Save a key for another hosted provider, then select it and a model:",
        },
        {
          code: `codewhale auth set --provider anthropic
codewhale --provider anthropic --model claude-sonnet-5-5`,
          lang: "Terminal",
        },
        {
          p: "A server you run yourself (vLLM, SGLang, Ollama) needs no API key by default. Connect a loopback endpoint, then select the model tag it serves:",
        },
        {
          code: `codewhale --provider vllm --model <model-tag>`,
          lang: "Terminal",
        },
        {
          p: "The [models page](/models) lists providers, local setups, and how to switch models mid-session.",
        },
      ],
    },
    {
      id: "account",
      title: "Codewhale accounts",
      blocks: [
        {
          p: "In 0.10.6, sign in to your Codewhale account separately from your model provider. Cloud computers require an invitation. A local key stays on this machine unless you explicitly share it.",
        },
        {
          rows: [
            ["codewhale login", "Sign in through your browser with a one-time code."],
            ["codewhale account status", "Show which account this profile is signed in to."],
            ["codewhale account logout", "Remove this profile's session."],
          ],
          codeTerms: true,
        },
        {
          p: "The session is saved for this profile and service in Codewhale’s private secrets file. See [Sign in to Codewhale](/docs/account) for Desktop and older terminal versions.",
        },
      ],
    },
  ],
  next: [
    {
      href: "/docs/guide",
      label: "Start your first task",
      note: "Open Codewhale in a project and give it something concrete to do.",
    },
    {
      href: "/docs/modes",
      label: "Set modes and approvals",
      note: "Decide whether Codewhale asks before it runs commands.",
    },
    {
      href: "/docs/trust",
      label: "See what leaves your machine",
      note: "What the provider receives, what stays local, and how to turn usage counting off.",
    },
  ],
  sourceNote:
    "Source documents: docs/INSTALL.md §8, docs/PROVIDERS.md, docs/CODEWHALE_AGENT.md · Update docs-map.ts when changing.",
};
