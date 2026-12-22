# Pastas do WSL

No Windows, o Open RustIDE abre pastas que ficam dentro do Linux do WSL. Os arquivos aparecem no editor como os outros, e os programas do projeto rodam no Linux.

## Preparar

1. Instale um Linux, se ainda não tiver. No terminal: `wsl --install -d Ubuntu`.
2. Abra o Ubuntu uma vez, pelo menu Iniciar, e crie o usuário e a senha que ele pede.
3. Instale nele o que o projeto usa. Para Rust, por exemplo: `sudo apt install git build-essential rustup && rustup default stable && rustup component add rust-analyzer`.

Não é preciso instalar nada do editor no Linux.

## Abrir

Use **Arquivo > Abrir pasta no WSL...** ou o botão no canto esquerdo da barra de baixo. Com mais de um Linux, o editor pergunta qual. As pastas ficam em **Abrir recente**, como as outras. Também dá para abrir pelo endereço, como `\\wsl.localhost\Ubuntu\home\ana\projeto`.

Com a pasta aberta, a barra mostra **WSL: Ubuntu**.

## O que roda no Linux

- O terminal, com o seu shell.
- As tarefas, com a parte `linux` do `tasks.json`.
- O Git, com a configuração e as chaves do Linux.
- Os servidores de linguagem (`lsp.servers`) e os depuradores (`debug.adapters`).
- Os comandos da IA, quando o provedor usa chave ou é um modelo local.

## O que continua no Windows

- As extensões. As que chamam programas procuram os do Windows.
- O Claude Code e o Codex. Eles veem a pasta pelo endereço de rede do Windows, e isso ainda não foi testado. Se foram instalados pelo npm, não abrem em pastas do WSL: use a versão `.exe`.
- A busca nos arquivos. Em projetos grandes, é mais lenta do que em uma pasta do Windows.

As mudanças feitas por outros programas aparecem em alguns segundos. As pastas `target` e `node_modules` não são acompanhadas.

## O que foi testado

Com o Ubuntu 26.04: Git, terminal, tarefa com erro em Problemas, rust-analyzer, e parar em uma linha com o LLDB (Rust) e o debugpy (Python). Outros Linux e outras linguagens usam o mesmo caminho, mas não foram testados.
