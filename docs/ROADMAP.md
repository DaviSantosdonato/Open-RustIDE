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
- Publicação automática: feita. Cada push no `main` que passa nos testes vira uma versão (`.github/workflows/release.yml`).
- Assinar o executável, para o Windows não avisar de editor desconhecido.
- Instalador e atualização: feitos (`--install`, `--uninstall`, o app se atualiza sozinho, com SHA-256 conferido). Falta testar o atalho e a entrada em Aplicativos instalados numa máquina limpa.
- Ícone embutido no `.exe`: feito.

## Ciclo 3 — Desempenho medido

- Feito: benchmarks reproduzíveis (`examples/bench.rs`, `OPEN_RUSTIDE_TIMING`) e resultados em `docs/BENCHMARKS.md`. A medição achou e corrigiu a digitação lenta em arquivos grandes.
- Falta medir: busca no projeto inteiro em disco e tempo de abertura a frio (após reiniciar).
- Comparação com outros editores na mesma máquina e nas mesmas condições, com o método publicado. Nenhuma afirmação de "mais rápido" sem esse número.
- Árvore de pedaços para tirar o custo linear de desfazer (≈ 120 µs em 10 MB) e o pico da compactação (16 ms).
- Reduzir o primeiro quadro (≈ 290 ms, atlas de fontes).

## Ciclo 4 — Edição profissional

- Quebra de linha e dobra de código: feitas. Falta usar as faixas de dobra do servidor de linguagem e guardar as dobras entre sessões.
- Editor de diferenças lado a lado.
- Snippets, ações de código, inlay hints, tokens semânticos.

## Ciclo 5 — Sintaxe e extensões

- Gramáticas TextMate das extensões instaladas: feitas. Falta tree-sitter.
- Grupos de editores nos dois sentidos, terminais divididos e perfis: feitos.
- Falta na API de extensões: menus `editor/title`, símbolos do projeto, tokens semânticos na tela, ícones na margem, segredos guardados em disco (hoje só na memória). A ativação da extensão de Markdown do VS Code não foi confirmada.
- Fora do plano por enquanto: desenvolvimento remoto (SSH, contêiner, WSL) e sincronizar configurações por um servidor.

## IA

- Feito: chat com o Claude Code e o Codex instalados ou com a chave de outros serviços, permissões com a diferença à vista, desfazer por resposta, imagens, edição no código (Ctrl+I), histórico, sugestões de código e mensagem do commit ([como usar](IA.md)).
- Falta: testar os serviços com chave de verdade; servidores MCP nesses serviços (no Claude Code e no Codex já funcionam).
- Falta: imagens no chat, mudar um trecho dentro do próprio editor, desfazer de uma vez tudo que uma resposta mudou, sugestões pelo Codex e cores nos blocos de código do chat.
- Falta testar com os programas de verdade: mudanças de arquivo pelo Codex, e tudo no Linux e no macOS.

## Extensões — próximos passos

O código das extensões já roda em Node.js, num processo separado (`extension-host/host.js`). A API coberta hoje: comandos, mensagens, barra de status, canais de saída, configurações, escolhas rápidas, caixa de texto e área de transferência. Falta:

- Painéis web: `registerWebviewViewProvider` (na barra lateral) e o Linux (WebKitGTK). `createWebviewPanel` no Windows e no macOS e as árvores próprias: feitos.
- Mais provedores vindos de extensões: símbolos e lentes de código (conclusão, hover, definição, formatação, diagnósticos, ações de código e renomear já funcionam).
- Rattle: testar a verificação (Bazel) e o servidor MCP com o compilador de verdade, num Linux. (Servidor MCP para as IAs: feito, ver `docs/MCP.md`.) (Erros em Problemas: feito.) (Digitar símbolos com `\to`, `\N`, `\lambda`: feito.)
- Criar e apagar arquivos vindos de um `WorkspaceEdit` (renomear arquivos e marcar/desmarcar na prévia: feitos).
- Controle de versão vindo de extensões (`scm.createSourceControl`).
- Snippets: campos espelhados (o mesmo `$1` em dois lugares muda junto) e transformações.
- Atualizar extensões sozinho, sem clicar (hoje avisa e atualiza com um clique).

## Interface e plataformas

- Assinar os executáveis (Windows e macOS) ficou de fora por decisão; o `.app` sai com assinatura local (ad hoc), então o macOS pede para abrir pelo menu "Abrir" na primeira vez.
- Painéis web no Wayland: hoje só no X11 (no Wayland aparece um aviso).
