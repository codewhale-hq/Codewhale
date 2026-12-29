import type { DocsPageDict } from "../i18n/dictionaries/types";

const EN: DocsPageDict = {
  metaTitle: "Sign in to Codewhale · Codewhale Docs",
  metaDescription:
    "Sign in with an existing Codewhale account, recover a shared terminal session, sign out, and find data export and deletion.",
  bodyClassName: "text-ink-soft leading-relaxed",
  title: "Sign in to Codewhale",
  lede:
    "You can work locally without an account. If you have an existing account, sign in from the desktop app to use it with the same terminal profile. Cloud computers are invite-only.",
  sections: [
    {
      id: "no-account",
      title: "What needs no account",
      blocks: [
        {
          p: "You can use Codewhale today without signing in anywhere. These surfaces run on your machine with your own provider key or a local model:",
        },
        {
          list: [
            "The terminal: run `codewhale` in a project folder.",
            "The local browser client: run `codewhale web` and use it in a browser tab on the same machine. See [Open the browser client](/docs/web).",
            "Local work in the desktop app. See [the app page](/app).",
          ],
        },
        {
          p: "A provider key and a Codewhale account are separate. To connect a model, follow [Connect a provider](/docs/auth).",
        },
      ],
    },
    {
      id: "web",
      title: "Sign in on the web",
      blocks: [
        {
          p: "With an existing account, open `app.codewhale.net/login` and choose how to continue: Continue with GitHub, Continue with Google, or Continue with email. For email, Codewhale sends a code or a link to your address, depending on how sign-in is set up; follow it to finish. The page needs JavaScript.",
        },
        {
          note: "Remote Control is a preview. The service must accept your exact build. Check `/rc status` before relying on a link. See [sharing and approvals](/docs/web#remote).",
        },
      ],
    },
    {
      id: "desktop",
      title: "Sign in from the desktop app",
      blocks: [
        {
          note: "Sign-in is not available in every build yet, and these steps describe the app as it stands today.",
        },
        {
          steps: [
            "In the app, press Sign in. It appears in Settings, Account, and beside features that need an account.",
            "Your browser opens the Codewhale approval page.",
            "Read the page titled \"Sign in to the Codewhale app?\". It lists the app, the device and the account.",
            "Continue only if you started this from the app a moment ago, then press \"Sign in to the app\". Press Cancel if you did not.",
            "The page says you are signed in. Return to the app.",
          ],
        },
        {
          p: "If approval expires, start again from the app. Your folders, conversations and model keys stay on your computer.",
        },
      ],
    },
    {
      id: "terminal",
      title: "Use an existing account in the terminal",
      blocks: [
        {
          p: "On 0.10.5, sign in under Settings > Account in Codewhale Desktop on the same computer and profile. Terminal sign-in needs 0.10.6 or later. On those versions, run `codewhale login` or type `/login` in the terminal interface. Use `codewhale login --no-open` to open the link yourself. Check the code before approving, then return to the terminal.",
        },
        {
          p: "Run `codewhale account status` to check the session. If the service reports HTTP 503, the account service is unavailable. Try again later.",
        },
        {
          rows: [
            ["codewhale account status", "Shows which account this profile is signed in to, or says that it is not signed in."],
            ["codewhale account logout", "Removes this profile's account session."],
          ],
          codeTerms: true,
        },
        {
          p: "Signing in alone does not upload keys. If the 0.10.6 terminal offers to share selected provider keys with cloud computers, press Enter to skip. Browser sign-ins stay on this device.",
        },
      ],
    },
    {
      id: "headless",
      title: "Use a machine with no browser",
      blocks: [
        {
          p: "On a server or in CI you cannot approve a sign-in in a browser. Use an account API key instead: set `CODEWHALE_API_KEY` to a key that starts with `cwc_key_`. You create the key from a signed-in terminal with `codewhale account api-keys create --name <name>`.",
        },
        {
          p: "Cloud projects and agents require a signed-in profile. Unset `CODEWHALE_API_KEY` before using that profile.",
        },
      ],
    },
    {
      id: "phone",
      title: "Sign in on a phone",
      blocks: [
        {
          p: "The mobile apps are not public yet. For a browser, see [web sign-in](/docs/account#web).",
        },
      ],
    },
    {
      id: "sign-out",
      title: "Sign out",
      blocks: [
        { p: "Desktop and the terminal share the account session for the same local profile and service. Signing out ends that shared session. Your folders, conversations and model keys stay on this computer." },
        {
          rows: [
            ["Desktop app", "Press Sign out in Settings, Account, or press your name at the bottom of the sidebar and choose Sign out."],
            ["Terminal", "Run `codewhale account logout`."],
            ["Web", "Press Use another account on the signed-in page."],
          ],
        },
        {
          note: "Use `codewhale account logout` to end the account session. Use `codewhale logout --all` only if you intend to remove all saved provider credentials too.",
        },
      ],
    },
    {
      id: "data",
      title: "Export your data or delete your account",
      blocks: [
        {
          p: "To save a copy of your account records, open Settings, Account, Data & privacy in the desktop app and press Export my data. If you cannot sign in, email help@codewhale.net and ask for an export.",
        },
        {
          p: "You cannot delete your account in the app yet. To ask us to delete your account and its data, email help@codewhale.net from the address on your account. A person will confirm your request and delete your cloud computers. We cannot erase all remaining account data yet, and we will tell you when it is erased and what we must keep. Files on your computer stay there.",
        },
      ],
    },
    {
      id: "guide",
      title: "The full app guide",
      blocks: [
        {
          p: "The step-by-step guide to the desktop app, including everything it shows when you sign in, is at [docs.codewhale.net](https://docs.codewhale.net).",
        },
      ],
    },
  ],
  next: [
    {
      href: "/docs/auth",
      label: "Connect a provider",
      note: "Give Codewhale a model with a provider key or a local model.",
    },
    {
      href: "/docs/web",
      label: "Open the browser client",
      note: "Use Codewhale in a browser tab on your own machine, with no account.",
    },
    {
      href: "/docs/trust",
      label: "See what leaves your machine",
      note: "What stays local, what a provider receives, and how to turn usage counting off.",
    },
  ],
  sourceNote:
    "Source: crates/cli (login, account status, account logout, logout) at the published release tag, the desktop app's sign-in flow and Settings, Account · Update docs-map.ts when changing.",
  sourceGroups: [
    {
      claim: { feature: "account-login", describesCurrentRow: true },
      sections: [
        {
          id: "source-account-login",
          title: "Recover a terminal session",
          blocks: [
            {
              p: "On 0.10.5, use Settings > Account in Codewhale Desktop with the same profile. On 0.10.6 or later, run `codewhale login` again.",
            },
            {
              p: "`/logout`, `codewhale logout` and `codewhale account logout` end only the account session and keep local model connections and conversations. `codewhale logout --all` removes every saved provider credential as well, and asks you to confirm first.",
            },
          ],
        },
      ],
    },
  ],
};

const ZH: DocsPageDict = {
  metaTitle: "登录 Codewhale · Codewhale 文档",
  metaDescription:
    "使用已有的 Codewhale 账号登录，恢复终端共享会话，退出登录，以及查找导出和删除数据的入口。",
  bodyClassName: "text-ink-soft leading-[1.9] tracking-wide",
  title: "登录 Codewhale",
  lede:
    "在本机工作无需账号。已有账号的用户可以在桌面应用登录，并在终端使用同一配置档。云端计算机仅限受邀使用。",
  sections: [
    {
      id: "no-account",
      title: "哪些用法不需要账号",
      blocks: [
        {
          p: "现在不登录任何账号也可以使用 Codewhale。下面这些入口都在你的机器上运行，使用你自己的提供商密钥或本地模型：",
        },
        {
          list: [
            "终端：在项目文件夹里运行 `codewhale`。",
            "本地浏览器客户端：运行 `codewhale web`，在同一台机器的浏览器标签页中使用。详见[打开浏览器客户端](/docs/web)。",
            "桌面应用中的本地工作。详见[应用页面](/app)。",
          ],
        },
        {
          p: "提供商密钥和 Codewhale 账号是两回事。要连接模型，请看[连接模型提供商](/docs/auth)。",
        },
      ],
    },
    {
      id: "web",
      title: "在网页登录",
      blocks: [
        {
          p: "已有账号时，打开 `app.codewhale.net/login`，选择登录方式：使用 GitHub 继续、使用 Google 继续，或使用邮箱继续。选择邮箱时，Codewhale 会根据登录的设置向你的地址发送验证码或链接，按提示完成即可。该页面需要 JavaScript。",
        },
        {
          note: "远程控制是预览功能，服务必须先接受当前构建。使用链接前请运行 `/rc status`。详见[共享与审批](/docs/web#remote)。",
        },
      ],
    },
    {
      id: "desktop",
      title: "从桌面应用登录",
      blocks: [
        {
          note: "并非所有版本都已提供登录，下面的步骤描述的是它今天的状态。",
        },
        {
          steps: [
            "在应用中点击登录。它出现在设置的账号页，也出现在需要账号的功能旁边。",
            "浏览器会打开 Codewhale 的批准页面。",
            "阅读标题为“登录 Codewhale 应用？”的页面。它会列出应用、设备和账号。",
            "只有在你刚刚从应用里发起了登录时才继续，然后点击“登录应用”。如果不是你发起的，请点击取消。",
            "页面提示已登录后，回到应用即可。",
          ],
        },
        {
          p: "如果批准页面已过期，请从桌面应用重新开始。你的文件夹、对话和模型密钥会保留在本机。",
        },
      ],
    },
    {
      id: "terminal",
      title: "在终端使用已有账号",
      blocks: [
        {
          p: "使用 0.10.5 时，请在同一台电脑上使用相同的配置档，在桌面应用的「设置」>「账号」中登录。终端登录需要 0.10.6 或更高版本。在这些版本中，运行 `codewhale login`，或在终端界面输入 `/login`。如需自行打开链接，请运行 `codewhale login --no-open`。核对验证码后批准登录，再返回终端。",
        },
        {
          p: "运行 `codewhale account status` 检查会话。如果服务返回 HTTP 503，说明账号服务暂不可用，请稍后重试。",
        },
        {
          rows: [
            ["codewhale account status", "显示这个配置档登录的是哪个账号，或说明尚未登录。"],
            ["codewhale account logout", "移除这个配置档的账号会话。"],
          ],
          codeTerms: true,
        },
        {
          p: "仅登录不会上传密钥。如果 0.10.6 终端询问是否与云端计算机共享选定的提供商密钥，可按回车键跳过。浏览器登录凭据保留在本机。",
        },
      ],
    },
    {
      id: "headless",
      title: "在没有浏览器的机器上使用",
      blocks: [
        {
          p: "在服务器或 CI 中无法用浏览器批准登录。请改用账号 API 密钥：把 `CODEWHALE_API_KEY` 设为以 `cwc_key_` 开头的密钥。你可以在已登录的终端里用 `codewhale account api-keys create --name <name>` 创建它。",
        },
        {
          p: "云端项目和智能体需要已登录的配置档。使用该配置档前，请先取消设置 `CODEWHALE_API_KEY`。",
        },
      ],
    },
    {
      id: "phone",
      title: "在手机上登录",
      blocks: [
        {
          p: "手机应用尚未公开。使用浏览器时，参阅[在网页上登录](/docs/account#web)。",
        },
      ],
    },
    {
      id: "sign-out",
      title: "退出登录",
      blocks: [
        { p: "桌面应用和终端在使用同一台电脑上的相同配置档和服务时共享账号会话。退出登录会结束该共享会话。你的文件夹、对话和模型密钥仍保留在这台电脑上。" },
        {
          rows: [
            ["桌面应用", "在设置的账号页点击退出登录，或点击侧边栏底部你的名字并选择退出登录。"],
            ["终端", "运行 `codewhale account logout`。"],
            ["网页", "在已登录页面点击使用其他账号。"],
          ],
        },
        {
          note: "要结束账号会话，请使用 `codewhale account logout`。只有在确定还要删除所有已保存的提供商凭据时，才使用 `codewhale logout --all`。",
        },
      ],
    },
    {
      id: "data",
      title: "导出数据或删除账号",
      blocks: [
        {
          p: "要保存一份账号记录，请在桌面应用中打开设置、账号、数据与隐私，点击导出我的数据。如果无法登录，请发邮件到 help@codewhale.net 请求导出。",
        },
        {
          p: "目前还不能在应用中删除账号。如需请求删除账号及其数据，请用账号所用的邮箱地址发邮件到 help@codewhale.net。我们会由专人确认你的请求并删除你的云端计算机。目前我们还无法清除其余全部账号数据；清除完成后，我们会告知你，并说明必须保留哪些内容。你电脑上的文件会保留。",
        },
      ],
    },
    {
      id: "guide",
      title: "完整的应用指南",
      blocks: [
        {
          p: "桌面应用的分步指南，包括登录时界面显示的所有内容，见 [docs.codewhale.net](https://docs.codewhale.net)。",
        },
      ],
    },
  ],
  next: [
    {
      href: "/docs/auth",
      label: "连接模型提供商",
      note: "用提供商密钥或本地模型，让 Codewhale 有模型可用。",
    },
    {
      href: "/docs/web",
      label: "打开浏览器客户端",
      note: "在你自己机器的浏览器标签页中使用 Codewhale，无需账号。",
    },
    {
      href: "/docs/trust",
      label: "了解哪些数据会离开本机",
      note: "哪些留在本地、提供商会收到什么，以及如何关闭使用统计。",
    },
  ],
  sourceNote:
    "来源：已发布版本标签下的 crates/cli（login、account status、account logout、logout）、桌面应用的登录流程与设置中的账号页 · 修改时请同步 docs-map.ts。",
  sourceGroups: [
    {
      claim: { feature: "account-login", describesCurrentRow: true },
      sections: [
        {
          id: "source-account-login",
          title: "恢复终端会话",
          blocks: [
            {
              p: "使用 0.10.5 时，请在 Codewhale 桌面应用的「设置」中打开「账号」，使用同一配置档登录。使用 0.10.6 或更高版本时，请重新运行 `codewhale login`。",
            },
            {
              p: "`/logout`、`codewhale logout` 和 `codewhale account logout` 只结束账号会话，保留本地模型连接和对话。`codewhale logout --all` 还会移除所有已保存的提供商凭据，并会先请你确认。",
            },
          ],
        },
      ],
    },
  ],
};

export function getDocsAccount(locale: string): DocsPageDict {
  return locale === "zh" ? ZH : EN;
}
