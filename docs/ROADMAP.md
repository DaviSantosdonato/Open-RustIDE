# Roteiro

O trabalho anda em ciclos curtos: inspecionar, entender, achar o problema, planejar, implementar, testar, revisar e otimizar. Cada ciclo termina com tudo compilando, testado e no `main`.

## Ciclo 1 — Fundação (feito)

- Zero avisos do compilador e do clippy (29 conversões que virariam erro no Rust corrigidas).
- Nome Open RustIDE em todo o código, pasta de dados e comandos.
- Identidade Open World: logo própria, temas Open World Escuro e Claro, cantos e sombras da marca.
- Testes de ponta a ponta do LSP e do DAP com servidores roteirizados em Rust.
- CI no Windows e no Linux com formatação, clippy, testes e build de release.

## Ciclo 2 — Pronto para o padrão Open World

- Interface em português do Brasil (menus, comandos, mensagens, configurações).
- Tela de licenças com o crédito de cada dependência.
- `--self-test` (abre, carrega um projeto, fecha) e prints em 1360 px e 900 px.
- Publicação automática: feita. Cada push no `main` que passa nos testes vira uma versão, no GitHub (`.github/workflows/release.yml`) e no GitLab (`.gitlab-ci.yml`; ainda não rodou lá).
- Assinar o executável, para o Windows não avisar de editor desconhecido.
- Instalador e atualização: feitos (`--install`, `--uninstall`, o app se atualiza sozinho, com SHA-256 conferido). Falta testar o atalho e a entrada em Aplicativos instalados numa máquina limpa.
- Ícone embutido no `.exe`: feito.

## Ciclo 3 — Desempenho medido

- Feito: benchmarks reproduzíveis (`examples/bench.rs`, `OPEN_RUSTIDE_TIMING`) e resultados em `docs/BENCHMARKS.md`. A medição achou e corrigiu a digitação lenta em arquivos grandes.
- Falta medir: busca no projeto inteiro em disco e tempo de abertura a frio (após reiniciar).
- Comparação com outros editores na mesma máquina e nas mesmas condições, com o método publicado. Nenhuma afirmação de "mais rápido" sem esse número.
- Árvore de pedaços para tirar o custo linear de desfazer (≈ 120 µs em 10 MB) e o pico da compactação (16 ms).
- Primeiro quadro: medido por dentro. O Git saiu do caminho; sem pasta, quase todo o tempo que resta (≈ 400 de 440 ms) é a criação da janela e o driver de vídeo. Baixar disso exige trocar a camada de janela.

## Ciclo 4 — Edição profissional

- Quebra de linha e dobra de código: feitas. Falta usar as faixas de dobra do servidor de linguagem e guardar as dobras entre sessões.
- Editor de diferenças lado a lado, snippets com campos espelhados, ações de código, dicas no código, tokens semânticos, CodeLens, símbolos do projeto e conflitos do Git: feitos.
- Falta: transformações dentro de snippets.

## Ciclo 5 — Sintaxe e extensões

- Gramáticas TextMate das extensões instaladas: feitas. Falta tree-sitter.
- Grupos de editores nos dois sentidos, terminais divididos e perfis: feitos.
- Menus `editor/title`, símbolos do projeto, tokens semânticos, ícones na margem e segredos no cofre do sistema: feitos. A gravação dos segredos no cofre de verdade só foi testada em memória. A ativação da extensão de Markdown do VS Code não foi confirmada.
- Pastas do WSL: feitas ([como usar](WSL.md)). Falta rodar as extensões, o Claude Code e o Codex dentro do Linux.
- Pastas de outro computador, por SSH: feitas ([como usar](SSH.md)). Falta testar com macOS do outro lado, em conexões lentas e com código em duas etapas.
- Projetos em contêineres: feitos ([como usar](CONTEINERES.md)). As `features` também. Falta testar com Podman, no Linux, no macOS e com depuração.
- Sincronizar entre computadores, por uma pasta ou um repositório Git da pessoa: feito ([como usar](SINCRONIZACAO.md)). Falta testar com dois computadores, com OneDrive, Google Drive e Dropbox, com um repositório privado no GitHub e no macOS. Fora do plano: um servidor próprio.

## IA

- Feito: chat com o Claude Code e o Codex instalados ou com a chave de outros serviços, permissões com a diferença à vista, desfazer por resposta, imagens, edição no código (Ctrl+I), histórico, sugestões de código e mensagem do commit ([como usar](IA.md)).
- Falta: testar os serviços com chave de verdade; servidores MCP nesses serviços (no Claude Code e no Codex já funcionam).
- Falta: sugestões pelo Codex.
- Falta testar com os programas de verdade: mudanças de arquivo pelo Codex, e tudo no Linux e no macOS.

## Extensões — próximos passos

O código das extensões já roda em Node.js, num processo separado (`extension-host/host.js`). Cobertos hoje: comandos, menus, mensagens, barra de status, saída, configurações, escolhas rápidas, árvores, painéis web, decorações, provedores de linguagem, controle de versão, segredos e edições do projeto (criar, apagar e renomear arquivos). Falta:

- Painéis web: `registerWebviewViewProvider` (na barra lateral) e o Linux (WebKitGTK). `createWebviewPanel` no Windows e no macOS e as árvores próprias: feitos.
- `onWillSaveTextDocument`: o editor salva sem esperar pelas extensões.
- Notebooks, testes de extensões (`tests`), comentários e autenticação.
- Rattle: testar a verificação (Bazel) e o servidor MCP com o compilador de verdade, num Linux. (Servidor MCP para as IAs: feito, ver `docs/MCP.md`.) (Erros em Problemas: feito.) (Digitar símbolos com `\to`, `\N`, `\lambda`: feito.)

## Interface e plataformas

- Assinar os executáveis (Windows e macOS) ficou de fora por decisão; o `.app` sai com assinatura local (ad hoc), então o macOS pede para abrir pelo menu "Abrir" na primeira vez.
- Painéis web no Wayland: hoje só no X11 (no Wayland aparece um aviso).
