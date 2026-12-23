# Rattle para as IAs (servidor MCP)

O próprio executável do Open RustIDE serve o [Rattle](https://github.com/anthropics/rattle) para assistentes de IA, pelo protocolo [MCP](https://modelcontextprotocol.io). Com ele, a IA vê o crate, confere as provas depois de cada edição e consulta a documentação oficial em vez de adivinhar a sintaxe.

## Ligar

No editor, aperte Ctrl+Shift+P e escolha **Rattle: conectar uma IA (servidor MCP)**:

- **Claude Code** e **Codex:** o editor roda o comando deles num terminal, à sua vista.
- **Outro:** copia a configuração. Cole no arquivo de servidores MCP da sua IA.

À mão, a configuração é esta, com o caminho do seu executável:

```json
{
  "mcpServers": {
    "rattle": { "command": "C:\\caminho\\open-rustide.exe", "args": ["--mcp"] }
  }
}
```

O editor não precisa ficar aberto. Se você mudar o executável de pasta, conecte de novo.

## Ferramentas

| Ferramenta | O que faz | Precisa do Bazel |
| --- | --- | --- |
| `rattle_crate` | mostra o crate: alvo, arquivos, partes de prova em aberto (`?`) e o que na regra enfraquece a prova | não |
| `rattle_check` | confere só o que mudou e devolve erros e metas abertas, com os fatos conhecidos e o texto para colar | sim |
| `rattle_build` | compila e prova o crate inteiro | sim |
| `rattle_contracts` | lista assinaturas, contratos e invariantes, e aponta funções públicas que não prometem nada | não |
| `rattle_docs` | busca na documentação oficial do Rattle e do AnTT, que vai junto e funciona sem internet | não |

A documentação também aparece como recursos MCP (`rattle://docs/...`).

## O que "provado" quer dizer

Só `rattle_build` responde `proved`, e só quando o build inteiro passou e a regra do crate não pula nada:

| Resposta | Significa |
| --- | --- |
| `proved` | todas as provas do crate conferem |
| `proved_with_exceptions` | passou, mas a regra tem `unproved`, `unproved_tests` ou `axioms`; a resposta lista quais |
| `built_without_proofs` | compilou com `proved` desligado: nada está garantido |
| `failed` | há erros ou metas abertas |
| `timed_out` | o tempo acabou; não diz nada sobre o código |
| `no_toolchain` | o Bazel não abriu; nada foi conferido |

`rattle_check` nunca dá veredito: sem metas abertas, responde `no_open_goals` e pede o build. O servidor lê a regra como texto. Se o `BUILD.bazel` usa macros que mudam a regra, ele não vê.

## O que precisa

O Rattle só compila no Linux x86-64. No Windows, o servidor chama o `bazel` do WSL: o da distribuição em que o projeto está ou, para uma pasta do Windows, o da padrão. Se a padrão for a do Docker, vale a seguinte. O compilador do Rattle é feito do código-fonte. Segundo o projeto, isso leva de 4 a 6 horas em 12 núcleos e pede 32 GB de memória; para usar depois, 16 GB. O WSL recebe metade da memória do computador, a não ser que você mude isso. Veja o [repositório oficial](https://github.com/anthropics/rattle/blob/main/rattle/README.md).

O Bazel executa os arquivos de build do projeto. Use as duas ferramentas que o chamam só em projetos em que você confia; a sua IA pede permissão antes, se estiver configurada para isso.

## O que foi testado

- Conexão e uso com o Claude Code no Windows; o cadastro no Codex também.
- O caminho completo, com um script no lugar do Bazel, no CI do Linux: metas abertas, build que passa e cancelamento.
- **Ainda não:** uma prova real, com o compilador do Rattle instalado. O leitor de erros segue o código e as saídas de teste do compilador, no commit `3237c1496`.
