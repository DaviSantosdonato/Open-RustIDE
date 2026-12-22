# Pastas em contêineres

O Open RustIDE abre um projeto dentro de um contêiner do Docker ou do Podman. Assim o Python, o Rust, o Node e o resto ficam no contêiner, e o seu computador continua limpo.

## Preparar

Instale o [Docker Desktop](https://www.docker.com/products/docker-desktop/), ou o Docker ou o Podman no Linux. Se o Docker estiver desligado, o editor avisa e oferece ligar (Windows e macOS).

## Abrir uma pasta deste computador

1. Use **Arquivo > Abrir pasta em um contêiner...**, ou o botão no canto esquerdo da barra de baixo e **Reabrir a pasta em um contêiner**.
2. Se a pasta ainda não tem configuração, escolha o que o contêiner deve ter. O editor cria `.devcontainer/devcontainer.json` com uma imagem oficial do Docker Hub: Python, Rust, Node.js, Go, Java (Eclipse Temurin) ou Ubuntu.
3. Veja o que vai rodar e confirme. A pergunta volta quando a configuração muda.

Na primeira vez a imagem é baixada, e isso pode demorar. O andamento aparece na tela e em **Saída**, no canal **Contêineres**.

Os arquivos são os mesmos dos dois lados: o que muda no contêiner muda na sua pasta. O contêiner para quando você fecha a pasta ou o editor, e volta como estava na próxima vez.

Para voltar, use **Contêineres: reabrir a pasta neste computador**, na paleta de comandos.

## Abrir a pasta de um contêiner que já está rodando

Use o botão no canto da barra de baixo e **Abrir a pasta de um contêiner que está rodando...**. Aqui os arquivos só existem dentro dele, então o editor trabalha em uma cópia e mantém os dois lados iguais, com os mesmos limites das [pastas por SSH](SSH.md). Esse contêiner não é parado pelo editor, a não ser que tenha sido ligado por ele.

## O que roda no contêiner

- O terminal e as tarefas, com a parte `linux` do `tasks.json`.
- Os testes, os servidores de linguagem (`lsp.servers`) e os depuradores (`debug.adapters`). Eles precisam estar instalados nele: ponha em um `Dockerfile` ou em `postCreateCommand`.
- Os comandos da IA, quando o provedor usa chave ou é um modelo local.

## O que continua neste computador

- O Git de uma pasta deste computador, com a sua conta e as suas chaves.
- As extensões, o Claude Code e o Codex.

## O que é lido do `devcontainer.json`

| Assunto | Campos |
| --- | --- |
| De onde vem | `image`, `build` (`dockerfile`, `context`, `args`, `target`), `dockerComposeFile`, `service`, `runServices` |
| Pastas | `workspaceFolder`, `workspaceMount`, `mounts` |
| Usuário e variáveis | `containerUser`, `remoteUser`, `containerEnv`, `remoteEnv` |
| Portas | `forwardPorts` e `appPort`, publicadas só para este computador quando o contêiner é criado |
| Comandos | `onCreateCommand`, `updateContentCommand`, `postCreateCommand`, `postStartCommand`, `postAttachCommand` |
| Permissões | `runArgs`, `privileged`, `capAdd`, `securityOpt`, `init` |
| Vida | `overrideCommand`, `shutdownAction` |

Valem as variáveis `${localWorkspaceFolder}`, `${containerWorkspaceFolder}`, `${localEnv:NOME}`, `${containerEnv:NOME}` e `${devcontainerId}`.

**Não são feitos:** `features`, `initializeCommand` (rodaria no seu computador) e as configurações em `customizations`. Quando os dois primeiros aparecem, a confirmação avisa. Para um programa responder em uma porta, ele precisa escutar em `0.0.0.0`, e não só em `127.0.0.1`.

Mudou a configuração? Rode **Contêineres: refazer o contêiner**. O que foi instalado nele à mão se perde; a pasta do projeto fica.

## Configuração

`dev.containers.dockerPath` indica outro programa no lugar do Docker. Só vale nas suas configurações: uma pasta não consegue mudá-la.

## O que foi testado

No Windows 11, com o Docker Desktop e a imagem `python:3.13`: criar, parar e voltar ao mesmo contêiner, comandos da configuração, terminal, testes em Python, um servidor de linguagem de teste, `Dockerfile`, refazer, Compose, e abrir um contêiner que já rodava.

Não foi testado: Podman, Linux e macOS, a depuração e os comandos da IA dentro do contêiner. No Linux, os arquivos criados por um contêiner que roda como `root` ficam com dono `root`; use `remoteUser` para evitar.
