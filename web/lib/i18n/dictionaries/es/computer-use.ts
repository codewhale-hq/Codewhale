import type { ComputerUseDict } from "../types";

/**
 * Spanish dictionary for `app/[locale]/computer-use/page.tsx` and the
 * Computer Use section of the install page. Neutral Spanish (Latin America
 * and Spain), informal `tú`, matching the register of the other es
 * dictionaries. Product names (Codewhale, Computer Use), the menu items
 * Pause, Stop and Check for updates, and the macOS setting names stay as
 * the app shows them.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · Vista previa · Codewhale",
  metaDescription: "Deja que tu agente trabaje en apps de macOS y Windows. En un Mac, puedes seguir usando el ordenador mientras trabaja. Descarga el asistente de Computer Use.",
  title: "Computer Use",
  lead: "Deja que tu agente trabaje en apps de macOS y Windows. En un Mac, puedes seguir usando el ordenador mientras trabaja.",
  publisher: "Por Codewhale",
  download: "Descargar para Mac",
  downloadZip: "Archivo ZIP (lo usa el actualizador integrado en la aplicación)",
  downloadWindows: "Descargar para Windows (vista previa x64)",
  windowsReceipt: "Sumas de comprobación SHA-256 de Windows",
  requirements: "macOS 13.5 o posterior (Apple silicon e Intel) · Vista previa de Windows 11 x64",
  included: "Una sola descarga. No necesitas instalar Node ni un compilador por separado.",
  pendingTitle: "Descarga para Mac en preparación",
  pendingBody: "El instalador público aparecerá aquí cuando se completen la notarización de Apple y las comprobaciones de lanzamiento.",
  unavailableTitle: "No se pudo comprobar la disponibilidad de la descarga",
  unavailableBody: "Recarga esta página para volver a intentarlo o consulta los lanzamientos publicados más abajo.",
  releases: "Lanzamientos publicados",
  receipt: "Datos de verificación de la descarga",
  whatsNewTitle: "Novedades de {version}",
  whatsNewScope: "Novedades de la beta de macOS, la versión preliminar sin firmar para Windows x64 y las versiones experimentales para Linux.",
  whatsNewItems: [
    { title: "Comprueba el destino antes de escribir", body: "Puedes exigir que el agente escriba en un campo o una celda concretos. Si no puede confirmar el destino, se detiene antes de escribir." },
    { title: "Inspecciona una aplicación al abrirla", body: "Pide una captura de pantalla y el árbol de accesibilidad a la vez al abrir la aplicación." },
    { title: "Revisa los permisos del Mac", body: "Comprobar el permiso de grabación de pantalla ya no genera una captura. Si macOS tarda en responder, el estado queda como desconocido." },
    { title: "Trabaja en segundo plano en Windows", body: "Computer Use prueba primero los controles de accesibilidad. Algunas acciones aún usan el ratón o el teclado." },
    { title: "Lee hojas de cálculo en Linux", body: "El agente puede leer los valores de las celdas visibles, la selección actual y el formato del texto." },
  ],
  whatsNewLimits: "Todas las acciones de un lote comparten un límite de tiempo. Si se agota, revisa qué pasos se ejecutaron antes de volver a intentarlo.",
  setup: "Configura Computer Use",
  steps: [
    { title: "Instala la aplicación", body: "Abre la imagen de disco y arrastra Codewhale Computer Use a «Aplicaciones». Ábrela desde «Aplicaciones» y luego elige Computer Use en el icono de la ballena de la barra de menús. En Windows, descomprime el ZIP y abre Codewhale Computer Use.exe." },
    { title: "Revisa los permisos", body: "Usa los botones de configuración para abrir «Accesibilidad» y «Grabación de pantalla» en Ajustes del Sistema. Tú decides qué permisos conceder. Windows no necesita permisos adicionales." },
    { title: "Conecta tu agente", body: "En la terminal de Codewhale, abre /plugin y activa Computer Use (Node.js 20 o posterior). En la primera instalación, revisa los permisos cuando Codewhale verifique la descarga. Si no aparece el interruptor, usa la conexión MCP directa de abajo." },
  ],
  controlsTitle: "Mantén el control",
  controlsBody: "Tras conceder los permisos de macOS, el modo estándar funciona sin pedir permiso para cada app. Las apps que bloquees siguen fuera de su alcance; Pause suspende el uso del ordenador y Stop computer use termina las sesiones actuales. La aprobación estricta es opcional. Pide una vista previa en directo cuando quieras ver lo que hace.",
  updateTitle: "Actualizaciones cuando tú quieras",
  updateBody: "Elige Check for updates (buscar actualizaciones) en la aplicación. Antes de instalar una actualización, comprueba la descarga, la firma de Codewhale y la notarización de Apple, y conserva la versión anterior por si necesitas recuperarla. En Windows, descarga el ZIP más reciente y verifica su suma de comprobación SHA-256.",
  help: "Configuración y solución de problemas",
  notes: "Notas de la versión",
  demo: "Ver la comprobación en segundo plano",
  source: "Ver en GitHub",
  platforms: "La aplicación de macOS está notarizada. La vista previa para Windows 11 x64 no está firmada. Linux es experimental, desde el código fuente o con Docker. En Windows y Linux, algunas acciones usan tu ratón y teclado reales.",
  connectTitle: "Conexión MCP directa",
  connectVersion: "Codewhale 0.10.2 incluye un plugin Computer Use antiguo. Instalar la entrada del catálogo no lo actualiza. Conecta directamente el asistente de Mac instalado mediante MCP.",
  connectLimit: "La conexión MCP directa añade herramientas sin las habilidades del plugin. Para evitar duplicados, si el plugin está activado, ejecuta primero /plugin disable computer-use.",
  connectRuntime: "La aplicación incluye Node; no hace falta instalarlo por separado. Si está instalada en otra ubicación, asigna a APP la ruta real del paquete de la aplicación.",
  connectReload: "En una sesión de terminal en ejecución, ejecuta /mcp reload y pide:",
  connectPrompt: "Comprueba los permisos de Computer Use con request_access. No envíes ninguna entrada.",
  connectExpected: "Comprueba que la respuesta indique via: app, la versión del asistente y los permisos que falten. Si no se encuentra el asistente, detente y sigue la indicación de configuración. Esto solo comprueba la conexión y los permisos.",
  connectGuide: "Guía de configuración de MCP",
  contributeTitle: "Ayuda a mejorar Computer Use",
  contributeBody: "Mejora la documentación o prueba un flujo de trabajo en una aplicación y comparte resultados reproducibles.",
  contributeGuide: "Guía de contribución",
  contributeIssue: "Informar de un problema",
};
