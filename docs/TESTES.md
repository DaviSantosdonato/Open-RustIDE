# Painel de testes

O béquer na barra de ícones mostra os testes da pasta aberta. Rode todos, um arquivo, um grupo ou um só, e veja o que passou e o que falhou.

## Usar

- **Rodar:** o botão no alto do painel roda tudo. Passe o mouse em uma linha para rodar só aquela parte. No código, clique na marca ao lado do teste.
- **Falhou:** o motivo aparece embaixo do teste e no fim da linha que falhou. Clique nele para ir até lá. As estrelas mandam a falha para o chat de IA, que procura a causa.
- **Depurar:** funciona em Rust (com `lldb-dap`) e Python (com `debugpy`). O botão aparece ao passar o mouse no teste, e também com o botão direito na margem.
- **Filtrar:** pelo nome do teste ou do arquivo, ou só os que falharam.

| Atalho | Faz |
| --- | --- |
| Ctrl+; e depois A | roda todos |
| Ctrl+; e depois C | roda o teste do cursor |
| Ctrl+; e depois F | roda os do arquivo |
| Ctrl+; e depois E | roda de novo os que falharam |
| Ctrl+; e depois L | repete a última execução |
| Ctrl+; e depois Ctrl+C | depura o teste do cursor |
| Ctrl+; e depois Ctrl+X | para os testes |

Os arquivos abertos são salvos antes de rodar (`testing.saveBeforeTest`). `testing.gutterEnabled` tira as marcas do lado do código.

## O que ele reconhece

O painel usa o programa que o seu projeto já usa. Ele precisa estar instalado.

| Linguagem | Programa | Onde procura |
| --- | --- | --- |
| Rust | `cargo test` | `src` e `tests` de cada crate |
| Python | pytest ou unittest, no `.venv` do projeto se houver | `test_*.py`, `*_test.py` e `tests.py` |
| Go | `go test` | `*_test.go` |
| JavaScript e TypeScript | Vitest, Jest ou `node --test` | `*.test.*`, `*.spec.*`, `__tests__` e `test` |

Em pastas do WSL, os testes rodam no Linux. Em pastas abertas por SSH, no outro computador.

## Limites

- A lista vem da leitura do código, sem rodar nada. Testes criados por macros ou com nome montado na hora não aparecem nela, mas rodam com **Rodar todos**, e um aviso diz quais falharam.
- Exemplos na documentação do Rust (doctests) e pastas `examples` e `benches` ficam de fora.
- Testes marcados para pular só rodam se você pedir um sozinho, e isso só vale em Rust.
- Mocha, Playwright e testes de extensões do VS Code ainda não funcionam.
