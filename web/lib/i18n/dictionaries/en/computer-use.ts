import type { ComputerUseDict } from "../types";

/**
 * English reference dictionary for `app/[locale]/computer-use/page.tsx` and
 * the Computer Use section of the install page. Product names (Codewhale,
 * Computer Use), the menu items Pause, Stop and Check for updates, and the
 * macOS setting names stay as the app shows them.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · macOS & Windows · Codewhale",
  metaDescription: "Let an agent work in macOS and Windows apps while you keep using your computer. Download the Computer Use helper or use it built into Codewhale Desktop.",
  title: "Computer Use",
  lead: "Let your agent work in macOS and Windows apps while you keep using your computer.",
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
    { title: "Install the helper", body: "On macOS, open the disk image, drag Codewhale Computer Use into Applications, and launch it from Applications. On Windows, extract the x64 preview ZIP and launch Codewhale Computer Use.exe (or use the built-in Computer Use toggle inside Codewhale Desktop)." },
    { title: "Review permissions", body: "On macOS, use the setup buttons to grant Accessibility and Screen Recording in System Settings. On Windows, no extra OS permissions are required beyond standard desktop access; use the tray Control Panel or Mini preview to monitor and control sessions." },
    { title: "Connect your agent", body: "Choose the macOS or Windows MCP setup command below. Compatible MCP Apps hosts (including Codewhale Desktop and codewhale web) automatically render the live container viewport in chat and the side panel with Bring to front, Background, Pause, Live, Refresh, and Stop controls." },
  ],
  controlsTitle: "Stay in control",
  controlsBody: "Standard mode runs in the background without per-app prompts. Apps you deny stay off limits; Pause suspends computer use and Stop computer use ends current sessions, while strict approval remains optional. Published releases ship window-scoped ScreenCaptureKit sharing and virtual display parking on macOS, PrintWindow background window capture and UIA accessibility on Windows 11, and the live MCP App viewport across both platforms.",
  updateTitle: "Updates when you choose",
  updateBody: "On macOS, choose Check for updates from the app to verify the download, Codewhale signature, and Apple notarization before replacing the bundle (keeping the previous copy for recovery). On Windows, download the latest x64 preview archive and verify its SHA-256 checksum.",
  help: "Setup and troubleshooting",
  notes: "Release notes",
  demo: "See the background check",
  source: "View on GitHub",
  platforms: "Published releases include the notarized universal macOS app and an unsigned Windows 11 x64 preview with full native desktop parity (PrintWindow background capture, UIA controls, paced Win11 input, and live MCP App viewport), and the marketplace plugin supports both macOS and Windows. Linux remains available via experimental source or Docker setup.",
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
