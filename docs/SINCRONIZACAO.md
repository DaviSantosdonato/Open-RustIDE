# Sincronizar entre computadores

O Open RustIDE deixa as suas configurações iguais em todos os seus computadores. Elas ficam em um lugar seu, que você escolhe. Não há conta nova, e nada passa por servidores do Open RustIDE.

## Ligar

1. Clique na engrenagem, embaixo à esquerda, e em **Sincronizar entre computadores...**.
2. Marque o que vai: configurações, atalhos, snippets, perfis e extensões.
3. Escolha onde guardar:
   - **Uma pasta da nuvem.** OneDrive, Dropbox, Google Drive e iCloud Drive aparecem na lista quando estão neste computador. Serve também qualquer pasta que os dois computadores enxerguem, como uma da rede.
   - **Um repositório privado do Git.** Cole o endereço. O computador precisa já conseguir entrar nele pelo Git.
4. No outro computador, faça o mesmo e escolha **o mesmo lugar**.

Daí em diante é sozinho. O que você muda aqui vai em alguns segundos. O que muda no outro chega em até 20 segundos depois de aparecer na pasta, ou em até 5 minutos pelo Git. **Sincronizar agora** não espera.

## Quando os dois mudam

Mudanças em opções diferentes são juntadas. Se a **mesma** opção mudou nos dois lados, o editor mostra os dois valores e espera você escolher. Nada muda antes disso.

Antes de trocar arquivos deste computador, o editor guarda uma cópia deles, das últimas dez vezes. Para ver, aperte Ctrl+Shift+P e escolha **Sincronização: mostrar as cópias de antes de cada mudança**.

## O que fica só neste computador

- As chaves da IA, que estão no cofre de senhas do sistema.
- Caminhos de programas (`git.path`, `ai.claude.path`, `remote.SSH.path` e outros), `lsp.servers`, `debug.adapters`, o endereço do registro de extensões e o zoom.
- Opções de extensões com nome de senha, chave, token, caminho ou variável de ambiente. O editor reconhece **pelo nome**: se uma extensão guarda um segredo em uma opção com outro nome, ponha essa opção em `settingsSync.ignoredSettings`.

`settingsSync.ignoredSettings` é uma lista. Com `-` na frente, uma opção que ficaria aqui vai também:

```json
"settingsSync.ignoredSettings": ["editor.fontSize", "-git.path"]
```

Pastas abertas, arquivos, conversas da IA e o que está em `.vscode` de cada projeto não são sincronizados. Os atalhos do macOS ficam separados dos do Windows e do Linux.

## Extensões

As que faltam são baixadas do registro e instaladas, e as que você desinstala em um computador saem dos outros. Uma extensão que não está no registro, como a instalada por um `.vsix`, aparece na tela como "ainda sem instalar aqui".

## O que é gravado

Um arquivo só, `open-rustide.json`, em texto comum e sem senha. Quem consegue ler a pasta ou o repositório consegue ler as suas configurações, e quem consegue escrever nele consegue mudar as suas configurações e extensões. Por isso:

- um repositório que qualquer pessoa lê é recusado, quando o endereço permite conferir (`https`, GitHub, GitLab, Bitbucket e Codeberg);
- um endereço com senha ou chave dentro também é recusado;
- no Git, o arquivo fica em uma branch própria, `open-rustide`, e os commits não levam o seu nome nem o seu e-mail.

## Desligar

Na mesma tela, **Desligar**. O que está aqui e o que está no lugar escolhido continuam. Para apagar de vez, apague o arquivo `open-rustide.json` ou a branch.

## O que foi testado

No Windows, com dois computadores simulados na mesma máquina: juntar mudanças, escolher entre dois valores, perfis e extensões que saem, dois envios ao mesmo tempo, um envio perdido e arquivos com erro, por uma pasta e por um repositório Git local. A recusa de um repositório público foi testada no GitHub.

**Ainda não foi testado:** dois computadores de verdade, o tempo do OneDrive, do Google Drive e do Dropbox, um repositório privado no GitHub e o macOS.
