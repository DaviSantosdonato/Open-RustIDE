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
| Medidas da janela | título 35 px, barra de ícones 44 px, abas 32 px, linhas de lista 22 px, barra de status 28 px |

## Visual

Segue o visual do VS Code, medido no [código oficial](https://github.com/microsoft/vscode): alturas, espaços, cantos (8/6/4 px) e cores, que vêm das mesmas chaves de tema. O padrão é o tema **Dark 2026**; os temas da Open World (**Escuro**, **Claro** e **Meia-noite**) continuam na lista. Os temas do VS Code são MIT, os ícones da interface são os Codicons (CC BY 4.0) e os de arquivo são os do Seti (MIT); os créditos estão em `assets/icons/LICENSES.md` e `crates/extensions/themes/LICENSE.md`. O desenho é todo nosso, em Rust, e nada usa a marca da Microsoft: a logo (um caranguejo com olhos ciano) é desenhada por código a partir de uma geometria só (`src/brand.rs` e `src/brand_crab.rs`), então o ícone da janela, o do executável, a barra de título e os arquivos exportados (`open-rustide --export-icon pasta`) são sempre idênticos.

Logos e READMEs de extensões são baixados do registro em segundo plano, só quando aparecem na tela. Só entram endereços `https`, com limite de tamanho.

## Onde fazemos diferente de propósito

- **Linhas da tela:** dobra e quebra de linha passam por um único mapa entre linhas do arquivo e linhas da tela (`src/workbench/view_map.rs`). Desenho, cliques, cursor, minimapa e rolagem usam o mesmo mapa. Sem dobra nem quebra, ele não guarda nada e não custa nada.
- **Dobra pela indentação:** funciona em qualquer linguagem sem servidor. As faixas do servidor (`foldingRange`) podem entrar depois, no mesmo mapa.
- **Barra de título:** a do app só é padrão no Windows, onde foi testada. No macOS é sempre a do sistema.
- **Buffer de texto:** piece table com índice de quebras de linha por buffer. As peças ficam num vetor, com o índice de início de linhas refeito sob demanda e compactação acima de 8 192 peças. É simples e rápido para arquivos comuns; a troca por uma árvore balanceada está no roteiro e só entra com benchmark mostrando o ganho.
- **Destaque de sintaxe:** analisadores incrementais próprios que emitem escopos TextMate, então qualquer tema TextMate colore o código. Quando uma extensão instalada traz a gramática TextMate da linguagem, ela é usada no lugar; é lida de onde está, nunca copiada para o nosso pacote.
- **Observador de arquivos:** compara datas de modificação a cada 1,5 s. Simples e igual em todo sistema; um observador nativo entra se as medições pedirem.
- **Procurar atualização a cada minuto:** o app pergunta à página da última versão, que só devolve o número dela. A API do GitHub aceita só 60 consultas por hora por endereço de internet, então não é usada: o SHA-256 vem do `SHA256SUMS.txt` da versão. Uma versão que não deu para usar espera 10 minutos antes de outra tentativa.
- **WSL sem servidor no Linux:** os arquivos são lidos pelo endereço de rede que o Windows já oferece, e só os programas do projeto rodam lá, pelo `wsl.exe`. Os caminhos são traduzidos em um lugar só (`crates/rpc/src/wsl.rs`), nas mensagens que vão e voltam. Assim não há nada para instalar no Linux. O custo é a leitura mais lenta: o observador passa a cada 4 s e pula `target` e `node_modules`.
- **SSH com o programa do sistema e uma cópia local:** quem conecta é o `ssh` da pessoa, então chaves, agente, `~/.ssh/config` e saltos entre computadores valem como no terminal, e não há nada para instalar do outro lado. Os arquivos ficam em uma cópia, para o editor responder na hora e continuar sem conexão. O custo é o espaço e o limite de tamanho do projeto. A cada passada, os dois lados são comparados com o último estado igual: só vai ou vem o que mudou de um lado, e o que mudou nos dois espera a pessoa. Um arquivo que sumiu daqui sem ela pedir é copiado de novo, e não apagado lá.
- **Senhas do SSH** ficam só na memória. O `ssh` pergunta por um segundo processo do próprio editor, que passa a pergunta para a janela por uma conexão local, com uma chave sorteada cada vez que o app abre.
- **Contêineres pelo `docker` do sistema:** o editor lê o `devcontainer.json` e chama o programa da pessoa, sem instalar nada no contêiner. A pasta é a mesma dos dois lados, e só os caminhos são traduzidos. Um contêiner já rodando usa a mesma cópia do SSH, com `docker exec` no lugar do `ssh`. Como a configuração vem do projeto e roda comandos, ela é mostrada e confirmada antes, e de novo se mudar. `initializeCommand`, que rodaria fora do contêiner, não é executado. O editor só apaga contêineres com a etiqueta dele ou o projeto Compose da própria pasta.
- **`features` feitas em Rust, sem o programa oficial em Node.js:** o editor baixa cada ferramenta, confere o SHA-256 e faz mais uma imagem por cima da do projeto, com o `docker build` da pessoa. O que elas mudam no contêiner fica em uma etiqueta da imagem, para não baixar de novo. Só arquivos e pastas saem do pacote, e uma ferramenta do projeto não pode vir de fora de `.devcontainer`. O acesso que elas pedem só aparece depois de baixar, então a pergunta vem nessa hora, antes de rodar qualquer instalador.
- **Git no computador, e não no contêiner:** é onde estão a conta e as chaves da pessoa, e o contêiner não precisa delas.
- **Sincronizar sem servidor:** o ponto de encontro é um lugar da pessoa, então não há conta para criar nem dados dela conosco. É um arquivo só, porque serviços de nuvem copiam arquivos em qualquer ordem e um que ainda não chegou pareceria apagado. Cada computador guarda o último estado igual e compara os dois lados com ele, opção por opção. O arquivo diz qual envio de cada computador já está nele: se dois gravam juntos e o serviço fica com um, o outro percebe e envia de novo. No Git, a branch é própria e nunca se força o envio.
- **O que não é sincronizado** é o que roda programas ou é segredo: caminhos, servidores de linguagem, adaptadores de depuração e opções com nome de senha.
- **O que uma extensão apaga** vai para a pasta `trash` dos dados do editor, para dar para recuperar. Perfis apagados também.
- **Perfis:** uma pasta por perfil em `User/profiles`, com os mesmos arquivos do perfil padrão. O arquivo exportado segue o formato `.code-profile`.
- **Extensões:** manifestos, temas e configurações de linguagem são lidos em Rust. O código das extensões roda em Node.js, num processo separado, porque a API delas é JavaScript; escrever um motor JS próprio não valeria o custo. O núcleo continua em Rust, e sem Node o editor funciona igual, só sem essas extensões. Por segurança, só rodam por padrão as extensões instaladas no Open RustIDE (`extensions.runCode`).
- **Rattle para as IAs:** o servidor MCP é um modo do próprio executável, para não haver outro programa para instalar e para ele se atualizar junto. A documentação do Rattle vai dentro, em cópias sem mudanças, para a IA consultar em vez de adivinhar. Nomes vindos do projeto só entram na linha de comando se tiverem caracteres simples, porque o `wsl` passa por um shell.
- **IA pelos programas instalados:** o chat fala com o Claude Code (`stream-json`) e o Codex (`app-server`) da pessoa, quando ela os tem. As permissões e configurações de cada um continuam valendo, e não há conta nova. `crates/ai` traduz os dois protocolos para os mesmos eventos e não conhece a interface.
- **IA com a chave da pessoa:** quem não usa esses programas escolhe um serviço. Quase todos falam o formato de chat da OpenAI; a Anthropic usa o dela. Aí as ferramentas (ler, buscar, editar, rodar comando) são nossas, em `crates/ai/src/tools.rs`, com as mesmas permissões. A chave fica no cofre do sistema (crate `keyring`), nunca em `settings.json`, e só sai por https ou para o próprio computador.
- **Sugestões num processo à parte:** sem ferramentas, sem as configurações do projeto e fora da pasta dele. O padrão é só quando a pessoa pede, porque cada sugestão gasta o limite da conta e envia código.
- **O que uma pasta não decide:** o caminho dos programas de IA e o envio automático de código só são lidos das configurações do usuário.

## Conflitos do Git

- **O resultado dos três painéis é o próprio arquivo aberto,** com as marcas do Git até cada conflito ser resolvido. Assim salvar, desfazer e o servidor de linguagem funcionam como sempre, e um merge deixado no meio continua marcado no disco.
- **Os painéis de cima mostram as versões que o Git guarda** (`git show :2:` e `:3:`). Se elas não baterem com o arquivo, valem as que estão entre as marcas.

## Extensões

- **Os comandos ao lado do código (CodeLens) ficam no fim da linha,** e não numa linha a mais acima dela: as linhas do texto não mudam de lugar quando eles chegam.
- **Segredos de extensões** ficam no cofre de senhas do sistema, separados por extensão. Se o cofre falhar, valem só enquanto o editor está aberto; nunca vão para um arquivo.
- **Extensões se atualizam sozinhas,** só as que foram instaladas pelo Open RustIDE. O processo delas reinicia uma vez, no fim.

## Testes

- **O painel de testes lê o código em vez de perguntar aos programas:** a lista aparece na hora, sem compilar nem rodar nada do projeto ao abrir uma pasta. O preço é não ver testes criados por macros.
- **Os resultados vêm da saída normal de cada programa** (`cargo`, pytest, unittest) ou do relatório dele (Go, Vitest, Jest e Node). `cargo test -p rustide-testing` roda projetos pequenos de verdade; o CI tem Go, Python e Node. Vitest e Jest: `RUSTIDE_JS=<pasta> cargo test -p rustide-testing -- --ignored vitest`.
- Cada crate testa a própria lógica (`cargo test --workspace`).
- O mesmo crate tem um assistente roteirizado que fala os protocolos do Claude Code e do Codex. Com os programas de verdade: `cargo test -p rustide-protocol-tests --test assistant -- --ignored` (usa a sua conta).
- `rustide-protocol-tests` tem um servidor de linguagem e um adaptador de depuração roteirizados, escritos em Rust, que falam o protocolo de verdade pelo stdio. Os testes usam os clientes reais contra eles: abertura, fila antes do `initialize`, diagnósticos, hover, completar, definição, referências, formatar, renomear, símbolos, pedidos vindos do servidor, a sequência de início da depuração, parada em breakpoint, pilha, escopos, variáveis, avaliar, continuar até o fim e erro ao iniciar.
- O CI (Windows e Linux) exige `cargo fmt`, `clippy` sem avisos, todos os testes e o build de release.