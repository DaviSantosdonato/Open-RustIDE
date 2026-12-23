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

## Pôr ferramentas no contêiner

Aperte Ctrl+Shift+P e escolha **Contêineres: pôr uma ferramenta no contêiner...**. A lista tem Node.js, Python, Rust, Go, Java, .NET, PHP, Ruby, Git, GitHub CLI, Docker e outras, todas do conjunto oficial do projeto Dev Containers. O editor escreve a escolhida em `features`, no `devcontainer.json`, e oferece refazer o contêiner.

Você também pode escrever outras à mão:

```json
"features": {
  "ghcr.io/devcontainers/features/node:1": { "version": "lts" },
  "./minha-ferramenta": {}
}
```

Valem as de um registro, as de um endereço `https` que termina em `.tgz` e as da própria pasta `.devcontainer`. O que uma ferramenta precisa vem junto, e a ordem segue `dependsOn`, `installsAfter` e `overrideFeatureInstallOrder`. Se o projeto tem um `devcontainer-lock.json`, valem as versões dele. O que vem de um registro é conferido por SHA-256.

O instalador de cada ferramenta roda dentro do contêiner, como administrador. Algumas pedem mais acesso ao computador, como a do Docker, que pede `--privileged`. Isso só se sabe depois de baixar: o editor para, mostra o que foi pedido e só continua se você permitir.

Os instaladores são feitos para Debian e Ubuntu, na maioria. Em imagens menores, como a Alpine, muitos não funcionam.

![A pergunta antes de abrir, com as ferramentas que vão ser instaladas](imagens/ferramentas.png)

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
| Ferramentas | `features`, `overrideFeatureInstallOrder` |
| Vida | `overrideCommand`, `shutdownAction` |

Valem as variáveis `${localWorkspaceFolder}`, `${containerWorkspaceFolder}`, `${localEnv:NOME}`, `${containerEnv:NOME}` e `${devcontainerId}`.

**Não são feitos:** `initializeCommand` (rodaria no seu computador), quando a confirmação avisa, e as configurações em `customizations`, também as que vêm das ferramentas. Para um programa responder em uma porta, ele precisa escutar em `0.0.0.0`, e não só em `127.0.0.1`.

Mudou a configuração? Rode **Contêineres: refazer o contêiner**. O que foi instalado nele à mão se perde; a pasta do projeto fica.

## Configuração

`dev.containers.dockerPath` indica outro programa no lugar do Docker. Só vale nas suas configurações: uma pasta não consegue mudá-la.

## O que foi testado

No Windows 11, com o Docker Desktop e a imagem `python:3.13`: criar, parar e voltar ao mesmo contêiner, comandos da configuração, terminal, testes em Python, um servidor de linguagem de teste, `Dockerfile`, refazer, Compose, e abrir um contêiner que já rodava. Também as ferramentas: a GitHub CLI, baixada do registro oficial, e duas do próprio projeto, com opções, dependência, volume, programa que inicia junto e pedido de acesso, com imagem e com Compose.

Não foi testado: as outras ferramentas da lista, registros que pedem senha (não há como entrar neles), Podman, Linux e macOS, a depuração e os comandos da IA dentro do contêiner. No Linux, os arquivos criados por um contêiner que roda como `root` ficam com dono `root`; use `remoteUser` para evitar.
