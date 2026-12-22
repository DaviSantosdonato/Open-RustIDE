# Medições de desempenho

Números medidos, com a máquina, o método e o comando para repetir. Nenhum número de
desempenho é citado em outro lugar sem estar aqui.

**Máquina:** Intel Core i5-13420H, 16 GB de RAM, Windows 11, build `--release` (LTO thin).
**Data:** 18/12/2026, versão 0.2.0.

## Núcleo do editor

Comando: `cargo run --release --example bench` ([examples/bench.rs](../examples/bench.rs)).

O texto é o próprio código Rust deste repositório repetido até o tamanho pedido, então o
conteúdo é realista e a execução é reproduzível. Cada caso é a mediana de 3 a 5 execuções; a
digitação mostra os percentis por tecla.

| Caso | Tamanho | Resultado |
|---|---|---|
| Abrir: decodificar e montar o modelo | 100 MB, 2,5 mi de linhas | 257 ms |
| Ler 10 mil linhas aleatórias | 100 MB | 2,2 ms (0,2 µs por linha) |
| Digitar 10 mil teclas em lugares aleatórios | 10 MB | p50 35 µs · p99 116 µs · máx 16 ms |
| Desfazer as 10 mil edições | 10 MB | 1,2 s (≈ 120 µs cada) |
| Buscar texto literal, todas as ocorrências | 100 MB | 34 ms |
| Buscar expressão regular | 100 MB | 18 ms |
| Colorir 100 mil linhas de Rust | 100 mil linhas | 100 ms (1 µs por linha) |
| Comparar 20 mil linhas com 1% alterado | 20 mil linhas | 95 ms |
| Abrir rápido: pontuar 100 mil caminhos | 100 mil caminhos | 62 ms |

"Abrir" não inclui a leitura do disco, que depende do SSD.

### O que a medição mudou

A primeira rodada mostrou digitação a **748 µs por tecla** (p50) num arquivo de 10 MB e
**9,7 s** para desfazer as 10 mil edições: cada edição descartava o índice de linhas e a
leitura seguinte o reconstruía inteiro. Agora o índice é atualizado só a partir do ponto
editado (teste `line_index_follows_random_edits` compara com a reconstrução em 3 mil edições
aleatórias). Resultado: **21× mais rápido** para digitar e **8× mais rápido** para desfazer.

### Pontos fracos conhecidos

- O máximo de 16 ms ao digitar é a compactação da tabela de pedaços, que roda a cada 8192
  pedaços e reescreve o documento. Em 10 MB isso custa um quadro, uma vez a cada milhares de
  edições.
- Desfazer ainda percorre a lista de pedaços inteira a cada passo (≈ 120 µs em 10 MB).
  Uma árvore de pedaços resolveria; está no roteiro.

## Abertura do aplicativo

Medido com `OPEN_RUSTIDE_TIMING=<arquivo>`, que grava os marcos em milissegundos desde o
início do processo. "Primeiro quadro" é quando o segundo quadro começa, ou seja, o primeiro já
foi mostrado. Perfil limpo (`OPEN_RUSTIDE_DATA_DIR`), mediana de 5 aberturas, janela oculta.

| Caso | Primeiro quadro | Memória em uso após 2 s |
|---|---|---|
| Sem pasta (tela de boas-vindas) | 608 ms | 138 MB |
| Abrindo a pasta deste repositório | 784 ms | 150 MB |
| Pasta e um arquivo de 2 mil linhas | 1075 ms | 162 MB |

Onde vai o tempo, sem pasta: cerca de 300 ms até a janela e o contexto OpenGL existirem
(marco `workbench_new`) e cerca de 290 ms no primeiro quadro, que monta o atlas de fontes e
envia as texturas. O executável tem 13,8 MB.

Para repetir no PowerShell:

```powershell
$env:OPEN_RUSTIDE_TIMING="$env:TEMP\tempo.txt"; $env:OPEN_RUSTIDE_DATA_DIR="$env:TEMP\perfil-limpo"; .\open-rustide.exe
```

## Abertura, em detalhe (2026-12-19, build de release, Windows 11)

Cinco aberturas com `OPEN_RUSTIDE_TIMING`, cena de boas-vindas, 1360×860:

| Marca | Tempo desde o início do processo |
|---|---|
| Workbench criado (janela e OpenGL prontos) | 168–182 ms |
| Primeiro frame montado (fontes e configurações incluídas) | 178–191 ms |
| Primeira tela visível | 373–402 ms |

Montar o primeiro frame gasta só ~15 ms de CPU. O resto é do sistema:

- **~170 ms** até a janela e o contexto OpenGL ficarem prontos (marca `gl_ready`), antes de qualquer código do editor rodar.
- **~190 ms** entre o primeiro frame montado e a janela aparecer: enviar o atlas de fontes, desenhar e mostrar a janela.

Testes que não ajudaram:

| Tentativa | Primeira tela |
|---|---|
| Atual (OpenGL, vsync ligado) | 358–402 ms |
| Vsync desligado | 374–395 ms |
| Renderizador wgpu (DirectX 12) | 469–491 ms; só incluir o wgpu já atrasa a janela em ~270 ms e o executável vai a 18,6 MB |

Ficamos com o OpenGL. Abaixo de ~350 ms exigiria trocar a camada de janela, o que fica para depois.

## Abertura, por dentro (2026-12-22, build de release, Windows 11, v0.4)

Perfil limpo. Cada caso foi aberto 5 vezes (7 com arquivo), depois de uma abertura que só aquece o disco; vale a mediana. As duas versões foram medidas em seguida, na mesma máquina. "Primeiro quadro" é a marca `first_frame_ms`.

| Caso | Git lido antes de mostrar | Git em segundo plano |
|---|---|---|
| Sem pasta | 451 ms | 439 ms (sem mudança: a diferença é menor que a variação) |
| Pasta deste repositório | 540 ms | 474 ms |
| Pasta e um arquivo de 3 mil linhas | 728 ms | 639 ms |
| O mesmo, com o arquivo desenhado (`frame2_drawn`) | 763 ms | 645 ms |

Marcas em uma cópia temporária do eframe mostraram onde ficam os ≈ 440 ms sem pasta:

- **≈ 190 ms** para criar a janela e o contexto OpenGL.
- **≈ 40 ms** para montar e entregar o primeiro quadro, contando o editor, as fontes e as texturas.
- **≈ 200 ms** parados no `wglMakeCurrent` seguinte, enquanto o driver de vídeo prepara a janela.

Com pasta e arquivo, três chamadas ao Git seguravam a janela por mais ≈ 120 ms: achar o repositório, ler o arquivo do último commit e ler de novo. Agora rodam em outra thread.

Não ajudou: entregar um quadro vazio logo que a janela existe, para o driver se preparar enquanto o projeto é lido. O primeiro quadro foi de 444 para 518 ms.
