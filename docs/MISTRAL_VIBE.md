# Mistral Vibe Code

## Use Vibe itself as an agent

Vibe manages your account and runs the turn as an external agent. Codewhale
does not copy your Vibe login into the Mistral API key field.

1. Install Vibe from [Mistral](https://mistral.ai/products/vibe). This adds the
   `vibe` and `vibe-acp` commands.
2. In first-run setup, choose **Show more providers**, type `vibe` and press
   Enter to choose between the Vibe agent and an API key. In an existing
   session, open `/connect mistral`.
   Choose **Mistral Vibe · New session** to use the agent. If you
   already have a Mistral key, press **R** on the Mistral provider row to
   reopen setup. You can also run `codewhale --agent mistral-vibe` or choose
   **Mistral Vibe** under **Agents** in `/model`.
3. Send a message. If Vibe asks you to sign in, choose its [browser sign-in](OTHER_AGENTS.md#sign-in-from-codewhale)
   when offered. Vibe keeps the login. Return to Codewhale and resend your message.

Add `--model` to choose one of the models Vibe offers your account, for example
`codewhale --agent mistral-vibe --model mistral-5-0-nano`. Without it, Vibe
uses its own default. Inside a Vibe session, `/model` opens a list of those
models with the current one marked. Press Enter on one to switch, or type
`/model <name>`. The last row, **Codewhale · Switch provider or model**, opens
Codewhale's own model picker. What Vibe does during a turn, such as commands,
file changes and file reads, stays in the transcript.

If Vibe offers no sign-in, run `vibe --setup` and retry.
Vibe uses a saved API key instead of your account sign-in if you set it up that
way. To switch, run `vibe logout`, then `vibe --setup`.

Use `/whoami` in Vibe to check your account, plan and sign-in method.
See [Mistral’s sign-in guide](https://docs.mistral.ai/vibe/code/cli/api-keys-profiles).

## Use the native Mistral provider

Choose **Mistral API key** to use Codewhale’s own agent and tools.
This route does not require Vibe to be installed. A live Codewhale request
with a Vibe Code key has yet to be verified.

1. In [Mistral Code > Vibe CLI](https://chat.mistral.ai/code/extensions),
   create a Vibe Code API key. Mistral documents this key for Free mode, paid
   plans and pay-as-you-go. Keep the key out of prompts and shell history.
2. Run `codewhale auth set --provider mistral` and enter the key when prompted,
   or choose Mistral in `/provider` and enter it there. Alternatively, provide
   it to the process through `MISTRAL_API_KEY`. A saved Codewhale credential
   takes precedence over the environment variable; an explicit `--api-key`
   takes precedence for that launch.
3. Start `codewhale --provider mistral --model mistral-medium-latest`, or select
   Mistral and the model in the provider and model pickers. Mistral recommends
   `mistral-medium-latest` for reasoning and code. Model access depends on the
   account and plan. The default API base is `https://api.mistral.ai/v1`.

[Mistral’s billing FAQ](https://help.mistral.ai/en/articles/698531-why-am-i-hitting-api-rate-limits-and-how-do-i-increase-them)
ties plan keys created under **Code > Vibe Code CLI** to the monthly Vibe
budget. Pay-as-you-go API keys from Console use separate API limits.
Check your [subscription settings](https://admin.mistral.ai/subscription)
for usage and overages. Codewhale’s token counts cannot identify the
allowance charged for a particular turn.
