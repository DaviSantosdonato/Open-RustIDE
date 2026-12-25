//! Default settings registry. Values marked "observed" match the defaults developers already
//! know from other editors (see docs/DECISOES.md); the rest are Open RustIDE's own.

use serde_json::{json, Value};

pub struct SettingDef {
    pub key: &'static str,
    pub default: fn() -> Value,
    pub description: &'static str,
    /// Allowed values for enum settings (shown as a drop-down in the settings editor).
    pub options: &'static [&'static str],
}

macro_rules! s {
    ($k:expr, $v:tt, $d:expr) => {
        SettingDef { key: $k, default: || json!($v), description: $d, options: &[] }
    };
    ($k:expr, $v:tt, $d:expr, [$($o:expr),*]) => {
        SettingDef { key: $k, default: || json!($v), description: $d, options: &[$($o),*] }
    };
}

pub fn default_font_family() -> &'static str {
    if cfg!(windows) {
        "Consolas, 'Courier New', monospace"
    } else if cfg!(target_os = "macos") {
        "Menlo, Monaco, 'Courier New', monospace"
    } else {
        "'Droid Sans Mono', monospace"
    }
}

pub fn registry() -> Vec<SettingDef> {
    vec![
        s!("editor.fontSize", (if cfg!(target_os = "macos") { 12 } else { 14 }), "Tamanho da fonte, em pixels."),
        SettingDef { key: "editor.fontFamily", default: || json!(default_font_family()), description: "Fonte do editor.", options: &[] },
        s!("editor.lineHeight", 0, "Altura da linha. 0 calcula pela fonte (×1,35, ou ×1,5 no macOS)."),
        s!("editor.tabSize", 4, "Quantos espaços vale um Tab."),
        s!("editor.insertSpaces", true, "Inserir espaços ao apertar Tab."),
        s!("editor.detectIndentation", true, "Descobrir a indentação pelo próprio arquivo."),
        s!("editor.wordWrap", "off", "Quebra de linha.", ["off", "on"]),
        s!("editor.lineNumbers", "on", "Números de linha.", ["on", "off", "relative"]),
        s!("editor.cursorBlinking", "blink", "Animação do cursor.", ["blink", "solid"]),
        s!("editor.cursorStyle", "line", "Formato do cursor.", ["line", "block", "underline"]),
        s!("editor.renderWhitespace", "selection", "Mostrar espaços em branco.", ["none", "selection", "all"]),
        s!("editor.renderLineHighlight", "line", "Destacar a linha atual.", ["none", "line"]),
        s!("editor.minimap.enabled", true, "Mostrar o minimapa."),
        s!("editor.bracketPairColorization.enabled", true, "Colorir pares de colchetes pelo nível de aninhamento."),
        s!("editor.inlayHints.enabled", "on", "Mostrar dicas do servidor de linguagem dentro do código (tipos, nomes de parâmetros).", ["on", "off"]),
        s!("editor.stickyScroll.enabled", true, "Fixar no topo as linhas dos blocos em que o cursor está ao rolar."),
        s!("editor.minimap.maxColumn", 120, "Máximo de colunas desenhadas no minimapa."),
        s!("editor.wordSeparators", "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?", "Caracteres que separam palavras."),
        s!("editor.autoClosingBrackets", "languageDefined", "Fechar parênteses e chaves sozinho.", ["languageDefined", "never"]),
        s!("editor.quickSuggestionsDelay", 10, "Espera, em ms, antes de mostrar sugestões."),
        s!("editor.hover.delay", 300, "Espera, em ms, antes de mostrar informações ao passar o mouse."),
        s!("editor.mouseWheelScrollSensitivity", 1, "Velocidade da roda do mouse."),
        s!("editor.fastScrollSensitivity", 5, "Velocidade da rolagem segurando Alt."),
        s!("editor.scrollBeyondLastLine", true, "Rolar além da última linha."),
        s!("editor.stopRenderingLineAfter", 10000, "Depois de quantos caracteres a linha para de ser desenhada."),
        s!("editor.formatOnSave", false, "Formatar ao salvar (pelo servidor de linguagem)."),
        s!("editor.codeLens", true, "Mostrar no fim da linha os comandos do servidor de linguagem e das extensões (rodar um teste, por exemplo)."),
        s!("editor.semanticHighlighting.enabled", true, "Colorir pelo que o servidor de linguagem entende do código."),
        s!("editor.rulers", [], "Réguas verticais nestas colunas."),
        s!("editor.emptySelectionClipboard", true, "Copiar a linha inteira quando nada está selecionado."),
        s!("files.autoSave", "off", "Salvar sozinho.", ["off", "afterDelay", "onFocusChange"]),
        s!("files.autoSaveDelay", 1000, "Espera, em ms, para salvar sozinho."),
        s!("files.exclude", {"**/.git": true, "**/.svn": true, "**/.hg": true, "**/.jj": true, "**/.DS_Store": true, "**/Thumbs.db": true}, "Padrões escondidos do explorador e da busca."),
        s!("files.trimTrailingWhitespace", false, "Remover espaços no fim das linhas ao salvar."),
        s!("files.insertFinalNewline", false, "Terminar o arquivo com uma linha em branco ao salvar."),
        s!("files.eol", "auto", "Fim de linha padrão.", ["auto", "\n", "\r\n"]),
        s!("files.hotExit", "onExit", "Reabrir arquivos não salvos na próxima vez.", ["off", "onExit"]),
        s!("search.maxResults", 20000, "Máximo de resultados da busca."),
        s!("search.exclude", {"**/node_modules": true, "**/bower_components": true, "**/*.code-search": true, "**/target": true}, "Padrões ignorados pela busca."),
        s!("search.useIgnoreFiles", true, "Respeitar o .gitignore na busca."),
        s!("terminal.integrated.scrollback", 1000, "Linhas que o terminal guarda."),
        s!("terminal.integrated.fontSize", 0, "Fonte do terminal (0 = a mesma do editor)."),
        s!("terminal.integrated.defaultProfile.windows", "PowerShell", "Shell no Windows.", ["PowerShell", "Command Prompt", "Git Bash"]),
        s!("terminal.integrated.cursorBlinking", false, "Piscar o cursor do terminal."),
        s!("workbench.colorTheme", "Dark 2026", "Tema de cor."),
        s!("workbench.iconTheme", "vs-seti", "Ícones dos arquivos.", ["vs-seti", "material-icon-theme"]),
        s!("workbench.startupEditor", "welcomePage", "O que aparece ao abrir sem nenhum arquivo.", ["welcomePage", "none"]),
        s!("workbench.editor.useModal", "some", "Abrir configurações e atalhos numa janela por cima do editor (some) ou numa aba (off).", ["some", "off"]),
        s!("workbench.editor.enablePreview", true, "Um clique abre o arquivo em aba de pré-visualização."),
        s!("workbench.sideBar.location", "left", "Lado da barra lateral.", ["left", "right"]),
        s!("workbench.statusBar.visible", true, "Mostrar a barra de status."),
        s!("workbench.activityBar.visible", true, "Mostrar a barra de atividades."),
        SettingDef {
            key: "window.titleBarStyle",
            default: || json!(if cfg!(windows) { "custom" } else { "native" }),
            description: "Barra de título: a do app (menus e botões da janela numa barra só) ou a do sistema. Vale ao abrir de novo.",
            options: &["custom", "native"],
        },
        s!("window.zoomLevel", 0, "Zoom (cada passo é 20%)."),
        s!("git.enabled", true, "Usar o Git."),
        s!("git.path", null, "Caminho do git."),
        s!("git.blame.editorDecoration.enabled", true, "Mostrar no fim da linha do cursor quem a mudou por último, quando e em qual commit."),
        s!("git.mergeEditor", true, "Abrir arquivos com conflito em três painéis: a versão atual, a que chega e o resultado."),
        s!("remote.SSH.configFile", "", "Arquivo de configuração do SSH. Vazio: o do seu usuário, ~/.ssh/config."),
        s!("remote.SSH.path", "", "Programa ssh a usar. Vazio: o do sistema."),
        s!("remote.SSH.exclude", [], "Pastas de outro computador que não são copiadas para este, pelo nome, além das que as ferramentas enchem (node_modules, target, .venv...)."),
        s!("remote.SSH.maxFileSizeMB", 5, "Arquivos maiores que isto, em MB, ficam só no outro computador."),
        s!("dev.containers.dockerPath", "", "Programa dos contêineres. Vazio: o Docker do sistema ou, sem ele, o Podman."),
        s!("git.autofetch", false, "Buscar atualizações do remoto de tempos em tempos."),
        s!("git.autofetchPeriod", 180, "Segundos entre essas buscas."),
        s!("git.decorations.enabled", true, "Colorir arquivos pelo estado no Git."),
        s!("scm.diffDecorations", "all", "Marcar alterações ao lado do código.", ["all", "none"]),
        s!("lsp.enabled", true, "Iniciar servidores de linguagem."),
        s!("lsp.servers", {
            "rust": ["rust-analyzer"],
            "antt": ["antt", "lsp"],
            "typescript": ["typescript-language-server", "--stdio"],
            "javascript": ["typescript-language-server", "--stdio"],
            "python": ["pyright-langserver", "--stdio"],
            "go": ["gopls"],
            "c": ["clangd"],
            "cpp": ["clangd"],
            "json": ["vscode-json-language-server", "--stdio"]
        }, "Comando do servidor de cada linguagem."),
        s!("workbench.language", "pt-BR", "Idioma da interface. Interface language.", ["pt-BR", "en"]),
        s!("update.check", true, "Ao abrir e a cada minuto, procura uma versão nova do Open RustIDE no GitLab e no GitHub."),
        s!(
            "update.auto",
            true,
            "Baixa e instala a versão nova sozinho, em segundo plano. Ela vale na próxima vez que o editor abrir. Desligado, pergunta antes."
        ),
        s!(
            "ai.inlineSuggestions",
            "manual",
            "Sugestões de código da IA no editor: só quando você pedir (Alt+\\), sozinhas quando você para de digitar, ou desligadas. Usam o provedor escolhido no chat, ou o Claude Code, e contam no limite ou na cobrança da sua conta. Vale só nas configurações do usuário.",
            ["manual", "auto", "off"]
        ),
        s!("ai.saveBeforeSending", true, "Salva os arquivos alterados desta pasta antes de enviar uma mensagem no chat, para a IA ler a versão atual."),
        s!("ai.claude.path", "", "Onde está o programa do Claude Code. Vazio, procura sozinho. Vale só nas configurações do usuário."),
        s!("ai.openllms.path", "", "Onde está o programa do Open-LLMs. Vazio, procura sozinho. Vale só nas configurações do usuário."),
        s!("ai.openworld.url", "", "Endereço do painel do Open World, para entrar na conta e usar o crédito. Vazio, usa o do projeto. Vale só nas configurações do usuário."),
        s!("ai.codex.path", "", "Onde está o programa do Codex. Vazio, procura sozinho. Vale só nas configurações do usuário."),
        s!("extensions.autoUpdate", true, "Instalar sozinho as versões novas das extensões que você instalou."),
        s!("extensions.autoCheckUpdates", true, "Procurar no registro versões novas das extensões instaladas, uma vez cada vez que o editor abre."),
        s!("extensions.showPopular", true, "Mostrar em Extensões as mais baixadas do registro."),
        s!("extensions.registry.url", "https://open-vsx.org", "Registro aberto onde a busca de extensões procura e de onde baixa os pacotes."),
        s!(
            "extensions.runCode",
            "own",
            "Quais extensões podem rodar código (precisa do Node.js): só as instaladas no Open RustIDE, todas (inclusive as da pasta do VS Code) ou nenhuma.",
            ["own", "all", "off"]
        ),
        s!(
            "settingsSync.ignoredSettings",
            [],
            "Configurações que ficam só neste computador quando a sincronização está ligada, pelo nome. Com - na frente, uma que ficaria aqui vai também."
        ),
        s!("extensions.disabled", [], "Extensões que não rodam código, pelo identificador. Vale para o perfil em uso."),
        s!("testing.gutterEnabled", true, "Mostrar ao lado do código o botão de rodar e o resultado de cada teste."),
        s!("testing.saveBeforeTest", true, "Salvar os arquivos abertos antes de rodar os testes."),
        s!("debug.adapters", {
            "lldb": ["lldb-dap"],
            "cppdbg": ["OpenDebugAD7"],
            "debugpy": ["python", "-m", "debugpy.adapter"],
            "node": ["js-debug-adapter"]
        }, "Comando do adaptador de depuração de cada tipo."),
    ]
}

pub fn defaults_object() -> serde_json::Map<String, Value> {
    registry().into_iter().map(|d| (d.key.to_string(), (d.default)())).collect()
}
