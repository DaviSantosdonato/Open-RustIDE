# Novidades

## v0.4

- **Pastas de outro computador, por SSH:** **Arquivo > Abrir pasta de outro computador (SSH)...**. O terminal, as tarefas, o Git, os testes, as linguagens, os depuradores e os comandos da IA rodam lá. O editor trabalha em uma cópia e mantém os dois lados iguais: o que mudou nos dois espera a sua escolha, e o que você salva sem conexão vai quando ela voltar. Usa o `ssh` do sistema, com o seu `~/.ssh/config`, chaves e senhas. Testado do Windows para um Ubuntu. Veja `docs/SSH.md`.
- **Conflitos do Git em três painéis:** a versão atual e a que chega, alinhadas, e o resultado embaixo, que é o próprio editor. Dá para aceitar um lado, os dois ou escrever, ir de um conflito ao outro e concluir, o que salva e prepara o arquivo. Vale para merge, rebase e cherry-pick. `git.mergeEditor` desliga. Veja `docs/CONFLITOS.md`.
- Um arquivo que ainda tem conflitos marcados pede confirmação antes de ser preparado, e o commit espera todos serem resolvidos. **Preparar todas**, em Alterações em conflito, agora prepara os arquivos dessa lista.
- Corrigido: na comparação de arquivos, as cores saíam do lugar em linhas com tabulação.
- **Painel de testes:** acha os testes de Rust, Python (pytest e unittest), Go, Vitest, Jest e `node --test`, roda todos, um grupo ou um só, e mostra o resultado na lista, na margem e na linha que falhou. Depura testes de Rust e Python, e **Corrigir com a IA** manda a falha para o chat. Atalhos com Ctrl+;. Veja `docs/TESTES.md`.
- **Botão da IA** colorido e com nome, no alto da janela.
- **Pastas do WSL** (Windows): **Arquivo > Abrir pasta no WSL...** ou o botão no canto da barra de baixo. O terminal, as tarefas, o Git, os servidores de linguagem, os depuradores e os comandos da IA rodam no Linux. As extensões, o Claude Code e o Codex continuam no Windows. Testado com o Ubuntu 26.04, Rust e Python. Veja `docs/WSL.md`.
- **Logos oficiais dos provedores de IA** na página de provedores, na lista de modelos e no chat.
- **Editor:** expandir e encolher a seleção, selecionar todas as ocorrências (Ctrl+Shift+L), pular uma, desfazer o último cursor, ir para o colchete que combina, comentar bloco, juntar, ordenar e inverter linhas, apagar repetidas, trocar para maiúsculas, snake_case e outros, dobrar por nível, ir para a última edição. Substituir pode manter as maiúsculas. A sugestão aceita entra em todos os cursores.
- **Snippets:** o mesmo campo em vários lugares muda junto.
- **Linguagens:** símbolos do projeto (Ctrl+T), espiar a definição (Alt+F12), quem chama e o que é chamado, formatar a seleção e ao salvar, organizar importações, corrigir tudo e cores pelo sentido do código. `editor.codeLens` mostra **Run** no fim da linha de cada teste, com o rust-analyzer.
- **Git:** conflitos com botões no próprio texto, amend, desfazer o último commit, preparar ou desfazer só um trecho, rebase, tags, cherry-pick, clonar, repositórios remotos, renomear e apagar branches.
- **Terminal, tarefas e depuração:** localizar (Ctrl+F no terminal), renomear e escolher o programa; erros das tarefas em Problemas; reiniciar, rodar até o cursor, parar em exceções e ver o valor ao passar o mouse.
- **Abas fixas** e comparação de arquivos: com o salvo, com outro arquivo ou com a área de transferência.
- **Extensões:** CodeLens, tokens semânticos, símbolos do projeto, ícones na margem, menus `editor/title` (em "Mais ações"), controle de versão próprio e segredos no cofre de senhas do sistema. Versões novas se instalam sozinhas (`extensions.autoUpdate`).
- As descrições das configurações agora também estão em inglês.
- **Escolha seu provedor de IA:** uma página com o Claude Code, o Codex e mais de 20 serviços (OpenRouter, Claude, GPT, Gemini, Grok, DeepSeek, Mistral, Qwen, Kimi, GLM, Groq e outros), modelos no próprio computador (Ollama, LM Studio) e qualquer endereço compatível com a API da OpenAI. Você cola a sua chave, que fica no cofre de senhas do sistema. Valem os mesmos pedidos de permissão. As conversas com esses serviços só foram testadas com um simulador.
- **Editar com IA no próprio código** (Ctrl+I): a diferença aparece antes, e nada muda sem você aceitar.
- **Desfazer** (e refazer) de uma vez os arquivos que uma resposta editou. O que comandos mudaram não volta.
- **Imagens no chat:** colar, arrastar ou anexar.
- Blocos de código do chat e dos textos Markdown com as cores da linguagem.
- As sugestões de código e a mensagem do commit usam o provedor escolhido, quando é um serviço com chave.
- **Chat com IA** (Ctrl+Alt+I), pelo Claude Code ou Codex instalados e com a conta deles. Respostas em tempo real, mudanças com a diferença à vista e pedido de permissão, três modos (perguntar antes, editar sozinha, só planejar), escolha de modelo, histórico e o arquivo aberto como contexto. Pergunta se você confia na pasta antes de abrir a IA nela pela primeira vez. No Codex, mudar arquivos só foi testado com um simulador. Veja `docs/IA.md`.
- **Sugestões de código com IA** (Alt+\\; Tab aceita), e **mensagem do commit** escrita a partir das mudanças. Usam o Claude Code. `ai.inlineSuggestions` liga as automáticas ou desliga tudo.
- **Explicar** e **Corrigir com a IA** no menu do botão direito.
- Blocos de código em textos Markdown têm botão de copiar.
- Corrigido: Esc no editor tirava o foco do texto em vez de fechar a lista de sugestões ou voltar a um cursor só.
- Corrigido: em janelas estreitas, os botões do alto não ficam mais por cima da busca.
- Corrigido: marcas de lista desalinhadas nas páginas das extensões.
- **Rattle para as IAs:** `open-rustide --mcp` é um servidor MCP com cinco ferramentas: ver o crate, conferir as metas abertas, compilar e provar, ler os contratos e buscar na documentação oficial, que vai junto. **Rattle: conectar uma IA** liga ao Claude Code, ao Codex ou copia a configuração. Só diz "provado" quando o build inteiro passa sem exceções. Ainda não testado com uma prova real. Veja `docs/MCP.md`.
- **Rattle: verificar o crate** mostra em Problemas as metas de prova abertas, com os fatos conhecidos e o texto para colar.
- Corrigido: no Linux, os painéis web das extensões não abriam (faltava o suporte a X11 na compilação).
- Corrigido: nomes de pasta e de crate com caracteres especiais não chegam mais ao terminal do WSL.
- **O app se atualiza sozinho.** Cada push no `main` que passa nos testes vira uma versão. O editor confere ao abrir e a cada minuto, baixa em segundo plano, confere o SHA-256 e troca o próprio arquivo; a versão nova vale na próxima vez que ele abrir, ou na hora com **Reiniciar agora**. `update.auto` desligado volta a perguntar antes; `update.check` desligado não procura.
- **Logo nova,** o caranguejo de olhos ciano: janela, barra de título, tela vazia e, agora, o ícone do `.exe`.
- **Visual refeito com as medidas do VS Code:** abas ligadas ao editor, barra de ícones unida à lateral, centro de comandos, menus, avisos, listas, campos e botões. Temas **Dark 2026** (o novo padrão), **Light 2026**, **Dark Modern** e **Light Modern**; os da Open World continuam. Quem já escolheu um tema fica com ele.
- **Ícones Codicons** na interface e **Seti** nos arquivos (`workbench.iconTheme`; o Material continua disponível).
- **Extensões com logo,** downloads, nota e editor verificado, na lista e na busca. Página com o README, recursos e botões, também para as que ainda não foram instaladas. Lista das mais baixadas (`extensions.showPopular` desliga).
- **Configurações** com índice ao lado, marca no que foi mudado e volta ao padrão. Atalhos em tabela, paleta, localizar, busca, controle de versão e boas-vindas refeitos.
- Hovers mostram Markdown com negrito, código, listas, tabelas e links clicáveis.
- Corrigido: no Linux e no macOS, os painéis web das extensões não achavam seus arquivos locais (estilos, scripts e imagens).
- Corrigido: resultados da busca cortavam a linha antes da palavra encontrada.
- **Extensões mexem no editor:** decorações, menus do botão direito, listas de escolha com marcas, avisos com botões, progresso, documentos virtuais, terminais e configurações. As extensões de CSS, JSON, HTML, TypeScript, Emmet e npm que vêm com o VS Code ativam no nosso processo de extensões; a de CSS foi conferida também dentro do editor.
- **Gramáticas TextMate:** o editor colore com as gramáticas das extensões instaladas.
- **Grupos de editores** lado a lado ou um embaixo do outro, e **terminais divididos**.
- **Perfis** (engrenagem › Perfis): cada um com suas configurações, atalhos e snippets. Dá para exportar e importar.
- Desabilitar uma extensão sem desinstalar (`extensions.disabled`).
- Corrigido: Enter com a lista de sugestões aberta fechava a lista em vez de aceitar. Cores transparentes de temas saíam mais fortes que o pedido. Um `settings.json` com erro de escrita não é mais sobrescrito.
- **Dobra de código:** setas na margem, "⋯" no bloco dobrado (um clique abre), Ctrl+Shift+[ e Ctrl+Shift+], Ctrl+K Ctrl+L, dobrar tudo (Ctrl+K Ctrl+0) e desdobrar tudo (Ctrl+K Ctrl+J). O cursor pula o que está escondido, e a dobra acompanha as edições.
- **Quebra de linha:** Alt+Z no editor aberto ou `editor.wordWrap` para todos. A continuação respeita o recuo da linha.
- **Barra de título própria no Windows:** menus, busca e botões da janela numa barra só. Arrastar move, dois cliques maximizam e as bordas redimensionam. `window.titleBarStyle: "native"` volta à do sistema, que continua sendo o padrão no Linux e no macOS.
- **Abas:** as que não cabem agora rolam (antes sumiam), a ativa está sempre à vista, e dá para arrastar para reordenar ou levar para outro grupo. O botão "⋯" abre um menu; antes fechava tudo.
- **Terminal:** selecionar com o mouse (palavra com dois cliques, linha com três), Ctrl+C copia quando há seleção, botão direito copia ou cola, e Ctrl+clique abre endereços e `arquivo:linha`.
- **Ir para o símbolo** (Ctrl+Shift+O ou `@`) com ícones e filtro, também sem servidor de linguagem. A trilha acima do editor mostra os símbolos em volta do cursor e é clicável.
- **Modo zen** (Ctrl+K Z), **pastas recentes** (Ctrl+R; antes só a última ficava guardada), tema **Open World Meia-noite** e prévia do tema enquanto você escolhe.
- Avisos com botão de fechar, que ficam na tela enquanto o mouse está neles. Ícones de arquivo no abrir rápido e ícones por tipo nas sugestões. Barra de status com ícones do app no lugar de emojis. Medidas mais compactas.
- Configurações que existiam e não faziam nada agora funcionam: `editor.wordWrap`, `editor.renderLineHighlight`, `editor.minimap.maxColumn`, `editor.quickSuggestionsDelay`, `files.eol`, `terminal.integrated.cursorBlinking`, `workbench.sideBar.location`, `workbench.activityBar.visible`, `git.decorations.enabled` e `scm.diffDecorations`.
- Removido: o botão "Contas", que não fazia nada.
- Painéis web de extensões também no Linux (X11, com WebKitGTK 4.1) e na barra lateral (`registerWebviewViewProvider`). O CI abre um painel de verdade no Windows, no Linux e no macOS e confere a troca de mensagens.
- macOS: um executável universal (Apple Silicon e Intel) e o app `Open RustIDE.app`.
- Leitor de tela: o editor anuncia o arquivo e a linha, e lê o texto da linha do cursor. Botões que só apareciam com o mouse agora também existem para teclado e leitor de tela.
- Inglês: as últimas mensagens que saíam só em português.
- Novos testes de interface: buscar e abrir o resultado, preparar alteração no Git, breakpoint com F9.

## v0.3.0

macOS, interface em inglês, leitor de tela, árvores e painéis web de extensões, renomear arquivos e erros do Rattle em Problemas. Detalhes abaixo e em `docs/notas/v0.3.0.md`.

## Interface (em andamento)

- Toda a interface em português do Brasil: menus, paleta de comandos, barras, painéis, avisos, configurações e boas-vindas. Ids de comando e chaves de configuração continuam iguais.
- Nova tela de boas-vindas com a marca, ações em linhas com o atalho ao lado e pastas recentes.
- Títulos em Segoe UI Semibold (600) e fonte de símbolos para ✓ ↑ ↓ não virarem quadradinhos.
- Histórico do Git em uma linha por commit, cortado com reticências.
- `--screenshot` ganhou `--size LARGURAxALTURA` e `--scene` (editor, boas-vindas, busca, git, paleta, configuracoes, claro). A janela abre fora da tela.
- `OPEN_RUSTIDE_DATA_DIR` troca a pasta de dados, para prints e testes não usarem o perfil de ninguém.
- Corrigido: a fonte da interface não carregava no Windows.
- Visual refeito do zero. A barra lateral, os editores e o painel agora são cartões de cantos arredondados sobre um fundo mais escuro, com 6 px de respiro entre eles.
- Abas, itens da barra de atividades e abas do painel viram pílulas. O item ativo ganha o azul da marca.
- Barra de título com uma caixa central "Buscar arquivos e comandos" que abre a paleta. Atalhos aparecem como teclinhas em todo lugar.
- Paleta de comandos maior, com campo de busca próprio, linhas de 32 px e as letras encontradas em destaque.
- Configurações numa coluna centralizada: um cartão por opção, com o nome em português, a chave técnica embaixo e o controle à direita.
- Diálogos e avisos com cantos, sombra e botão principal azul. Apagar fica em vermelho.
- Textos de dica dos campos em cinza, para não parecerem texto digitado.
- A barra lateral se ajusta a janelas estreitas e a busca não transborda mais.
- Ícones de arquivo discretos (uma folha com a ponta dobrada, na cor da linguagem em tom suave) na árvore, nas abas e na busca, no lugar das bolinhas coloridas. Configurações, Git e imagens têm desenho próprio.
- Guias finas de indentação sempre visíveis na árvore de arquivos.
- Editor: cores por nível nos pares de colchetes (`editor.bracketPairColorization.enabled`), guias de indentação que atravessam linhas em branco e guia ativa realçada.
- Rolagem fixa: ao rolar, as linhas de abertura dos blocos em que você está ficam presas no topo e levam até elas com um clique (`editor.stickyScroll.enabled`).
- Voltar e Avançar entre os lugares visitados: setas na barra de título, menu Ir e Alt+← / Alt+→.
- Tema escuro em cinzas neutros, com cores de sintaxe mais legíveis.
- Explorador ganhou **Estrutura** (funções, tipos e blocos do arquivo, com o item onde está o cursor destacado; vem do servidor de linguagem ou, sem ele, de uma leitura própria para Rust, JS/TS, Python, Go e Markdown) e **Linha do tempo** (commits que mexeram no arquivo, com `há 3 dias`).
- Ícones novos: os da interface vêm do Lucide e os de arquivos e pastas vêm do Material Icon Theme (mais de mil tipos reconhecidos), desenhados a partir de SVG. Licenças em `assets/icons/LICENSES.md`.
- Servidor de linguagem mais completo: **ações de código e correções rápidas** (Ctrl+.), **assinatura da função** ao digitar `(` ou `,` (Ctrl+Shift+Espaço), **dicas no código** (tipos e nomes de parâmetros; `editor.inlayHints.enabled`) e **destaque das ocorrências** do símbolo sob o cursor. Edições pedidas pelo servidor (`workspace/applyEdit`) agora são aplicadas.
- Quando o servidor de linguagem para, aparece um aviso dizendo onde ver o motivo (e, para o rust-analyzer, como instalar).
- Correção: o pedido de dicas mandava uma linha além do fim do arquivo e o servidor recusava.
- **Diff lado a lado** no controle de versão: clicar num arquivo alterado mostra a versão anterior à esquerda e a atual à direita, alinhadas, com cores de sintaxe, contagem +/−, setas para a alteração anterior/próxima e `Abrir arquivo`. Arquivos preparados comparam HEAD com o índice.
- Instalar sem instalador: o próprio executável se instala com **Open RustIDE: instalar neste computador** (ou `open-rustide --install`). Ele vai para `%LOCALAPPDATA%\Programs\Open RustIDE`, sem pedir administrador, com atalho no menu Iniciar e entrada em Aplicativos instalados, de onde dá para desinstalar. Configurações e extensões ficam onde estão.
- Atualização automática: uma vez por dia o editor procura uma versão nova nos Releases do GitHub e oferece instalar. Ele baixa, confere o SHA-256 publicado pelo GitHub, fecha, troca o executável e abre de novo. Também dá para procurar na hora com **Open RustIDE: procurar atualizações**. Desligue com `update.check`.
- macOS (Apple Silicon): o CI compila e testa num Mac e o release sobe `open-rustide-<versão>-macos-arm64`, o nome que o atualizador já procura. Sem assinatura: o macOS pede para liberar na primeira vez (Ajustes do Sistema › Privacidade e Segurança).
- Interface em inglês: `"workbench.language": "en"` troca menus, comandos da paleta, barra lateral, painéis, diálogos, barra de status e as mensagens mais comuns (cerca de 400 textos em `src/i18n/en.tsv`). Algumas mensagens raras e os textos de extensões continuam como vierem.
- Leitor de tela: o AccessKit está ligado. Os controles do egui já se descrevem; abas, linhas da árvore, barra de atividades, status, resultados de busca, depuração e listas agora têm nome e papel (`src/workbench/a11y.rs`).
- Testes de interface que clicam e digitam (`egui_kittest`): acham os controles pelo nome que o leitor de tela ouve, abrem um arquivo pelo explorador, digitam no editor e salvam com Ctrl+S; trocam para inglês e rodam um comando pela paleta.
- Painéis web de extensões (`createWebviewPanel`) no Windows e no macOS: a página abre numa aba, `acquireVsCodeApi().postMessage` e `webview.postMessage` funcionam nos dois sentidos, `asWebviewUri` serve só arquivos da extensão, do projeto e de `localResourceRoots`, e as variáveis `--vscode-*` seguem o tema. Testado ao vivo com o WebView2: ida e volta em ~1,2 s desde a abertura do editor, CSS da extensão carregado e cor de fundo do tema na página. No Linux a aba mostra um aviso.
- Árvores de extensões: `registerTreeDataProvider` e `createTreeView` aparecem no Explorador com o nome de `contributes.views`, abrem e fecham, mostram descrição e dica, e o clique roda o comando do item. Extensões com `onView:` ativam ao abrir o editor. Print em `docs/imagens/arvore.png`.
- **Rattle: verificar o crate** compila e prova com o Bazel em segundo plano e põe os erros em Problemas e no editor. O leitor segue o formato real do compilador (`error: …` e `--> arquivo.rt:linha:coluna`), conferido com as saídas de teste do repositório do Rattle. Não testado de ponta a ponta: o Bazel do Rattle só roda no Linux.
- Renomear também renomeia arquivos: ao renomear `mod velho` em Rust, `velho.rs` vira `novo.rs` (testado com o rust-analyzer). A prévia mostra cada linha e cada arquivo com ☑; clique para desmarcar o que não quer aplicar.
- Símbolos no Rattle e no AnTT: digite `\to`, `\N`, `\equiv`, `\lambda`, `\forall` e outros 60 nomes; ao dar espaço ou pontuação eles viram `→`, `ℕ`, `≡`, `λ`, `∀`.
- Workflow de release: enviar uma tag `vX.Y.Z` testa, compila Windows e Linux e publica a versão com `SHA256SUMS.txt`.
- Suporte à linguagem Rattle: arquivos `.rt` (código com contratos) e `.antt` (especificações e provas em AnTT) ganham cores próprias, ícones, estrutura do arquivo, comentário com Ctrl+; e snippets (função com contrato, invariante `ghost`, modelo, `abbrev`, `data`, `record`). **Executar arquivo** compila e prova o crate com Bazel (pelo WSL no Windows), e o servidor `antt lsp` liga sozinho se estiver instalado. Exemplo em `docs/exemplos/rattle`. A compilação e as provas não foram testadas aqui: o Rattle só roda no Linux.
- Lâmpada na margem: quando o servidor de linguagem (ou uma extensão) tem uma correção ou refatoração para a linha do cursor, aparece uma lâmpada amarela (mais apagada se não houver correção). Clicar nela ou Ctrl+. abre a lista. Testado com o rust-analyzer.
- Renomear (F2) agora pergunta ao servidor o que pode ser renomeado, já sugere o nome atual e mostra uma prévia com cada linha alterada, antes e depois, para confirmar com Enter. `editor.rename.preview` desliga a prévia.
- Extensões podem oferecer ações de código (`registerCodeActionsProvider`) e renomear (`registerRenameProvider`), usados quando não há servidor de linguagem.
- Digitar em arquivos grandes ficou 21× mais rápido e desfazer 8× (o índice de linhas agora é atualizado só a partir do ponto editado). Medições em `docs/BENCHMARKS.md`, com `cargo run --release --example bench` e `OPEN_RUSTIDE_TIMING` para a abertura.
- Snippets: os das extensões e os seus (`Preferências: configurar snippets do usuário`) aparecem na conclusão, com campos (`$1`, `${1:texto}`, escolhas), variáveis de arquivo e a indentação da linha; Tab pula para o próximo campo e Esc encerra.
- Atalhos declarados por extensões passam a valer; os seus em `keybindings.json` continuam valendo por cima.
- Atualizações de extensões: ao abrir Extensões, as instaladas são comparadas com o registro e ganham o botão Atualizar (`extensions.autoCheckUpdates`).
- Loja de extensões: a busca em Extensões também procura no Open VSX (registro aberto, `extensions.registry.url`) e instala com um clique.
- Extensões podem dar definição (F12) e formatação quando não há servidor de linguagem, e publicar diagnósticos, que aparecem no editor e em Problemas junto com os do servidor.
- Extensões agora veem os documentos abertos e o editor ativo, podem editar texto, abrir e salvar arquivos, e dar itens de conclusão e hover, que aparecem junto com os do servidor de linguagem.
- Instalar extensões de um arquivo `.vsix` (botão + em Extensões ou pela paleta) e desinstalar pela página da extensão.
- Blame na linha do cursor: autor, quando e a mensagem do commit, em texto apagado no fim da linha. Edições ainda não salvas aparecem como sem commit. Liga e desliga em `git.blame.editorDecoration.enabled`.
- Stash (guardar, recuperar, aplicar e apagar) e merge de branches pela paleta, com opção de cancelar o merge.
- Extensões com código rodam de verdade: o `main` de cada extensão roda em Node.js num processo separado, com a parte da API mais usada (comandos, mensagens, barra de status, canais de saída, configurações, escolhas rápidas e caixas de texto, área de transferência). Os comandos delas entram na paleta. O que a API ainda não cobre aparece em Saída › Extensões, em vez de falhar calado. Por padrão só rodam as extensões instaladas no Open RustIDE (`extensions.runCode`). Precisa do Node.js instalado.
- Depurador verificado de ponta a ponta com um adaptador real (debugpy): para no breakpoint, mostra variáveis, pilha de chamadas e console. As variáveis agora aparecem todas no mesmo estilo `nome: valor`. Para cada linguagem é preciso ter o adaptador instalado (`debug.adapters`).

## Ciclo 1 — Fundação

- O projeto agora se chama **Open RustIDE** e tem logo própria da família Open World: colchetes de código com um cursor ciano.
- Temas padrão **Open World Escuro** e **Open World Claro**, com as cores, cantos e sombras da marca. Quem tinha escolhido os temas antigos passa para os novos automaticamente.
- Zero avisos do compilador: 29 trechos que deixariam de compilar numa versão futura do Rust foram corrigidos, e o código morto saiu.
- Testes de ponta a ponta do servidor de linguagem e da depuração: 6 testes novos com servidores roteirizados.
- Verificação automática em todo push, no Windows e no Linux.
- As configurações ficam em `Open RustIDE` (antes `Ferrite`) e as extensões do usuário em `~/.open-rustide/extensions`.