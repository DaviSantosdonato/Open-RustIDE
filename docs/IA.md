# IA no editor

O que você escreve e os arquivos que a IA lê vão para o provedor que você escolher, e contam no limite ou na cobrança da sua conta nele. Com um modelo no seu computador, nada sai dele.

## Escolher o provedor

Abra **IA: escolher o provedor** na paleta (Ctrl+Shift+P), ou o botão do modelo no chat.

- **Com a conta que você já tem:** o **Claude Code** e o **Codex** instalados no seu computador. O editor não pede chave.
- **Com a sua chave:** OpenRouter, Claude, GPT, Gemini, Grok, DeepSeek, Mistral, Qwen, Kimi, GLM, Groq e outros. Clique no serviço, use **Pegar uma chave** se ainda não tiver, cole, clique em **Conectar** e escolha o modelo.
- **Neste computador, com o Open-LLMs:** o programa do mesmo projeto, sem chave. [Veja abaixo](#open-llms).
- **Neste computador, com outros programas:** Ollama e LM Studio, sem chave. O programa precisa estar aberto e com um modelo baixado.
- **Outro endereço:** qualquer serviço compatível com a API da OpenAI.

**Onde fica a chave:** no cofre de senhas do sistema (Gerenciador de Credenciais do Windows, Keychain do macOS ou Secret Service do Linux). Ela não vai para `settings.json` nem para os registros, e só é enviada ao próprio serviço, por https. **Apagar a chave** tira do cofre. Se houver uma variável como `OPENROUTER_API_KEY`, ela serve quando não há chave no cofre.

Alguns serviços mostram os modelos mesmo com a chave errada. Nesses, o erro só aparece na primeira mensagem.

## Open World

A conta do projeto, com crédito para usar modelos na nuvem. É opcional: o editor continua grátis e funciona sem ela. **Ainda não há um servidor público**, então o provedor aparece como **Em breve** e só abre para quem põe o endereço de um painel em `ai.openworld.url`. O painel é um [New API](https://github.com/QuantumNous/new-api).

- **Criar conta ou Já tenho conta:** abre uma janela com Google, GitHub e e-mail. Ela mostra só o que o painel tem ligado; sem confirmação de e-mail, a conta é por nome e senha. O Google e o GitHub abrem no navegador e voltam sozinhos para o editor. A senha vai só para o painel e não fica guardada. O editor cria uma chave chamada `Open RustIDE` na conta e guarda só ela, no cofre de senhas.
- **Crédito:** aparece na página do provedor. **Resgatar código** soma mais. Quando acaba, o chat avisa.
- **Planos:** **Ver planos** abre a janela com os planos do painel, lado a lado. Eles são pagos com o crédito. O editor pergunta antes de gastar. O plano vale pelo prazo mostrado e não renova sozinho. Dá para ver quanto resta do limite e quantos dias faltam.
- **Sair da conta** apaga a chave deste computador. Para invalidá-la em todos, apague a chave no site.
- **Termos de uso:** se o painel tiver, a janela mostra os links e pede o aceite antes de criar a conta.
- **Segundo fator ou captcha:** esses passos só existem no site. Entre por lá, crie uma chave e use **Tenho uma chave**.

Para testar com um painel no seu computador, use `http://localhost:3000`. Fora dele, só https.

## Open-LLMs

O [Open-LLMs](https://open-world-lab.vercel.app/open-llms.html) roda modelos no processador do seu computador. Nada do que você escreve sai dele.

1. Na página de provedores, escolha **Open-LLMs**. Se ele não estiver instalado, use **Baixar o Open-LLMs**. Se o arquivo já estiver em Downloads, aparece **Usar o que está em Downloads**.
2. Clique em **Conectar**. O editor abre o Open-LLMs sozinho, sem janela. Se você já tiver o serviço dele aberto (`open-llms api`), usa esse.
3. Escolha o modelo. Os que já estão baixados vêm primeiro. Os outros dizem quantos GB baixam na primeira mensagem e se cabem na memória.

O que saber:

- **É mais lento que um serviço na nuvem,** porque depende do seu processador. Pedidos em arquivos pequenos levam minutos. As sugestões enquanto você digita não são práticas com ele.
- **Modelos pequenos erram mais.** Confira a mudança antes de permitir. **Desfazer** funciona igual.
- **Imagens** ainda não. O editor avisa antes de enviar.
- **O modelo ocupa a memória** enquanto está em uso. Fechar o editor ou trocar de provedor libera.
- O editor pede ao Open-LLMs para não guardar nada das conversas na memória dele.
- Se o programa estiver em outro lugar, diga onde em `ai.openllms.path`.

## Chat

Abra com **Ctrl+Alt+I** ou pelo botão **IA**, no alto da janela. Enter envia, Shift+Enter quebra a linha e Esc volta ao código.

- **O arquivo aberto vai junto.** Se houver texto selecionado, vai a seleção. Clique no nome, acima da mensagem, para não enviar. Outros arquivos entram com **Chat: enviar este arquivo junto**.
- **Provedor e modelo:** o botão embaixo da mensagem. Trocar de provedor começa outra conversa.
- **Imagens:** cole com Ctrl+V, arraste para a janela ou use o botão de anexar. O modelo precisa entender imagens.
- **Desfazer:** quando uma resposta edita arquivos, um cartão no fim dela volta todos ao que eram, e **Refazer** traz de volta. O que comandos mudaram não volta. Um arquivo que você editou depois não é tocado.
- **O que a IA pode fazer:** o botão ao lado.

| Modo | Claude Code e serviços com chave | Codex |
| --- | --- | --- |
| **Perguntar antes** (padrão) | Mostra cada mudança ou comando e espera você permitir | O mesmo, menos para comandos que ele considera só de leitura |
| **Editar sozinha** | Muda arquivos da pasta sem perguntar; o resto ainda pergunta | Muda arquivos e roda comandos dentro da pasta; pede para sair dela |
| **Só planejar** | Lê e propõe um plano | Só lê |

O que você já liberou nas configurações do próprio Claude Code ou Codex continua valendo. Não existe modo que libere tudo.

- **Primeira vez em cada pasta:** o editor pergunta se você confia nela, porque as configurações de um projeto podem rodar comandos quando a IA abre.
- **Antes de enviar,** os arquivos alterados da pasta são salvos, para a IA ler a versão atual (`ai.saveBeforeSending`).
- **Conversas anteriores** ficam no seu computador, em `User/chat` dentro da pasta de dados do editor, e podem continuar de onde pararam.
- **Projetos com Bazel** recebem também as [ferramentas do Rattle](MCP.md), sem configurar nada, no Claude Code e no Codex.

No menu do botão direito do código: **Explicar com a IA** e **Corrigir com a IA**, que manda junto os erros daquele trecho. No [painel de testes](TESTES.md), **Corrigir com a IA** aparece ao lado de cada falha e manda a mensagem dela.

## Editar no próprio código

Selecione um trecho, ou deixe o cursor na linha, e aperte **Ctrl+I**. Diga o que mudar e aperte Enter. A diferença aparece ali mesmo: **Aceitar** (ou Enter) aplica, **Descartar** (ou Esc) fecha, e escrever de novo pede outro ajuste. Depois de aceitar, Ctrl+Z desfaz.

## Sugestões de código

Usam o provedor escolhido, quando é um serviço com chave; senão, o Claude Code com o modelo Haiku. **Alt+\\** pede uma sugestão onde está o cursor. Ela aparece apagada; **Tab** aceita, **Esc** descarta, e continuar digitando o mesmo texto a mantém. Com o Claude Code, costuma levar de 2 a 4 segundos.

`ai.inlineSuggestions` escolhe quando:

- `manual` (padrão): só quando você pede;
- `auto`: também quando você para de digitar. Cada pausa gasta um pouco do limite da conta, e o trecho em volta do cursor é enviado. Arquivos como `.env`, `.pem` e `.key` ficam de fora;
- `off`: desligadas.

Em **Controle de versão**, o botão no campo da mensagem escreve a mensagem do commit a partir das mudanças. Você revê antes de fazer o commit.

## Se algo não funcionar

- **Não encontrado:** instale o [Claude Code](https://code.claude.com/docs/en/setup) ou o [Codex](https://github.com/openai/codex). Se ele estiver num lugar diferente, diga onde em `ai.claude.path` ou `ai.codex.path`.
- **A chave não foi aceita:** confira se copiou inteira e se a conta no serviço tem crédito.
- **Não conectado:** no Claude Code e no Codex, o chat mostra um botão que abre a entrada na conta pelo terminal.
- **O modelo não existe na conta:** no Codex, o editor avisa e usa o modelo padrão dela.
- O que os programas escrevem por fora aparece em **Saída › Chat**.

Por segurança, `ai.claude.path`, `ai.codex.path`, `ai.openllms.path` e `ai.inlineSuggestions` só valem nas suas configurações de usuário: uma pasta não escolhe que programa roda nem liga o envio do código dela.

## O que foi testado

- **Claude Code:** conversa, pedido de permissão, comando, mudança de arquivo e sugestões, com o programa de verdade no Windows. **Corrigir com a IA** também, em dois projetos pequenos de exemplo em Python: um teste que falhava, até passar e depois **Desfazer**, e um erro no código. Em projetos grandes, não.
- **Codex:** conexão, lista de modelos e avisos de erro, com o programa de verdade no Windows. Mudanças de arquivo e permissões só foram testadas com um simulador do protocolo.
- **Open-LLMs:** com o programa de verdade e o Qwen3 4B, no Windows. O editor abriu o programa, a IA leu um arquivo pequeno, pediu permissão, corrigiu o erro e o programa fechou junto. Levou cerca de um minuto e meio, só com o processador. Outros modelos e projetos grandes não foram testados.
- **Serviços com chave:** conversa, permissões, edição, imagens e retomada só com um simulador local. Com os serviços de verdade, conferimos que o endereço responde e que 17 dos 20 recusam uma chave errada ao conectar. O cofre de senhas foi testado no Windows.
- **Linux e macOS:** só com o simulador.
