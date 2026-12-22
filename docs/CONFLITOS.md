# Conflitos do Git em três painéis

Quando um merge, um rebase ou um cherry-pick para num conflito, os arquivos aparecem em **Alterações em conflito**, no controle de versão. Clique em um deles para abrir os três painéis:

- **Atual**, à esquerda: a versão do branch em que você está.
- **A que chega**, à direita: a versão que está entrando.
- **Resultado**, embaixo: como o arquivo vai ficar. É o editor de sempre, e dá para escrever nele.

## Resolver

1. Em cada conflito, clique em **Aceitar** no lado que você quer. Marque os dois para ficar com ambos, na ordem em que você marcou. Clique de novo para tirar.
2. Se nenhum lado serve do jeito que está, escreva direto no resultado.
3. Quando aparecer **Tudo resolvido**, clique em **Concluir**. O arquivo é salvo, preparado para o commit e fechado.
4. Sem mais arquivos em conflito, faça o commit. A mensagem do Git já vem escrita. Em um rebase, use **Git: continuar o rebase**.

As setas levam ao próximo conflito e ao anterior. **Aceitar em todos** escolhe um lado para o arquivo inteiro. Ctrl+Z desfaz cada escolha.

Em um rebase, os lados se invertem: **Atual** é o branch de destino, e **A que chega** é o seu commit. O nome ao lado de cada título ajuda a conferir.

## Do seu jeito

- **Só o texto** volta ao editor comum, onde cada conflito também tem seus botões. Para voltar aos painéis, clique em **Resolver em três painéis**.
- `git.mergeEditor` desligado abre os arquivos com conflito direto no editor comum.

## Limites

- Enquanto um conflito não é resolvido, as marcas do Git (`<<<<<<<`) ficam no resultado. Se você salvar e sair no meio, nada se perde.
- Os dois painéis de cima são só para leitura, e ainda não dá para selecionar o texto deles.
- Não há um painel com a versão de origem, anterior aos dois lados.
- Se um lado apagou o arquivo inteiro, não há o que comparar: prepare o arquivo para ficar com ele, ou apague-o.
