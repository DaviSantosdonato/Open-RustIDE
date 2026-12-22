<p align="center"><img src="docs/banner.png" alt="Open RustIDE" width="100%"></p>

<p align="center"><img src="docs/imagens/logo.png" width="96" alt="Logo do Open RustIDE: um caranguejo com olhos ciano"></p>

<h1 align="center">Open RustIDE</h1>
<p align="center"><b>Editor de código nativo, feito em Rust.</b><br>Abre pastas, entende o seu código, depura e usa Git. Sem Electron, sem conta.</p>

<p align="center">
<a href="https://github.com/OpenWorld-lab/Open-RustIDE/releases/tag/v0.3.0"><img src="https://img.shields.io/badge/baixar-v0.3.0-1d4ed8" alt="Baixar a versão 0.3.0"></a>
<a href="https://github.com/OpenWorld-lab/Open-RustIDE/actions/workflows/ci.yml"><img src="https://github.com/OpenWorld-lab/Open-RustIDE/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/licen%C3%A7a-MIT-blue" alt="Licença MIT"></a>
</p>

---

![O editor com o próprio código do Open RustIDE aberto](docs/imagens/open-rustide.png)

> **Em desenvolvimento.** A 0.3.0 é uma prévia: já dá para usar, e ainda falta bastante coisa. O que vem depois está no [roteiro](docs/ROADMAP.md).

## O que já funciona

- **Editor:** vários cursores, buscar e substituir, minimapa, dobra de código, quebra de linha e modo zen.
- **Projeto:** explorador de arquivos, abas que se arrastam, editores lado a lado, abrir arquivo pelo nome, paleta de comandos e busca em todos os arquivos, com substituição.
- **Linguagens:** erros e avisos, sugestões, ir para a definição, referências, formatar e renomear, pelo protocolo LSP. Basta ter instalado o servidor da linguagem, como o rust-analyzer.
- **Depuração:** breakpoints, pilha de chamadas, variáveis e console, pelo protocolo DAP.
- **Git:** ver, preparar e descartar mudanças, commit, branches, pull e push, comparação lado a lado e histórico.
- **Terminal integrado,** que se divide em painéis. Ctrl+clique abre endereços e `arquivo:linha`.
- **Extensões:** busca e instala do [Open VSX](https://open-vsx.org). Temas, linguagens e parte da API do VS Code já funcionam. O código delas roda em Node.js, num processo separado; sem o Node, o resto do editor funciona igual.
- **Rattle:** suporte nativo à linguagem verificada Rattle (`.rt`) e às provas em AnTT (`.antt`), com verificação pelo Bazel. Veja o [exemplo](docs/exemplos/rattle).
- **Do seu jeito:** `settings.json`, `keybindings.json`, `launch.json` e `tasks.json`, perfis, temas claros e escuros, e interface em português ou inglês.

Esta lista é do código atual. O que entrou depois da 0.3.0 está em "Próxima versão", nas [novidades](CHANGELOG.md).

## Telas

| Depuração | Mudanças do Git |
| --- | --- |
| ![Programa em Python parado num breakpoint](docs/imagens/depurar.png) | ![Comparação lado a lado de um arquivo alterado](docs/imagens/diff.png) |

| Rattle | Boas-vindas |
| --- | --- |
| ![Um contador verificado, escrito em Rattle](docs/imagens/rattle.png) | ![Tela de boas-vindas](docs/imagens/boas-vindas.png) |

## Instalar

Baixe o arquivo do seu sistema na [página da versão](https://github.com/OpenWorld-lab/Open-RustIDE/releases/tag/v0.3.0):

| Sistema | Arquivo |
| --- | --- |
| **Windows 10 e 11** (64 bits) | [`open-rustide-0.3.0-windows-x64.exe`](https://github.com/OpenWorld-lab/Open-RustIDE/releases/download/v0.3.0/open-rustide-0.3.0-windows-x64.exe) |
| **Linux** (64 bits) | [`open-rustide-0.3.0-linux-x64`](https://github.com/OpenWorld-lab/Open-RustIDE/releases/download/v0.3.0/open-rustide-0.3.0-linux-x64) |
| **macOS** (Apple Silicon) | [`open-rustide-0.3.0-macos-arm64`](https://github.com/OpenWorld-lab/Open-RustIDE/releases/download/v0.3.0/open-rustide-0.3.0-macos-arm64) |

- **Windows:** é só abrir. Os arquivos ainda não são assinados, então o Windows pode avisar "editor desconhecido": clique em **Mais informações** e **Executar assim mesmo**. Para pôr no menu Iniciar, aperte Ctrl+Shift+P e escolha **Open RustIDE: instalar neste computador**. Não pede administrador.
- **Linux e macOS:** rode `chmod +x` no arquivo antes de abrir. No macOS, libere em **Ajustes do Sistema › Privacidade e Segurança**.

O editor avisa quando sai uma versão nova. As somas para conferir os downloads estão no `SHA256SUMS.txt` da mesma página.

## Compilar

Precisa do Rust 1.85 ou mais novo. No Linux, instale antes `libgtk-3-dev`, `libwebkit2gtk-4.1-dev`, `libxkbcommon-dev` e `libwayland-dev`.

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
| `rustide-git` | Git |
| `rustide-terminal` | terminal |
| `rustide-extensions` | temas, manifestos e instalação de extensões |
| `rustide-update` | aviso e instalação de versões novas |
| `rustide-protocol-tests` | servidores de teste dos protocolos |
| `extension-host/` | o processo em Node.js que roda o código das extensões |

## Documentação

- [Decisões](docs/DECISOES.md): por que cada coisa é assim
- [Roteiro](docs/ROADMAP.md): o que está feito e o que falta
- [Medições](docs/BENCHMARKS.md): desempenho, com o método
- [Novidades](CHANGELOG.md): o que mudou em cada versão

## Licença

Código aberto, sob a licença **MIT** ([LICENSE](LICENSE)). Os créditos dos ícones estão em [assets/icons/LICENSES.md](assets/icons/LICENSES.md).

Parte do **Open World — your universe, open source**. A identidade visual vem do [Open Build](https://github.com/OpenWorld-lab/Open-Build).
