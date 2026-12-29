import type { ComputerUseDict } from "../types";

/**
 * Brazilian Portuguese dictionary for `app/[locale]/computer-use/page.tsx`
 * and the Computer Use section of the install page. Product names, the menu
 * items Pause, Stop and Check for updates, and the macOS setting names stay
 * as the app shows them.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · Prévia · Codewhale",
  metaDescription: "Deixe seu agente trabalhar em aplicativos do macOS e do Windows. No Mac, você pode continuar usando o computador enquanto o agente trabalha. Baixe o assistente do Computer Use.",
  title: "Computer Use",
  lead: "Deixe seu agente trabalhar em aplicativos do macOS e do Windows. No Mac, você pode continuar usando o computador enquanto o agente trabalha.",
  publisher: "Por Codewhale",
  download: "Baixar para Mac",
  downloadZip: "Arquivo ZIP (usado pelo atualizador interno do app)",
  downloadWindows: "Baixar para Windows (prévia x64)",
  windowsReceipt: "Somas de verificação SHA-256 do Windows",
  requirements: "macOS 13.5+ (Apple silicon e Intel) · Prévia para Windows 11 x64",
  included: "Um único download do app. Não é preciso instalar o Node nem um compilador à parte.",
  pendingTitle: "Download para Mac em preparação",
  pendingBody: "O instalador público aparecerá aqui assim que a notarização da Apple e as verificações de lançamento forem concluídas.",
  unavailableTitle: "Não foi possível verificar a disponibilidade do download",
  unavailableBody: "Atualize esta página para tentar de novo ou confira os lançamentos publicados abaixo.",
  releases: "Lançamentos publicados",
  receipt: "Detalhes de verificação do download",
  whatsNewTitle: "Novidades da versão {version}",
  whatsNewScope: "Estas mudanças são para o app do Mac.",
  whatsNewItems: [
    { title: "Ler páginas da web e apps Electron", body: "Seu agente vê a página no Chrome e no VS Code já na primeira olhada." },
    { title: "Arrastar itens em mais apps", body: "Seu agente agora pode arrastar uma peça no Xadrez, por exemplo." },
    { title: "Ir mais longe em listas longas", body: "Seu agente abre pelo nome as linhas abaixo da parte visível de uma lista, inclusive nos Ajustes do Sistema." },
    { title: "Ver janelas minimizadas", body: "Seu agente pode olhar uma janela minimizada e deixá-la minimizada." },
    { title: "Perguntar antes de mais compras", body: "Seu agente também pergunta antes de pressionar um botão de compra cujo nome vem apenas do texto dentro dele." },
  ],
  whatsNewLimits: "Arrastar ainda não funciona no LibreOffice e, no Chrome, no VS Code e em apps semelhantes, exige uma porta de depuração já aberta. Os botões de compra só são reconhecidos quando o rótulo está em inglês.",
  setup: "Configure o Computer Use",
  steps: [
    { title: "Instale o app", body: "Abra a imagem de disco e arraste o Codewhale Computer Use para a pasta Aplicativos. Abra-o a partir de Aplicativos e escolha Computer Use no ícone da baleia na barra de menus. No Windows, extraia o ZIP e abra o Codewhale Computer Use.exe." },
    { title: "Revise as permissões", body: "Use os botões de configuração para abrir Acessibilidade e Gravação de Tela nos Ajustes do Sistema. Você decide quais permissões conceder. O Windows não precisa de permissões adicionais." },
    { title: "Conecte seu agente", body: "No terminal do Codewhale, abra /plugin e ative o Computer Use (Node.js 20 ou posterior). Na primeira instalação, revise as permissões após o Codewhale verificar o download. Se não houver um interruptor, use a conexão MCP direta abaixo." },
  ],
  controlsTitle: "Mantenha o controle",
  controlsBody: "Após conceder as permissões do macOS, o modo padrão funciona sem pedir autorização para cada app. Os apps que você bloquear continuam inacessíveis; Pause suspende o uso do computador e Stop computer use encerra as sessões atuais. A aprovação estrita é opcional. Peça uma prévia ao vivo quando quiser acompanhar o trabalho.",
  updateTitle: "Atualizações quando você quiser",
  updateBody: "Escolha Check for updates (buscar atualizações) no app. Antes de instalar uma atualização, ele verifica o download, a assinatura do Codewhale e a notarização da Apple, e mantém a versão anterior do app para recuperação. No Windows, baixe o ZIP mais recente e confira a soma de verificação SHA-256.",
  help: "Configuração e solução de problemas",
  notes: "Notas de lançamento",
  demo: "Veja a verificação em segundo plano",
  source: "Ver no GitHub",
  platforms: "O aplicativo para macOS é notarizado. A prévia para Windows 11 x64 não é assinada. O Linux é experimental, a partir do código-fonte ou com Docker. No Windows e no Linux, algumas ações usam seu mouse e teclado reais.",
  connectTitle: "Conexão MCP direta",
  connectVersion: "O Codewhale 0.10.2 inclui um plugin Computer Use antigo. Instalar a entrada do catálogo não o atualiza. Conecte o assistente de Mac instalado diretamente por MCP.",
  connectLimit: "A conexão MCP direta adiciona ferramentas sem as habilidades do plugin. Para evitar duplicatas, se o plugin estiver ativo, execute primeiro /plugin disable computer-use.",
  connectRuntime: "O aplicativo inclui Node; não é preciso instalá-lo separadamente. Se estiver instalado em outro local, defina APP com o caminho real do pacote do aplicativo.",
  connectReload: "Em uma sessão de terminal em execução, execute /mcp reload e peça:",
  connectPrompt: "Verifique as permissões do Computer Use com request_access. Não envie nenhuma entrada.",
  connectExpected: "Confira via: app, a versão do assistente e as permissões ausentes na resposta. Se o assistente não for encontrado, pare e siga a orientação de configuração. Isso verifica apenas a conexão e as permissões.",
  connectGuide: "Guia de configuração do MCP",
  contributeTitle: "Ajude a melhorar o Computer Use",
  contributeBody: "Melhore a documentação ou teste um fluxo de trabalho em um aplicativo e compartilhe resultados reproduzíveis.",
  contributeGuide: "Guia de contribuição",
  contributeIssue: "Relatar um problema",
};
