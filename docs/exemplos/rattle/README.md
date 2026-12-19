# Exemplo de crate Rattle

Um contador que nunca passa do limite, escrito para mostrar o suporte a Rattle no Open RustIDE.

- `contador/src/main.rt`: o código e os contratos (`requires`, `ensures`, invariante `ghost`).
- `contador/specs/Lib.antt`: as definições que os contratos usam, em AnTT.
- `contador/BUILD.bazel`: a regra `rattle_binary`.

Para compilar e provar, abra `main.rt` e use **Executar arquivo** (F5 sem depurador). O Open RustIDE roda `bazel run //contador:contador` na raiz do módulo, pelo WSL no Windows. O Rattle só compila no Linux x86-64 e precisa do repositório do Rattle configurado no Bazel.

Este exemplo **não foi verificado** pelo compilador do Rattle: ele serve para mostrar a edição (cores, estrutura, snippets).
