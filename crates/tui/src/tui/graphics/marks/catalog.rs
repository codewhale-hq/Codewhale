pub(super) fn lookup(id: &str, light: bool) -> Option<(&'static str, &'static [u8])> {
    let mark: (&str, &[u8]) = match (id, light) {
        ("codewhale", _) => (
            "codewhale",
            include_bytes!("../../../../assets/mark-96.png"),
        ),
        ("arcee", _) => (
            "arcee",
            include_bytes!("../../../../assets/marks/arcee.png"),
        ),
        ("cerebras", _) => (
            "cerebras",
            include_bytes!("../../../../assets/marks/cerebras.png"),
        ),
        ("deepseek", false) => (
            "deepseek-dark",
            include_bytes!("../../../../assets/marks/deepseek-dark.png"),
        ),
        ("deepseek", true) => (
            "deepseek-light",
            include_bytes!("../../../../assets/marks/deepseek-light.png"),
        ),
        ("fireworks", _) => (
            "fireworks",
            include_bytes!("../../../../assets/marks/fireworks.png"),
        ),
        ("github", false) => (
            "github-dark",
            include_bytes!("../../../../assets/marks/github-dark.png"),
        ),
        ("github", true) => (
            "github-light",
            include_bytes!("../../../../assets/marks/github-light.png"),
        ),
        ("groq", _) => ("groq", include_bytes!("../../../../assets/marks/groq.png")),
        ("lmstudio", _) => (
            "lmstudio",
            include_bytes!("../../../../assets/marks/lmstudio.png"),
        ),
        ("minimax", _) => (
            "minimax",
            include_bytes!("../../../../assets/marks/minimax.png"),
        ),
        ("mistral", _) => (
            "mistral",
            include_bytes!("../../../../assets/marks/mistral.png"),
        ),
        ("novita", true) => (
            "novita",
            include_bytes!("../../../../assets/marks/novita.png"),
        ),
        ("orcarouter", _) => (
            "orcarouter",
            include_bytes!("../../../../assets/marks/orcarouter.png"),
        ),
        ("qwen", _) => ("qwen", include_bytes!("../../../../assets/marks/qwen.png")),
        ("stepfun", _) => (
            "stepfun",
            include_bytes!("../../../../assets/marks/stepfun.png"),
        ),
        ("together", _) => (
            "together",
            include_bytes!("../../../../assets/marks/together.png"),
        ),
        ("xiaomi-mimo", _) => (
            "xiaomi-mimo",
            include_bytes!("../../../../assets/marks/xiaomi-mimo.png"),
        ),
        ("zai", _) => ("zai", include_bytes!("../../../../assets/marks/zai.png")),
        _ => return None,
    };
    Some(mark)
}
