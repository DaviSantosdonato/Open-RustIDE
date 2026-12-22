# Decisões de engenharia

Por que o Open RustIDE é feito do jeito que é. Antes de propor mudar algo daqui, leia o motivo.

## Princípios

- **Tudo em Rust.** O app, as ferramentas, os testes e o CI. Nada de Node, Python ou scripts de outra linguagem.
- **A interface nunca espera um processo.** Servidores de linguagem, adaptadores de depuração, git e terminal rodam em threads próprias e mandam eventos por canal; a interface só lê o que já chegou.
- **Só o crate raiz conhece a interface.** Texto, configuração, arquivos, protocolos, git, terminal, extensões e sintaxe são crates sem dependência de UI, testáveis sozinhos.
- **Compatível com os formatos que o desenvolvedor já usa:** `settings.json` e `keybindings.json` (JSONC com camadas de usuário e de projeto), temas de cor TextMate, `launch.json` e `tasks.json`, manifestos de extensão. Assim dá para trazer a configuração de outro editor sem reescrever nada.
- **Um cliente LSP e um cliente DAP nativos**, usados por qualquer linguagem, em vez de um cliente por extensão.
- **Nada finge funcionar.** Recurso que ainda não existe aparece como "ainda não disponível", nunca como botão que não faz nada.

## Valores padrão

Escolhidos para que quem vem de outro editor se sinta em casa desde o primeiro minuto.

| Configuração | Padrão |
| --- | --- |
| Fonte do editor | Consolas, Courier New, monospace (Windows); Menlo (macOS); Droid Sans Mono (Linux) |
| Tamanho da fonte | 14 (12 no macOS) |
| Altura da linha | 1,35 × fonte (1,5 no macOS); valores abaixo de 8 são multiplicadores |
| Indentação | 4 espaços, detecção automática ligada, espaços sobrando removidos |
| Cursor | pisca a cada 500 ms |
| Sugestões | 10 ms de espera; hover em 300 ms |
| Rolagem | sensibilidade 1, rápida (Alt) 5 |
| Linha muito longa | para de desenhar depois de 10 000 caracteres |
| Salvar automático | desligado; quando ligado, 1 s |
| Busca em arquivos | até 20 000 resultados |
| Terminal | 1 000 linhas de histórico |
| Git | `git status -z -uall` com `GIT_OPTIONAL_LOCKS=0` (não trava o repositório de outros programas) |
| Medidas da janela | título 40 px, barra de ícones 52 px, abas 38 px, linhas de lista 24 px, barra de status 26 px |

## Visual

Segue o [Open-Build](https://github.com/OpenWorld-lab/Open-Build): temas padrão **Open World Escuro** e **Open World Claro** (mais o **Open World Meia-noite**, em preto puro) com as cores de `brand/tokens.json`, cantos de 16/14/10/8 px, sombras da marca e fonte Segoe UI na interface. As cores de sintaxe também saem da paleta da marca. A logo (colchetes de código com um cursor ciano) é desenhada por código a partir de uma geometria só (`src/brand.rs`), então o ícone da janela, a barra de título e os arquivos exportados (`open-rustide --export-icon pasta`) são sempre idênticos.

## Onde fazemos diferente de propósito

- **Linhas da tela:** dobra e quebra de linha passam por um único mapa entre linhas do arquivo e linhas da tela (`src/workbench/view_map.rs`). Desenho, cliques, cursor, minimapa e rolagem usam o mesmo mapa. Sem dobra nem quebra, ele não guarda nada e não custa nada.
- **Dobra pela indentação:** funciona em qualquer linguagem sem servidor. As faixas do servidor (`foldingRange`) podem entrar depois, no mesmo mapa.
- **Barra de título:** a do app só é padrão no Windows, onde foi testada. No macOS é sempre a do sistema.
- **Buffer de texto:** piece table com índice de quebras de linha por buffer. As peças ficam num vetor, com o índice de início de linhas refeito sob demanda e compactação acima de 8 192 peças. É simples e rápido para arquivos comuns; a troca por uma árvore balanceada está no roteiro e só entra com benchmark mostrando o ganho.
- **Destaque de sintaxe:** analisadores incrementais próprios que emitem escopos TextMate, então qualquer tema TextMate colore o código. Quando uma extensão instalada traz a gramática TextMate da linguagem, ela é usada no lugar; é lida de onde está, nunca copiada para o nosso pacote.
- **Observador de arquivos:** compara datas de modificação a cada 1,5 s. Simples e igual em todo sistema; um observador nativo entra se as medições pedirem.
- **O que uma extensão apaga** vai para a pasta `trash` dos dados do editor, para dar para recuperar. Perfis apagados também.
- **Perfis:** uma pasta por perfil em `User/profiles`, com os mesmos arquivos do perfil padrão. O arquivo exportado segue o formato `.code-profile`.
- **Extensões:** manifestos, temas e configurações de linguagem são lidos em Rust. O código das extensões roda em Node.js, num processo separado, porque a API delas é JavaScript; escrever um motor JS próprio não valeria o custo. O núcleo continua em Rust, e sem Node o editor funciona igual, só sem essas extensões. Por segurança, só rodam por padrão as extensões instaladas no Open RustIDE (`extensions.runCode`).

## Testes

- Cada crate testa a própria lógica (`cargo test --workspace`).
- `rustide-protocol-tests` tem um servidor de linguagem e um adaptador de depuração roteirizados, escritos em Rust, que falam o protocolo de verdade pelo stdio. Os testes usam os clientes reais contra eles: abertura, fila antes do `initialize`, diagnósticos, hover, completar, definição, referências, formatar, renomear, símbolos, pedidos vindos do servidor, a sequência de início da depuração, parada em breakpoint, pilha, escopos, variáveis, avaliar, continuar até o fim e erro ao iniciar.
- O CI (Windows e Linux) exige `cargo fmt`, `clippy` sem avisos, todos os testes e o build de release.