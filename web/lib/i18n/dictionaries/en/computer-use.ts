import type { ComputerUseDict } from "../types";

/**
 * English reference dictionary for `app/[locale]/computer-use/page.tsx` and
 * the Computer Use section of the install page. Product names (Codewhale,
 * Computer Use), the menu items Pause, Stop and Check for updates, and the
 * macOS setting names stay as the app shows them.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · Mac beta · Codewhale",
  metaDescription: "Let an agent work in Mac apps while you keep using your computer. Download the notarized Computer Use helper and connect a compatible MCP host.",
  title: "Computer Use",
  lead: "Let your agent work in Mac apps while you keep using your computer.",
  publisher: "By Codewhale",
  download: "Download for Mac",
  downloadZip: "ZIP archive (used by the in-app updater)",
  requirements: "macOS 13.5 or later · Apple silicon and Intel",
  included: "The Mac helper includes its runtime. Connect it to Computer Use in your MCP host; host setup is separate.",
  pendingTitle: "Mac download in preparation",
  pendingBody: "The public installer will appear here after Apple notarization and release checks are complete.",
  unavailableTitle: "Download availability could not be checked",
  unavailableBody: "Refresh this page to try again, or check the published releases below.",
  releases: "Published releases",
  receipt: "Download verification details",
  setup: "Set up your Mac",
  steps: [
    { title: "Install the app", body: "Open the disk image and drag Codewhale Computer Use into Applications. Open it from Applications, then choose Computer Use from the whale icon in your menu bar." },
    { title: "Review permissions", body: "Use the setup buttons to open Accessibility and Screen Recording in System Settings. You choose which permissions to grant." },
    { title: "Connect your agent", body: "Choose the Codewhale setup below for your CLI version. Compatible MCP Apps hosts (including Codewhale Desktop and codewhale web on main) can also render the preview live container viewport in chat and the side panel when paired with the main helper build." },
  ],
  controlsTitle: "Stay in control",
  controlsBody: "After you grant the macOS permissions, standard mode works in the background without per-app prompts. Apps you deny stay off limits; Pause suspends computer use and Stop computer use ends current sessions. Strict approval is optional. On main (not yet in the published Mac download), macOS adds window-scoped ScreenCaptureKit sharing with the purple menu-bar indicator and instant Stop Sharing revocation, virtual display parking that restores windows on exit, and a live MCP App viewport in chat and the side panel with Live, Refresh, Return window, and Stop controls.",
  updateTitle: "Updates when you choose",
  updateBody: "Choose Check for updates from the app. Before installing an update, it checks the download, Codewhale signature, and Apple notarization, and keeps the previous app for recovery.",
  help: "Setup and troubleshooting",
  notes: "Release notes",
  demo: "See the background check",
  source: "View on GitHub",
  platforms: "The Mac helper is a beta, and the marketplace plugin supports Mac. Window-scoped ScreenCaptureKit sharing, virtual display parking, and the live MCP App viewport are macOS-only preview additions on main. Published releases also include an unsigned experimental Windows x64 preview; Linux requires experimental source or Docker setup, and both use the shared desktop.",
  connectTitle: "Connect Codewhale",
  connectVersion: "Codewhale 0.10.2 includes an older Computer Use plugin. Installing the catalog entry does not upgrade it. Use the installed Mac helper directly over MCP.",
  connectLimit: "Direct MCP adds tools without plugin skills. Do not use it alongside the older built-in plugin. If that plugin is enabled, run /plugin disable computer-use first.",
  connectRuntime: "The app includes Node; no separate Node install is needed. If installed elsewhere, set APP to the actual app bundle path.",
  connectReload: "In a running terminal session, run /mcp reload and ask:",
  connectPrompt: "Check Computer Use permissions with request_access. Do not send input.",
  connectExpected: "Check for via: app, the helper version and any missing permissions. If the helper is missing, stop and follow the setup hint. This checks the connection and permissions only.",
  connectGuide: "MCP setup guide",
  contributeTitle: "Help improve Computer Use",
  contributeBody: "Improve the docs or test an app workflow and share reproducible results.",
  contributeGuide: "Contribution guide",
  contributeIssue: "Report an issue",
};
