<p align="center"><img src="docs/banner.png" alt="Open RustIDE" width="100%"></p>

<p align="center"><img src="docs/imagens/logo.png" width="96" alt="Logo do Open RustIDE: um caranguejo com olhos ciano"></p>

<h1 align="center">Open RustIDE</h1>
<p align="center"><b>Editor de código nativo, feito em Rust.</b><br>Abre pastas, entende o seu código, depura e usa Git. Sem Electron, sem conta.</p>

<p align="center">
<a href="https://github.com/OpenWorld-lab/Open-RustIDE/releases/latest/download/open-rustide-windows-x64.exe"><img src="https://img.shields.io/github/v/release/OpenWorld-lab/Open-RustIDE?label=baixar%20para%20Windows&color=1d4ed8" alt="Baixar a versão mais nova para Windows"></a>
<a href="https://github.com/OpenWorld-lab/Open-RustIDE/actions/workflows/ci.yml"><img src="https://github.com/OpenWorld-lab/Open-RustIDE/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/licen%C3%A7a-MIT-blue" alt="Licença MIT"></a>
</p>

---

![O editor com o próprio código do Open RustIDE aberto](docs/imagens/open-rustide.png)

> **Em desenvolvimento.** Já dá para usar, e ainda falta bastante coisa. O que vem depois está no [roteiro](docs/ROADMAP.md).

## O que já funciona

- **A cara do VS Code:** as medidas e as cores de cada tela vêm do código oficial dele. As configurações e os atalhos abrem em uma janela por cima do editor, e o botão **Personalizar layout** esconde ou muda de lado as barras.
- **Editor:** vários cursores, seleção que cresce, comentar, ordenar e transformar linhas, snippets, buscar e substituir (mantendo maiúsculas), minimapa, dobra de código, quebra de linha e modo zen.
- **Projeto:** explorador de arquivos, abas que se arrastam e se fixam, editores lado a lado, comparar arquivos, abrir arquivo ou símbolo pelo nome (Ctrl+P e Ctrl+T), paleta de comandos e busca em todos os arquivos, com substituição.
- **Linguagens:** erros e avisos, sugestões, ir para a definição ou só espiar, referências, quem chama a função, renomear, formatar ao salvar, organizar importações, cores pelo sentido do código e **Run** ao lado de cada teste, pelo protocolo LSP. Basta ter instalado o servidor da linguagem, como o rust-analyzer.
- **Depuração:** breakpoints, parar em exceções, rodar até o cursor, pilha de chamadas, variáveis (também ao passar o mouse) e console, pelo protocolo DAP.
- **Painel de testes:** acha os testes de Rust, Python, Go e JavaScript, roda todos ou um só e mostra a falha na própria linha. Dá para depurar um teste (Rust e Python) ou pedir para a IA corrigir. [Como usar](docs/TESTES.md).
- **Tarefas:** rodam no terminal, e os erros que elas mostram vão para Problemas.
- **Git:** ver, preparar e descartar mudanças, commit, amend, branches, rebase, tags, clonar, pull e push, comparação lado a lado e histórico.
- **Conflitos em três painéis:** a sua versão, a que chega e o resultado. Escolha um lado, os dois ou escreva o seu, e conclua com um clique. [Como usar](docs/CONFLITOS.md).
- **Terminal integrado,** que se divide em painéis, com busca e escolha do programa. Ctrl+clique abre endereços e `arquivo:linha`.
- **Pastas do WSL, no Windows:** abra um projeto que fica no Linux do WSL. O terminal, as tarefas, o Git, as linguagens e a depuração rodam lá dentro. As extensões, o Claude Code e o Codex continuam no Windows. [Como usar](docs/WSL.md).
- **Pastas de outro computador, por SSH:** edite aqui um projeto que fica em um servidor. O terminal, o Git, os testes, as linguagens e a depuração rodam lá. O editor guarda uma cópia dos arquivos neste computador e mantém os dois lados iguais, sem sobrescrever o que mudou nos dois. [Como usar](docs/SSH.md).
- **Projetos em contêineres,** com o Docker: a pasta abre em um contêiner, pelo `devcontainer.json` do projeto ou por uma imagem que você escolhe. O terminal, as tarefas, os testes e as linguagens rodam lá dentro. As ferramentas pedidas em `features` são instaladas nele, e você acrescenta outras por uma lista: Node.js, Python, GitHub CLI e mais. O editor mostra o que vai rodar antes de começar. [Como usar](docs/CONTEINERES.md).
- **Sincronizar entre computadores:** configurações, atalhos, snippets, perfis e extensões ficam iguais em todos, por uma pasta da nuvem (OneDrive, Google Drive, Dropbox) ou um repositório privado do Git seu. Sem conta nova. Se a mesma opção mudar nos dois, você escolhe. [Como usar](docs/SINCRONIZACAO.md).
- **Extensões:** busca e instala do [Open VSX](https://open-vsx.org), com logo, nota, downloads e a página de cada uma. Elas se atualizam sozinhas. Temas, linguagens e boa parte da API do VS Code já funcionam. O código delas roda em Node.js, num processo separado; sem o Node, o resto do editor funciona igual.
- **Chat com IA, com o provedor que você escolher:** abre no botão **IA**, no alto da janela. Usa o Claude Code ou o Codex que você já tem instalado, ou a sua chave do OpenRouter, Claude, GPT, Gemini, Grok, DeepSeek e outros, ou modelos no seu computador (Open-LLMs, Ollama, LM Studio). A IA mostra cada mudança antes de fazer, e você permite ou recusa. Aceita imagens, e **Desfazer** volta os arquivos que uma resposta editou. O código e as mensagens vão para o provedor escolhido. [Como usar](docs/IA.md).
- **Editar com IA no próprio código:** Ctrl+I, diga o que mudar, veja a diferença e aceite.
- **Sugestões de código com IA:** Alt+\\ pede, Tab aceita. Também escreve a mensagem do commit.
- **Rattle:** suporte nativo à linguagem verificada Rattle (`.rt`) e às provas em AnTT (`.antt`), com verificação pelo Bazel. Veja o [exemplo](docs/exemplos/rattle).
- **Rattle para as IAs:** um servidor MCP embutido. Claude Code, Codex e outros assistentes leem os contratos, conferem as provas e consultam a documentação oficial do Rattle. Para compilar e provar, precisa do Bazel e do Rattle instalados no Linux ou no WSL. [Como ligar](docs/MCP.md).
- **Do seu jeito:** `settings.json`, `keybindings.json`, `launch.json` e `tasks.json`, perfis, e interface em português ou inglês. Os temas do VS Code vêm junto (**Dark 2026**, **Light 2026** e **Modern**), e os temas **Open World** continuam na lista.

## Telas

![O chat pedindo permissão para mudar um arquivo, ao lado do código](docs/imagens/chat.png)

![Um arquivo Rust com Run ao lado da função principal e de cada teste](docs/imagens/rodar.png)

![O painel de testes, com a falha mostrada na linha do código](docs/imagens/testes.png)

![Um conflito do Git em três painéis: a versão atual, a que chega e o resultado](docs/imagens/conflitos.png)

![Um projeto do WSL aberto, com os testes rodando no terminal do Linux](docs/imagens/wsl.png)

![Um projeto de outro computador aberto por SSH, com os testes rodando no terminal de lá](docs/imagens/ssh.png)

![Um projeto aberto em um contêiner, com os testes rodando no terminal de lá](docs/imagens/conteiner.png)

![A tela para ligar a sincronização, com as pastas da nuvem e o repositório Git](docs/imagens/sincronizar.png)

![A página de provedores de IA, com a logo de cada serviço](docs/imagens/provedores.png)

| Extensões | Configurações |
| --- | --- |
| ![Página de uma extensão, com logo, nota e descrição](docs/imagens/loja.png) | ![Configurações em uma janela sobre o editor](docs/imagens/configuracoes.png) |

| Paleta de comandos | Atalhos de teclado |
| --- | --- |
| ![A paleta de comandos aberta sobre o editor](docs/imagens/paleta.png) | ![Os atalhos em uma janela sobre o editor](docs/imagens/atalhos.png) |

| Tema claro | Boas-vindas |
| --- | --- |
| ![O editor no tema claro](docs/imagens/claro.png) | ![Tela de boas-vindas](docs/imagens/boas-vindas.png) |

## Instalar

| Sistema | Arquivo |
| --- | --- |
| **Windows 10 e 11** (64 bits) | [**Baixar o .exe**](https://github.com/OpenWorld-lab/Open-RustIDE/releases/latest/download/open-rustide-windows-x64.exe) |
| **Linux** (64 bits) | [Baixar para Linux](https://github.com/OpenWorld-lab/Open-RustIDE/releases/latest/download/open-rustide-linux-x64) |
| **macOS** (Apple Silicon e Intel) | `open-rustide-macos.app.zip`, na [página da versão](https://github.com/OpenWorld-lab/Open-RustIDE/releases/latest) |

- **Windows:** é só abrir. Os arquivos ainda não são assinados, então o Windows pode avisar "editor desconhecido": clique em **Mais informações** e **Executar assim mesmo**. Para pôr no menu Iniciar, aperte Ctrl+Shift+P e escolha **Open RustIDE: instalar neste computador**. Não pede administrador.
- **Linux:** rode `chmod +x` no arquivo antes de abrir.
- **macOS:** descompacte e abra o app. Se ele for bloqueado, libere em **Ajustes do Sistema › Privacidade e Segurança**. O arquivo do macOS entra na página um pouco depois dos outros.

**Você baixa uma vez só.** Cada mudança publicada aqui vira uma versão nova, e o app se atualiza sozinho: confere ao abrir e a cada minuto, baixa em segundo plano, confere o arquivo (SHA-256) e usa a versão nova na próxima vez que abrir. Se preferir decidir, desligue `update.auto` nas configurações.

## Compilar

Precisa do Rust 1.88 ou mais novo. No Linux, instale antes `libgtk-3-dev`, `libdbus-1-dev`, `libwebkit2gtk-4.1-dev`, `libxkbcommon-dev` e `libwayland-dev`.

```bash
cargo run --release        # abre o editor
cargo test --workspace     # roda os testes
```

## Como é feito

Um workspace Rust em que só o crate da raiz conhece a interface, feita com [egui](https://github.com/emilk/egui). O resto se testa sozinho:

| Parte | Cuida de |
| --- | --- |
| `open-rustide` (raiz) | a interface |
| `rustide-text` | texto, cursores, busca e diferenças |
| `rustide-config` | configurações e atalhos |
| `rustide-files` | árvore de arquivos e busca no projeto |
| `rustide-syntax` | cores do código |
| `rustide-rpc`, `rustide-lsp` e `rustide-dap` | conversa com servidores de linguagem e depuradores |
| `rustide-testing` | achar, rodar e ler os testes de um projeto |
| `rustide-git` | Git |
| `rustide-terminal` | terminal |
| `rustide-ai` | conversa com o Claude Code, o Codex e os serviços de IA |
| `rustide-rattle` | crates Rattle e o servidor MCP para as IAs |
| `rustide-extensions` | temas, manifestos e instalação de extensões |
| `rustide-remote` | a cópia das pastas de outro computador, igual dos dois lados |
| `rustide-container` | ler o `devcontainer.json` e preparar o contêiner de uma pasta |
| `rustide-sync` | deixar iguais as configurações de vários computadores |
| `rustide-update` | atualização do app |
| `rustide-protocol-tests` | servidores de teste dos protocolos |
| `extension-host/` | o processo em Node.js que roda o código das extensões |

## Documentação

- [IA no editor](docs/IA.md): chat, provedores e chaves, sugestões, permissões e o que é enviado
- [Painel de testes](docs/TESTES.md): atalhos, linguagens e limites
- [Conflitos do Git](docs/CONFLITOS.md): os três painéis, passo a passo
- [Pastas do WSL](docs/WSL.md): como preparar o Linux, o que roda nele e o que foi testado
- [Pastas por SSH](docs/SSH.md): como abrir, como a cópia funciona, o que roda lá e o que foi testado
- [Contêineres](docs/CONTEINERES.md): como abrir, o que é lido do `devcontainer.json` e o que foi testado
- [Sincronizar entre computadores](docs/SINCRONIZACAO.md): como ligar, o que vai, o que fica e o que foi testado
- [Rattle para as IAs](docs/MCP.md): o servidor MCP, como ligar e o que cada resposta quer dizer
- [Decisões](docs/DECISOES.md): por que cada coisa é assim
- [Roteiro](docs/ROADMAP.md): o que está feito e o que falta
- [Medições](docs/BENCHMARKS.md): desempenho, com o método
- [Novidades](CHANGELOG.md): o que mudou em cada versão

## Licença

Código aberto, sob a licença **MIT** ([LICENSE](LICENSE)). Os créditos dos ícones estão em [assets/icons/LICENSES.md](assets/icons/LICENSES.md). As logos dos serviços de IA são marcas dos seus donos e aparecem só para identificar cada um; o projeto não tem ligação com essas empresas. A documentação do Rattle que vai junto é da Anthropic, sob a licença Apache 2.0 ([origem](crates/rattle/docs/README.md)).

Parte do **Open World — your universe, open source**. A identidade visual vem do [Open Build](https://github.com/OpenWorld-lab/Open-Build).
