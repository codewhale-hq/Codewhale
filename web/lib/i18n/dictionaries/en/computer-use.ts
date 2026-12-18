import type { ComputerUseDict } from "../types";

/**
 * English reference dictionary for `app/[locale]/computer-use/page.tsx` and
 * the Computer Use section of the install page. Product names (Codewhale,
 * Computer Use), the menu items Pause, Stop and Check for updates, and the
 * macOS setting names stay as the app shows them.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · macOS & Windows · Codewhale",
  metaDescription: "Let your agent work in macOS and Windows apps. On a Mac, you can keep using the computer while it works. Download the helper, or use it built into Codewhale Desktop.",
  title: "Computer Use",
  lead: "Let your agent work in macOS and Windows apps. On a Mac, you can keep using the computer while it works.",
  publisher: "By Codewhale",
  download: "Download for Mac",
  downloadZip: "ZIP archive (used by the in-app updater)",
  downloadWindows: "Download for Windows (x64 preview)",
  windowsReceipt: "Windows SHA-256 checksums",
  requirements: "macOS 13.5+ (Apple silicon & Intel) · Windows 11 x64 preview",
  included: "Each desktop helper includes its Node runtime. Codewhale Desktop also bundles Computer Use directly, or you can connect the standalone helper to any compatible MCP host.",
  pendingTitle: "Download in preparation",
  pendingBody: "The public installer will appear here after Apple notarization and release checks are complete.",
  unavailableTitle: "Download availability could not be checked",
  unavailableBody: "Refresh this page to try again, or check the published releases below.",
  releases: "Published releases",
  receipt: "Download verification details",
  setup: "Set up Computer Use",
  steps: [
    { title: "Install the helper", body: "On macOS, open the disk image, drag Codewhale Computer Use into Applications, and launch it from Applications. On Windows, extract the x64 preview ZIP and launch Codewhale Computer Use.exe." },
    { title: "Review permissions", body: "On macOS, use the setup buttons to grant Accessibility and Screen Recording in System Settings. Windows needs no extra permissions." },
    { title: "Connect your agent", body: "Choose the macOS or Windows MCP setup command below." },
  ],
  controlsTitle: "Stay in control",
  controlsBody: "Standard mode runs without per-app prompts. Apps you deny stay off limits; Pause suspends computer use and Stop computer use ends current sessions, while strict approval remains optional.",
  updateTitle: "Updates when you choose",
  updateBody: "On macOS, choose Check for updates in the app. It verifies the download, the Codewhale signature and Apple notarization before it installs, and keeps the previous copy. On Windows, download the latest ZIP and check its SHA-256 checksum.",
  help: "Setup and troubleshooting",
  notes: "Release notes",
  demo: "See the background check",
  source: "View on GitHub",
  platforms: "The macOS app is notarized. The Windows 11 x64 preview is unsigned. Linux is experimental, from source or Docker. On Windows and Linux, some actions use your real mouse and keyboard.",
  connectTitle: "Connect Codewhale",
  connectVersion: "Codewhale 0.10.2 includes an older Computer Use plugin. Installing the catalog entry does not upgrade it. Use the installed desktop helper directly over MCP.",
  connectLimit: "Direct MCP adds tools without plugin skills. Do not use it alongside an older built-in plugin; if that plugin is enabled, run /plugin disable computer-use first.",
  connectRuntime: "Both the macOS app and the Windows preview bundle Node; no separate Node install is needed. If installed elsewhere, set APP to the actual helper directory.",
  connectReload: "In a running terminal session, run /mcp reload and ask:",
  connectPrompt: "Check Computer Use permissions with request_access. Do not send input.",
  connectExpected: "Check for via: app, the helper version and any missing permissions. If the helper is missing, stop and follow the setup hint. This checks the connection and permissions only.",
  connectGuide: "MCP setup guide",
  contributeTitle: "Help improve Computer Use",
  contributeBody: "Improve the docs or test an app workflow and share reproducible results.",
  contributeGuide: "Contribution guide",
  contributeIssue: "Report an issue",
};
