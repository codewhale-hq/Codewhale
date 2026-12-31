import type { DocsFirstTimeDict } from "../types";

export const docsFirstTime: DocsFirstTimeDict = {
  metaTitle: "Use Codewhale for the first time · Codewhale Docs",
  metaDescription:
    "Download the desktop app or install the terminal app, choose the folder Codewhale works in, connect a model and finish a first task, with no terminal experience needed.",
  bodyClassName: "text-ink-soft leading-relaxed",
  title: "Use Codewhale for the first time",
  lede:
    "This page takes you from downloading the desktop app, or opening a terminal for the first time, to finishing a small task with Codewhale. It also explains which folder to start in, because that folder decides what Codewhale can change.",
  sections: [
    {
      id: "what-you-need",
      title: "Check what you need",
      blocks: [
        {
          p: "The desktop app needs a Mac with macOS 13 or later, or a Linux x64 computer. The terminal app runs on a Mac, a Windows x64 PC or a Linux computer. Either way you need a project folder, and to get answers you need a model: an API key from a model provider, or Ollama running on your computer.",
        },
        {
          p: "A hosted provider bills you directly for what you use, and a model you run yourself needs no key.",
        },
        {
          note: "Codewhale Desktop has no Windows download. On Windows, install the terminal app.",
        },
      ],
    },
    {
      id: "desktop-app",
      title: "Start in the desktop app",
      blocks: [
        {
          p: "Download the desktop app for macOS or Linux from [the install page](/install#desktop). It brings its own copy of the agent, so it does not need the terminal app.",
        },
        {
          steps: [
            "Open Codewhale and choose the folder you want to work in.",
            "When Codewhale asks whether it can work with the files in that folder, choose Trust folder for a folder you know.",
            "Choose a model provider and connect it with its API key, or choose Ollama while it is running on your computer.",
            "Type a task in the message box. Permissions, next to the model name, sets what the agent may do without asking: Ask, Accept Edits, Plan, Auto-Review or Full Access.",
            "When Codewhale asks to run a command, choose Allow or Deny.",
          ],
        },
        {
          p: "When Codewhale has changed files, open the change in the Review panel to stage it, discard it or commit it.",
        },
        {
          note: "The desktop app does not add a `codewhale` command to your terminal. For that, install the terminal app below.",
        },
      ],
    },
    {
      id: "terminal-app",
      title: "Start in the terminal app",
      blocks: [
        {
          p: "Use the terminal app on Windows, or whenever you would rather type commands. It runs on a Mac, a Windows x64 PC or a Linux computer, and the install needs an internet connection.",
        },
        {
          p: "The terminal app is free. The sections below take you from opening a terminal to stopping, undoing and quitting.",
        },
      ],
    },
    {
      id: "open-terminal",
      title: "Open a terminal",
      blocks: [
        {
          p: "A terminal is a window where you type commands instead of clicking. A command runs when you press Return, which is Enter on Windows.",
        },
        {
          rows: [
            ["macOS", "Press Cmd+Space, type Terminal and press Return."],
            ["Windows", "Open the Start menu, type PowerShell and press Enter."],
            ["Linux", "Open your applications menu and search for Terminal. On Ubuntu, Ctrl+Alt+T opens one."],
          ],
        },
        {
          note: "Paste with Cmd+V on a Mac and Ctrl+V on Windows. Most Linux terminals paste with Ctrl+Shift+V.",
        },
      ],
    },
    {
      id: "install",
      title: "Install Codewhale",
      blocks: [
        {
          p: "On a Mac or Linux, paste this command and press Return. It downloads Codewhale, checks the download, and adds Codewhale to your PATH, the list of folders your terminal searches for commands.",
        },
        { code: "curl -fsSL https://codewhale.net/install.sh | sh", lang: "macOS · Linux" },
        { p: "On Windows, paste this command and press Enter:" },
        { code: "winget install --id HunterBown.CodeWhale --exact --source winget", lang: "Windows" },
        {
          p: "When it finishes, open a new terminal window so it picks up the new PATH. Then check that it worked: a version number means Codewhale is installed.",
        },
        { code: "codewhale --version", lang: "Terminal" },
        {
          p: "If the terminal says `command not found`, follow [the PATH steps on the install page](/install#install-path).",
        },
      ],
    },
    {
      id: "choose-folder",
      title: "Choose the folder to work in",
      blocks: [
        {
          p: "Start Codewhale in the folder you want it to work in. Its file tools use that folder as the workspace. Check permissions before you give it access to other folders.",
        },
        {
          p: "On macOS, Seatbelt can restrict command writes. On Linux this requires bubblewrap. Windows has no Codewhale OS sandbox. Review commands carefully on every platform.",
        },
        {
          rows: [
            ["A folder for one project", "Start here. A small folder makes it easier to review changes and use `/undo`."],
            ["A new, empty folder", "A good start for something new, such as a website or a script. The next section shows how to make one."],
            ["A folder that holds several projects", "Lets one task read and change files across all of them. Pick the smallest folder that holds everything the task needs; in a very large folder Codewhale turns snapshots off and tells you."],
            ["Your home folder, Desktop, Documents or Downloads", "Codewhale runs there, but `/undo` and snapshots are off in these folders themselves because they are too broad to snapshot safely. A folder inside one of them works normally."],
          ],
        },
        {
          note: "Snapshots are Codewhale's own copies of the files it changes. It keeps them in its settings folder, not in your project, and they work without git.",
        },
        {
          p: "Use `/trust` to check the current folder. To add one more folder, type `/trust add` followed by its path. Full Access can give commands access to the whole computer.",
        },
        {
          p: "In the 0.10.6 terminal, new profiles normally allow ordinary edits inside the workspace’s Git repository. Sensitive files and folders without Git still require approval.",
        },
      ],
    },
    {
      id: "open-in-folder",
      title: "Open a terminal in that folder",
      blocks: [
        {
          rows: [
            ["macOS Finder", "Control-click the folder and choose Services > New Terminal at Folder. If it is missing, turn it on in System Settings > Keyboard > Keyboard Shortcuts > Services > Files and Folders."],
            ["Windows File Explorer", "Right-click the folder and choose Open in Terminal. On Windows 10, hold Shift while you right-click and choose Open PowerShell window here."],
            ["Any terminal", "Type `cd` and a space, drag the folder from Finder or File Explorer into the window, and press Return."],
            ["Without moving", "Start Codewhale with `-C` and the folder's path, for example `codewhale -C ~/Projects/my-site` on a Mac."],
          ],
        },
        { p: "These commands find your way around from inside a terminal. They work on a Mac, on Linux and in PowerShell." },
        {
          codeTerms: true,
          rows: [
            ["pwd", "Shows the folder you are in."],
            ["ls", "Lists what is in it."],
            ["cd Documents", "Moves into the Documents folder inside the current one."],
            ["cd ..", "Moves up one folder."],
            ["mkdir my-site", "Makes a new folder called my-site."],
          ],
        },
        {
          note: "Type the first letters of a folder name and press Tab, and the terminal finishes the name for you.",
        },
      ],
    },
    {
      id: "connect",
      title: "Start Codewhale in the terminal and connect a model",
      blocks: [
        { code: "codewhale", lang: "Terminal" },
        {
          p: "Type `/connect` and choose where to run your model. Sign in or enter a key when prompted. If you run Ollama locally, pick Ollama and choose a model you installed.",
        },
        {
          p: "Saved provider keys stay on this computer unless you choose to share them with cloud computers. Use `/model` to switch models.",
        },
        {
          p: "If Codewhale asks whether to work with the instructions and files in this folder, answer yes for a folder you made yourself.",
        },
      ],
    },
    {
      id: "first-task",
      title: "Give it a first task in the terminal",
      blocks: [
        {
          p: "Type what you want in plain words and press Return. A safe first task changes nothing, for example: `Explain what is in this folder and what each file is for. Do not change anything.`",
        },
        {
          p: "Then try one that makes a file, for example: `Make a file called packing-list.md with a packing list for a weekend trip.`",
        },
        {
          p: "Check [modes and approvals](/docs/modes) before you start. Some settings allow file edits without asking. Read each proposed command before you allow it.",
        },
      ],
    },
    {
      id: "stop-undo-quit",
      title: "Stop, undo and quit in the terminal",
      blocks: [
        {
          codeTerms: true,
          rows: [
            ["Esc", "Stops the task that is running. Ctrl+C does the same."],
            ["/undo", "Restore a snapshot when available. In 0.10.6, undo stops if it would overwrite a later edit."],
            ["/diff", "Shows what changed in this folder."],
            ["/compact", "In 0.10.6, Make room keeps the original chat if a summary saves no space. The request still counts toward usage. Add a focus, as in `/compact keep test results`, to request a specific summary even if it takes more space."],
            ["/receipts", "Lists what Codewhale did: files, commands and approvals."],
            ["/exit", "Quits Codewhale. Ctrl+D also quits when the message box is empty."],
            ["codewhale --continue", "Run it in the same folder to pick up your last conversation there."],
          ],
        },
      ],
    },
    {
      id: "help",
      title: "Get help",
      blocks: [
        {
          p: "Type `/help` in the terminal app to list its commands. In 0.10.6, choosing `/provider`, `/view`, `/role` or `/rc` in Help fills the input box. You can edit the command before sending it. [Ask in the Codewhale Discord](https://discord.gg/37gfS3ksug), or read [what to do when something goes wrong](/docs/troubleshooting).",
        },
      ],
    },
  ],
  next: [
    {
      href: "/docs/guide",
      label: "Start your first task",
      note: "More first prompts and how to check the answer.",
    },
    {
      href: "/docs/auth",
      label: "Connect a provider",
      note: "Save a key, check which key is used, or run a local model.",
    },
    {
      href: "/docs/modes",
      label: "Set modes and approvals",
      note: "Decide which commands and edits stop for your approval.",
    },
  ],
  sourceNote:
    "Source documents: docs/GUIDE.md, docs/INSTALL.md, docs/MODES.md, docs/SANDBOX.md, docs/KEYBINDINGS.md · Update docs-map.ts when changing.",
};

const TERMINAL_ONLY_TITLES: Record<string, string> = {
  connect: "Start Codewhale and connect a model",
  "first-task": "Give it a first task",
  "stop-undo-quit": "Stop, undo and quit",
};

export const docsFirstTimeTerminal: DocsFirstTimeDict = {
  ...docsFirstTime,
  metaDescription:
    "Open a terminal, install Codewhale, pick the folder it works in, connect a model and finish a first task, with no terminal experience needed.",
  lede:
    "This page takes you from opening a terminal for the first time to finishing a small task with Codewhale. It also explains which folder to start in, because that folder decides what Codewhale can change.",
  sections: [
    {
      id: "what-you-need",
      title: "Check what you need",
      blocks: [
        {
          p: "You need a Mac, a Windows x64 PC or a Linux computer, and an internet connection for the install. To get answers you also need a model: an API key from a hosted provider such as DeepSeek, or a model running on your own computer with Ollama.",
        },
        {
          p: "The terminal app is free and open source. A hosted provider bills you directly for what you use, and a model you run yourself needs no key.",
        },
      ],
    },
    ...docsFirstTime.sections
      .filter((section) => !["what-you-need", "desktop-app", "terminal-app"].includes(section.id))
      .map((section) =>
        section.id === "help"
          ? { ...section, blocks: [{ p: "Type `/help` in Codewhale to list its commands. [Ask in the Codewhale Discord](https://discord.gg/37gfS3ksug), or read [what to do when something goes wrong](/docs/troubleshooting)." }] }
          : { ...section, title: TERMINAL_ONLY_TITLES[section.id] ?? section.title },
      ),
  ],
};
