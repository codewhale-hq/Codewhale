import type { DocsWebDict } from "../types";

/**
 * English reference dictionary for `app/[locale]/docs/web/page.tsx`
 * ("Open the browser client"). Checked against docs/WEB.md, `WebArgs` in
 * crates/cli/src/lib.rs (`--port`, default 7878), and the `/rc` command in
 * crates/tui/src/commands/groups/session/remote_control.rs.
 */
export const docsWeb: DocsWebDict = {
  metaTitle: "Open the browser client · Codewhale Docs",
  metaDescription:
    "Open Codewhale in a browser on this computer. Check the requirements for sharing a conversation with another device.",
  bodyClassName: "text-ink-soft leading-relaxed",
  title: "Open the browser client",
  lede:
    "Prefer a browser window to a terminal? Codewhale can serve its own client on your machine. It shows the same local session, with the same approvals and the same sandbox.",
  sections: [
    {
      id: "start",
      title: "Start it",
      blocks: [
        { p: "Run this from the folder you want Codewhale to work in:" },
        { code: "codewhale web\ncodewhale web --port 8788   # if 7878 is taken", lang: "Terminal" },
        {
          p: "Codewhale starts a local server at `http://127.0.0.1:7878`, prints a one-time link, and opens it in your default browser. If the browser does not open, use the printed link within ten minutes. Press Ctrl+C in the terminal to stop; the browser session ends with it.",
        },
      ],
    },
    {
      id: "use",
      title: "Work in the browser",
      blocks: [
        {
          p: "The browser client lists and searches your threads, shows the transcript with each tool's result, and has a composer. You can start, steer, or interrupt a turn, answer approvals, and rename or archive threads. Your provider keys stay in Codewhale; nothing is copied into browser storage.",
        },
      ],
    },
    {
      id: "local",
      title: "Keep it local",
      blocks: [
        {
          list: [
            "The server only listens on `127.0.0.1`. There is no option to open it to your network, and it cannot run without authentication.",
            "The link carries a single-use code, not your access token. Opening it swaps the code for a cookie tied to this process, and the code stops working.",
            "Do not forward the port through a router, a public proxy, or a tunnel. For a phone or another machine, see the [Runtime API](/docs/runtime-api) and read its authentication rules first.",
          ],
        },
      ],
    },
    {
      id: "remote",
      title: "Remote Control preview",
      blocks: [
        {
          p: "`codewhale web` works locally. Remote Control is off by default. It requires a [Codewhale account](/docs/account) and the service must accept your exact build. Check `/rc status`. If the service refuses the build, continue locally.",
        },
        {
          code: `/rc status
/rc link
/rc open
/rc stop`,
          lang: "Codewhale",
        },
        {
          p: "When available, `/rc` requests sharing. Linked devices can see messages and approval requests, including task descriptions. Shared snapshots omit internal project instructions, skill lists and turn metadata. The session keeps its permissions, including Full Access. Check the action on the host before allowing it. Remote approvals allow one call at a time.",
        },
        {
          p: "A follow-up in the terminal can wait for the previous remote turn to sync. A draft for a worker stays editable. Check the transcript before sending the same prompt again. Use `/rc stop` to stop sharing.",
        },
      ],
    },
    {
      id: "fix",
      title: "If something goes wrong",
      blocks: [
        {
          rows: [
            ["Port in use", "Pass a free port with `--port`."],
            ["Browser did not open", "Copy the printed link into a browser on the same machine within ten minutes."],
            ["Link expired or already used", "That is expected. Run `codewhale web` again for a new one."],
            ["No model answers", "The web command does not set up providers. Check `codewhale doctor` and `/provider`."],
          ],
        },
      ],
    },
  ],
  next: [
    {
      href: "/docs/runtime-api",
      label: "Automate with the Runtime API",
      note: "The local API the browser client is built on.",
    },
    {
      href: "/docs/auth",
      label: "Connect a provider",
      note: "Give the browser client a model to talk to.",
    },
    {
      href: "/docs/modes",
      label: "Set modes and approvals",
      note: "The same approvals apply in the browser.",
    },
  ],
  sourceNote: "Source document: docs/WEB.md · Update docs-map.ts when changing.",
};
