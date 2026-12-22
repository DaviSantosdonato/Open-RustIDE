# Pastas de outro computador, por SSH

O Open RustIDE abre projetos que ficam em outro computador, como um servidor ou a máquina do trabalho. Você edita aqui, e o terminal, o Git e os programas do projeto rodam lá.

## Preparar

- **Neste computador:** o programa `ssh`, que já vem no Windows 10 e 11, no macOS e em quase todo Linux.
- **No outro:** um servidor SSH e o que o projeto usa, como o Git e a linguagem. Não é preciso instalar nada do editor.

## Abrir

1. Use **Arquivo > Abrir pasta de outro computador (SSH)...** ou o botão no canto esquerdo da barra de baixo.
2. Escolha o computador. A lista mostra os do seu `~/.ssh/config` e os que você já abriu. Para outro, digite o endereço, como `ana@exemplo.com` ou `ana@exemplo.com:2222`.
3. Na primeira vez, o editor mostra a identificação do computador e pergunta se você confia nele.
4. Se for preciso, digite a senha ou a frase da chave. Ela fica só na memória, até você fechar a pasta.
5. Entre na pasta do projeto e escolha **Abrir esta pasta**.

Com a pasta aberta, a barra mostra **SSH:** e o nome do computador. Ela também fica em **Abrir recente**.

## Como os arquivos funcionam

O editor guarda uma cópia do projeto neste computador e mantém os dois lados iguais. O que você salva vai para lá na hora, e o que muda lá aparece aqui em alguns segundos.

- **Mudou nos dois lados:** nada é sobrescrito. O editor avisa e, no arquivo, você vê a diferença e escolhe com qual ficar.
- **Caiu a conexão:** você continua editando. O que salvar vai para lá quando ela voltar. Para tentar na hora, use **SSH: conectar de novo**.
- **Apagar ou renomear** no explorador faz o mesmo lá. Apagar a cópia por fora do editor não apaga nada no outro computador.

A cópia continua neste computador depois de fechar a pasta, em `ssh`, dentro da pasta de dados do editor. Se o projeto não pode ficar guardado aqui, apague-a de lá.

### O que não vem na cópia

- As pastas que as ferramentas enchem, como `node_modules`, `target` e `.venv`. Para deixar outras de fora, use `remote.SSH.exclude`.
- Arquivos com mais de 5 MB. O limite muda em `remote.SSH.maxFileSizeMB`.
- Links simbólicos e nomes que o seu sistema não aceita.

Eles continuam lá, e os programas os usam normalmente. Quando o código leva a um deles, como uma biblioteca, ele abre só para ler. A busca nos arquivos só olha a cópia.

Projetos com mais de 30 mil arquivos ou 1 GB, sem contar o que não vem, não abrem: abra uma pasta dentro deles.

## O que roda no outro computador

- O terminal, com o seu shell.
- As tarefas, com a parte `linux` do `tasks.json`.
- O Git, com a configuração e as chaves de lá.
- Os testes, os servidores de linguagem (`lsp.servers`) e os depuradores (`debug.adapters`).
- Os comandos da IA, quando o provedor usa chave ou é um modelo local.

## O que continua neste computador

- As extensões. As que chamam programas procuram os daqui.
- O Claude Code e o Codex. Eles mexem na cópia, e as mudanças vão para lá, mas os comandos que eles rodam são deste computador. Isso ainda não foi testado.

## Configurações

| Configuração | Para que serve |
| --- | --- |
| `remote.SSH.configFile` | outro arquivo no lugar de `~/.ssh/config` |
| `remote.SSH.path` | outro programa `ssh` |
| `remote.SSH.exclude` | pastas que não são copiadas, pelo nome |
| `remote.SSH.maxFileSizeMB` | tamanho máximo dos arquivos copiados |

As duas primeiras só valem nas suas configurações. Uma pasta não consegue mudá-las.

## O que foi testado

Do Windows 11 para um servidor OpenSSH no Ubuntu 26.04, no mesmo computador: entrar com chave e com senha, senha errada, a pergunta da primeira conexão, Git, terminal, testes e depuração em Python, um servidor de linguagem de teste, mudanças dos dois lados, e queda e volta da conexão.

Não foi testado: servidores com macOS, conexões lentas ou pela internet, código em duas etapas e os comandos da IA. Servidores com Windows não funcionam.
