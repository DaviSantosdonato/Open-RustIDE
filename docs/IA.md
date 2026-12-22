# IA no editor

O Open RustIDE conversa com o **Claude Code** e o **Codex** que já estão instalados no seu computador, com a conta que você usa neles. O editor não pede nem guarda chave nenhuma.

O que você escreve e os arquivos que a IA lê vão para o serviço dela (Anthropic ou OpenAI) e contam no limite da sua conta.

## Chat

Abra com **Ctrl+Alt+I** ou pelo botão no alto da janela. Enter envia, Shift+Enter quebra a linha e Esc volta ao código.

- **O arquivo aberto vai junto.** Se houver texto selecionado, vai a seleção. Clique no nome, acima da mensagem, para não enviar. Outros arquivos entram com **Chat: enviar este arquivo junto**.
- **Assistente e modelo:** o botão da esquerda, embaixo da mensagem. Trocar de assistente começa outra conversa.
- **O que a IA pode fazer:** o botão ao lado.

| Modo | Claude Code | Codex |
| --- | --- | --- |
| **Perguntar antes** (padrão) | Mostra cada mudança ou comando e espera você permitir | O mesmo, menos para comandos que ele considera só de leitura |
| **Editar sozinha** | Muda arquivos da pasta sem perguntar; o resto ainda pergunta | Muda arquivos e roda comandos dentro da pasta; pede para sair dela |
| **Só planejar** | Lê e propõe um plano | Só lê |

O que você já liberou nas configurações do próprio Claude Code ou Codex continua valendo. Não existe modo que libere tudo.

- **Primeira vez em cada pasta:** o editor pergunta se você confia nela, porque as configurações de um projeto podem rodar comandos quando a IA abre.
- **Antes de enviar,** os arquivos alterados da pasta são salvos, para a IA ler a versão atual (`ai.saveBeforeSending`).
- **Conversas anteriores** ficam no seu computador, em `User/chat` dentro da pasta de dados do editor, e podem continuar de onde pararam.
- **Projetos com Bazel** recebem também as [ferramentas do Rattle](MCP.md), sem configurar nada.

No menu do botão direito do código: **Explicar com a IA** e **Corrigir com a IA**, que manda junto os erros daquele trecho.

## Sugestões de código

Usam o Claude Code, com o modelo Haiku. **Alt+\\** pede uma sugestão onde está o cursor. Ela aparece apagada; **Tab** aceita, **Esc** descarta, e continuar digitando o mesmo texto a mantém. Costuma levar de 2 a 4 segundos.

`ai.inlineSuggestions` escolhe quando:

- `manual` (padrão): só quando você pede;
- `auto`: também quando você para de digitar. Cada pausa gasta um pouco do limite da conta, e o trecho em volta do cursor é enviado. Arquivos como `.env`, `.pem` e `.key` ficam de fora;
- `off`: desligadas.

Em **Controle de versão**, o botão no campo da mensagem escreve a mensagem do commit a partir das mudanças. Você revê antes de fazer o commit.

## Se algo não funcionar

- **Não encontrado:** instale o [Claude Code](https://code.claude.com/docs/en/setup) ou o [Codex](https://github.com/openai/codex). Se ele estiver num lugar diferente, diga onde em `ai.claude.path` ou `ai.codex.path`.
- **Não conectado:** o chat mostra um botão que abre a entrada na conta pelo terminal.
- **O modelo não existe na conta:** no Codex, o editor avisa e usa o modelo padrão dela.
- O que os programas escrevem por fora aparece em **Saída › Chat**.

Por segurança, `ai.claude.path`, `ai.codex.path` e `ai.inlineSuggestions` só valem nas suas configurações de usuário: uma pasta não escolhe que programa roda nem liga o envio do código dela.

## O que foi testado

- **Claude Code:** conversa, pedido de permissão, comando, mudança de arquivo e sugestões, com o programa de verdade no Windows.
- **Codex:** conexão, lista de modelos e avisos de erro, com o programa de verdade no Windows. Mudanças de arquivo e permissões só foram testadas com um simulador do protocolo.
- **Linux e macOS:** só com o simulador.
