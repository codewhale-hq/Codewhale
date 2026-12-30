import type { DocsWebDict } from "../types";

/** 「打开浏览器客户端」页的简体中文词典；与 `en/docs-web.ts` 逐段对应。 */
export const docsWeb: DocsWebDict = {
  metaTitle: "打开浏览器客户端 · Codewhale 文档",
  metaDescription:
    "在本机浏览器中打开 Codewhale，了解与其他设备共享对话的条件。",
  bodyClassName: "text-ink-soft leading-[1.9] tracking-wide",
  title: "打开浏览器客户端",
  lede:
    "比起终端，更喜欢浏览器窗口？Codewhale 可以在你的机器上提供自己的客户端。它显示的是同一个本地会话，审批和沙箱都相同。",
  sections: [
    {
      id: "start",
      title: "启动",
      blocks: [
        { p: "在你希望 Codewhale 工作的文件夹中运行：" },
        { code: "codewhale web\ncodewhale web --port 8788   # if 7878 is taken", lang: "终端" },
        {
          p: "Codewhale 会在 `http://127.0.0.1:7878` 启动本地服务，打印一个一次性链接，并在默认浏览器中打开它。如果浏览器没有打开，请在十分钟内使用打印出来的链接。在终端按 Ctrl+C 即可停止，浏览器会话也随之结束。",
        },
      ],
    },
    {
      id: "use",
      title: "在浏览器中工作",
      blocks: [
        {
          p: "浏览器客户端可以列出和搜索你的会话线程，显示对话记录及每个工具的结果，并提供输入框。你可以开始、引导或中断一个回合，回应审批，给线程改名或归档。你的提供商密钥始终留在 Codewhale 中，不会被复制到浏览器存储里。",
        },
      ],
    },
    {
      id: "local",
      title: "只在本机使用",
      blocks: [
        {
          list: [
            "服务只监听 `127.0.0.1`。没有任何选项能把它开放到你的网络，也无法在不认证的情况下运行。",
            "链接中携带的是一次性代码，而不是你的访问令牌。打开链接时，这个代码会换成一个绑定到当前进程的 cookie，随即失效。",
            "不要通过路由器、公共代理或隧道转发这个端口。如果要在手机或另一台机器上使用，请参阅 [Runtime API](/docs/runtime-api)，并先读一读它的认证规则。",
          ],
        },
      ],
    },
    {
      id: "remote",
      title: "远程控制预览",
      blocks: [
        {
          p: "`codewhale web` 在本机运行。远程控制默认关闭，需要 [Codewhale 账号](/docs/account)，且服务必须接受你当前使用的构建版本。用 `/rc status` 检查状态。如果服务拒绝该版本，请继续在本机使用。",
        },
        {
          code: `/rc status
/rc link
/rc open
/rc stop`,
          lang: "Codewhale",
        },
        {
          p: "服务可用时，用 `/rc` 请求共享。已关联的设备可以查看消息和审批请求，其中可能包含任务说明。共享的会话快照会略去内部项目指令、技能列表和回合元数据。会话保留原有权限，包括完全访问权限。允许前请先在主机上核对具体操作。远程审批每次只能允许一次调用。",
        },
        {
          p: "在终端输入的后续消息可能要等上一个远程回合同步完成才会发出。发给 worker 的草稿仍可编辑。请先查看对话记录，再决定是否重发。用 `/rc stop` 停止共享。",
        },
      ],
    },
    {
      id: "fix",
      title: "遇到问题时",
      blocks: [
        {
          rows: [
            ["端口被占用", "用 `--port` 指定一个空闲端口。"],
            ["浏览器没有打开", "在十分钟内，把打印出来的链接复制到同一台机器上的浏览器中打开。"],
            ["链接已过期或已被使用", "这是预期行为。重新运行 `codewhale web` 获取新链接。"],
            ["模型没有回复", "web 命令不负责配置提供商。请检查 `codewhale doctor` 和 `/provider`。"],
          ],
        },
      ],
    },
  ],
  next: [
    {
      href: "/docs/runtime-api",
      label: "用 Runtime API 自动化",
      note: "浏览器客户端所基于的本地 API。",
    },
    {
      href: "/docs/auth",
      label: "连接模型提供商",
      note: "为浏览器客户端接上一个模型。",
    },
    {
      href: "/docs/modes",
      label: "设置模式与审批",
      note: "浏览器中同样适用这些审批设置。",
    },
  ],
  sourceNote: "来源文档：docs/WEB.md · 修改时同步更新 docs-map.ts。",
};
