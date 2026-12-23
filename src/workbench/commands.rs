//! Command registry and dispatch (VS Code `CommandsRegistry` + `MenuRegistry`). Every menu,
//! keybinding, palette entry and button runs a command id through `run_command`.

use super::document::LANGUAGES;
use super::quick_input::PickItem;
use super::{Action, Focus, Group, PanelView, Severity, Tab, View, Workbench};
use eframe::egui::Context;
use rustide_text::Position;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Commands a focused terminal lets through instead of sending the keys to the shell.
pub const SKIP_SHELL: &[&str] = &[
    "workbench.action.showCommands",
    "workbench.action.quickOpen",
    "workbench.action.togglePanel",
    "workbench.action.terminal.toggleTerminal",
    "workbench.action.terminal.new",
    "workbench.action.terminal.split",
    "workbench.action.terminal.focusPreviousPane",
    "workbench.action.terminal.focusNextPane",
    "workbench.action.toggleSidebarVisibility",
    "workbench.action.chat.toggle",
    "workbench.view.explorer",
    "workbench.view.search",
    "workbench.view.scm",
    "workbench.view.debug",
    "workbench.view.extensions",
    "workbench.view.testing.focus",
    "workbench.action.terminal.focusFind",
    "workbench.action.debug.restart",
    "workbench.action.debug.start",
    "workbench.action.debug.continue",
    "workbench.action.debug.stop",
    "workbench.action.debug.stepOver",
    "workbench.action.debug.stepInto",
    "workbench.action.debug.stepOut",
    "workbench.action.openSettings",
    "workbench.action.nextEditor",
    "workbench.action.previousEditor",
];

/// (id, palette title).
pub const COMMANDS: &[(&str, &str)] = &[
    ("workbench.action.showCommands", "Mostrar todos os comandos"),
    ("workbench.action.openSnippets", "Preferências: configurar snippets do usuário"),
    ("workbench.action.chat.toggle", "Chat: mostrar ou esconder"),
    ("workbench.action.chat.newChat", "Chat: nova conversa"),
    ("workbench.action.chat.history", "Chat: conversas anteriores"),
    ("workbench.action.chat.cancel", "Chat: parar a resposta"),
    ("chat.selectModel", "Chat: escolher assistente e modelo"),
    ("chat.selectMode", "Chat: escolher o que a IA pode fazer"),
    ("chat.attachFile", "Chat: enviar este arquivo junto"),
    ("workbench.action.chat.providers", "IA: escolher o provedor"),
    ("chat.attachImage", "Chat: anexar imagem"),
    ("chat.pasteImage", "Chat: colar a imagem copiada"),
    ("inlineChat.start", "IA: editar o código selecionado"),
    ("chat.explain", "IA: explicar o código selecionado"),
    ("chat.fix", "IA: corrigir o código selecionado"),
    ("editor.action.inlineSuggest.trigger", "IA: sugerir código aqui"),
    ("git.generateCommitMessage", "IA: escrever a mensagem do commit"),
    ("rattle.check", "Rattle: verificar o crate (compilar e provar)"),
    ("rattle.connectAi", "Rattle: conectar uma IA (servidor MCP)"),
    ("update.checkForUpdates", "Open RustIDE: procurar atualizações"),
    ("update.installUpdate", "Open RustIDE: instalar atualização"),
    ("workbench.action.installApp", "Open RustIDE: instalar neste computador"),
    ("workbench.extensions.action.installVSIX", "Extensões: Instalar de um arquivo .vsix..."),
    ("workbench.action.quickOpen", "Ir para o arquivo..."),
    ("workbench.action.gotoLine", "Ir para a linha..."),
    ("workbench.action.gotoSymbol", "Ir para o símbolo..."),
    ("workbench.action.showAllSymbols", "Ir para o símbolo no projeto..."),
    ("workbench.action.navigateToLastEditLocation", "Ir: última edição"),
    ("workbench.action.files.saveWithoutFormatting", "Arquivo: salvar sem formatar"),
    ("workbench.files.action.compareWithSaved", "Arquivo: comparar com o salvo"),
    ("workbench.files.action.compareFileWith", "Arquivo: comparar com outro arquivo..."),
    ("workbench.files.action.compareWithClipboard", "Arquivo: comparar com a área de transferência"),
    ("copyFilePath", "Arquivo: copiar o caminho"),
    ("copyRelativeFilePath", "Arquivo: copiar o caminho relativo"),
    ("workbench.action.pinEditor", "Exibir: fixar a aba"),
    ("workbench.action.unpinEditor", "Exibir: soltar a aba"),
    ("workbench.action.closeOtherEditors", "Exibir: fechar os outros editores"),
    ("workbench.action.closeEditorsToTheRight", "Exibir: fechar os editores à direita"),
    ("workbench.action.files.newUntitledFile", "Arquivo: novo arquivo de texto"),
    ("workbench.action.files.openFile", "Arquivo: abrir arquivo..."),
    ("workbench.action.files.openFolder", "Arquivo: abrir pasta..."),
    ("workbench.action.closeFolder", "Projeto: fechar pasta"),
    ("workbench.action.files.save", "Arquivo: salvar"),
    ("workbench.action.files.saveAs", "Arquivo: salvar como..."),
    ("workbench.action.files.saveAll", "Arquivo: salvar todos"),
    ("workbench.action.files.revert", "Arquivo: voltar à versão salva"),
    ("workbench.action.closeActiveEditor", "Exibir: fechar editor"),
    ("workbench.action.closeAllEditors", "Exibir: fechar todos os editores"),
    ("workbench.action.closeEditorsInGroup", "Exibir: fechar os editores do grupo"),
    ("workbench.action.closeUnmodifiedEditors", "Exibir: fechar os editores salvos"),
    ("workbench.action.openRecent", "Arquivo: abrir recente..."),
    ("remote-wsl.openFolder", "WSL: abrir pasta no WSL..."),
    ("workbench.action.remote.showMenu", "Remoto: mostrar as opções da conexão"),
    ("remote-containers.reopenInContainer", "Contêineres: reabrir a pasta em um contêiner"),
    ("remote-containers.openFolder", "Contêineres: abrir uma pasta em um contêiner..."),
    ("remote-containers.reopenLocally", "Contêineres: reabrir a pasta neste computador"),
    ("remote-containers.rebuildContainer", "Contêineres: refazer o contêiner"),
    ("remote-containers.attachToRunningContainer", "Contêineres: abrir a pasta de um contêiner que está rodando..."),
    ("remote-containers.configureContainerFeatures", "Contêineres: pôr uma ferramenta no contêiner..."),
    ("remote-containers.openDevContainerFile", "Contêineres: abrir o devcontainer.json"),
    ("workbench.userDataSync.actions.turnOn", "Sincronização: ligar entre computadores..."),
    ("workbench.userDataSync.actions.syncNow", "Sincronização: sincronizar agora"),
    ("workbench.userDataSync.actions.configure", "Sincronização: configurar..."),
    ("workbench.userDataSync.actions.turnOff", "Sincronização: desligar"),
    ("workbench.userDataSync.actions.openSyncBackupsFolder", "Sincronização: mostrar as cópias de antes de cada mudança"),
    ("remote-ssh.openFolder", "SSH: abrir pasta de outro computador..."),
    ("remote-ssh.reconnect", "SSH: conectar de novo"),
    ("remote-ssh.openConfig", "SSH: abrir o arquivo de configuração do SSH"),
    ("workbench.action.toggleZenMode", "Exibir: modo zen"),
    ("workbench.action.reopenClosedEditor", "Exibir: reabrir editor fechado"),
    ("workbench.action.keepEditor", "Exibir: manter editor aberto"),
    ("workbench.action.nextEditor", "Exibir: próximo editor"),
    ("workbench.action.navigateBack", "Ir: voltar"),
    ("workbench.action.navigateForward", "Ir: avançar"),
    ("workbench.action.previousEditor", "Exibir: editor anterior"),
    ("workbench.action.splitEditor", "Exibir: dividir editor"),
    ("workbench.action.splitEditorDown", "Exibir: dividir editor para baixo"),
    ("workbench.action.focusNextGroup", "Exibir: ir para o próximo grupo de editores"),
    ("workbench.action.focusPreviousGroup", "Exibir: ir para o grupo de editores anterior"),
    ("workbench.action.evenEditorWidths", "Exibir: igualar o tamanho dos editores"),
    ("workbench.action.toggleSidebarVisibility", "Exibir: barra lateral"),
    ("workbench.action.togglePanel", "Exibir: painel"),
    ("workbench.action.customizeLayout", "Exibir: personalizar layout"),
    ("workbench.action.toggleSidebarPosition", "Exibir: mudar a barra lateral de lado"),
    ("workbench.action.toggleStatusbarVisibility", "Exibir: barra de status"),
    ("workbench.action.toggleActivityBarVisibility", "Exibir: barra de atividades"),
    ("workbench.view.explorer", "Exibir: explorador"),
    ("workbench.view.search", "Exibir: buscar"),
    ("workbench.view.scm", "Exibir: controle de versão"),
    ("workbench.view.debug", "Exibir: rodar e depurar"),
    ("workbench.view.extensions", "Exibir: extensões"),
    ("workbench.view.testing.focus", "Exibir: testes"),
    ("testing.runAll", "Teste: rodar todos os testes"),
    ("testing.runAtCursor", "Teste: rodar o teste do cursor"),
    ("testing.runCurrentFile", "Teste: rodar os testes do arquivo"),
    ("testing.debugAtCursor", "Teste: depurar o teste do cursor"),
    ("testing.reRunFailTests", "Teste: rodar de novo os que falharam"),
    ("testing.reRunLastRun", "Teste: repetir a última execução"),
    ("testing.cancelRun", "Teste: parar os testes"),
    ("testing.refreshTests", "Teste: procurar testes de novo"),
    ("testing.showMostRecentOutput", "Teste: mostrar a saída"),
    ("workbench.actions.view.problems", "Exibir: problemas"),
    ("workbench.action.output.toggleOutput", "Exibir: saída"),
    ("workbench.files.action.showActiveFileInExplorer", "Arquivo: mostrar no explorador"),
    ("workbench.action.zoomIn", "Exibir: aumentar zoom"),
    ("workbench.action.zoomOut", "Exibir: diminuir zoom"),
    ("workbench.action.zoomReset", "Exibir: zoom normal"),
    ("workbench.action.openSettings", "Preferências: configurações"),
    ("workbench.action.openSettingsJson", "Preferências: configurações do usuário (JSON)"),
    ("workbench.action.openWorkspaceSettingsFile", "Preferências: configurações do projeto (JSON)"),
    ("workbench.action.openGlobalKeybindings", "Preferências: atalhos de teclado"),
    ("workbench.action.openGlobalKeybindingsFile", "Preferências: atalhos de teclado (JSON)"),
    ("workbench.action.selectTheme", "Preferências: tema de cor"),
    ("workbench.action.openWelcome", "Ajuda: boas-vindas"),
    ("workbench.action.editor.changeLanguageMode", "Mudar a linguagem"),
    ("workbench.action.editor.changeEOL", "Mudar o fim de linha"),
    ("editor.action.indentationToggle", "Trocar indentação (espaços ou tabs)"),
    ("editor.action.toggleWordWrap", "Exibir: quebra de linha"),
    ("editor.action.toggleMinimap", "Exibir: minimapa"),
    ("editor.fold", "Dobrar bloco"),
    ("editor.unfold", "Desdobrar bloco"),
    ("editor.toggleFold", "Dobrar ou desdobrar bloco"),
    ("editor.foldAll", "Dobrar tudo"),
    ("editor.unfoldAll", "Desdobrar tudo"),
    ("undo", "Desfazer"),
    ("editor.action.clipboardCutAction", "Recortar"),
    ("editor.action.clipboardCopyAction", "Copiar"),
    ("editor.action.clipboardPasteAction", "Colar"),
    ("editor.action.goToTypeDefinition", "Ir para a definição do tipo"),
    ("editor.action.goToImplementation", "Ir para as implementações"),
    ("redo", "Refazer"),
    ("actions.find", "Localizar"),
    ("editor.action.startFindReplaceAction", "Substituir"),
    ("editor.action.nextMatchFindAction", "Localizar próximo"),
    ("editor.action.previousMatchFindAction", "Localizar anterior"),
    ("editor.action.selectAll", "Selecionar tudo"),
    ("expandLineSelection", "Expandir seleção da linha"),
    ("editor.action.addSelectionToNextFindMatch", "Adicionar seleção à próxima ocorrência"),
    ("editor.action.selectHighlights", "Selecionar todas as ocorrências"),
    ("editor.action.moveSelectionToNextFindMatch", "Pular esta ocorrência e selecionar a próxima"),
    ("editor.action.insertCursorAtEndOfEachLineSelected", "Adicionar cursores no fim das linhas"),
    ("cursorUndo", "Desfazer o último cursor"),
    ("editor.action.smartSelect.expand", "Expandir a seleção"),
    ("editor.action.smartSelect.shrink", "Encolher a seleção"),
    ("editor.action.jumpToBracket", "Ir para o colchete que combina"),
    ("editor.action.selectToBracket", "Selecionar até o colchete que combina"),
    ("editor.action.blockComment", "Comentar bloco"),
    ("editor.action.joinLines", "Juntar linhas"),
    ("editor.action.sortLinesAscending", "Ordenar linhas (A a Z)"),
    ("editor.action.sortLinesDescending", "Ordenar linhas (Z a A)"),
    ("editor.action.removeDuplicateLines", "Apagar linhas repetidas"),
    ("editor.action.reverseLines", "Inverter a ordem das linhas"),
    ("editor.action.insertLineAfter", "Inserir linha abaixo"),
    ("editor.action.insertLineBefore", "Inserir linha acima"),
    ("deleteAllRight", "Apagar até o fim da linha"),
    ("deleteAllLeft", "Apagar até o começo da linha"),
    ("editor.action.transpose", "Trocar as letras em volta do cursor"),
    ("editor.action.transformToUppercase", "Transformar em MAIÚSCULAS"),
    ("editor.action.transformToLowercase", "Transformar em minúsculas"),
    ("editor.action.transformToTitlecase", "Transformar em Título"),
    ("editor.action.transformToSnakecase", "Transformar em snake_case"),
    ("editor.action.transformToCamelcase", "Transformar em camelCase"),
    ("editor.action.transformToKebabcase", "Transformar em kebab-case"),
    ("editor.foldLevel1", "Dobrar nível 1"),
    ("editor.foldLevel2", "Dobrar nível 2"),
    ("editor.foldLevel3", "Dobrar nível 3"),
    ("editor.foldLevel4", "Dobrar nível 4"),
    ("editor.foldLevel5", "Dobrar nível 5"),
    ("editor.action.insertCursorAbove", "Adicionar cursor acima"),
    ("editor.action.insertCursorBelow", "Adicionar cursor abaixo"),
    ("editor.action.moveLinesUpAction", "Mover linha para cima"),
    ("editor.action.moveLinesDownAction", "Mover linha para baixo"),
    ("editor.action.copyLinesUpAction", "Copiar linha para cima"),
    ("editor.action.copyLinesDownAction", "Copiar linha para baixo"),
    ("editor.action.deleteLines", "Apagar linha"),
    ("editor.action.commentLine", "Comentar linha"),
    ("editor.action.indentLines", "Indentar linha"),
    ("editor.action.outdentLines", "Desindentar linha"),
    ("editor.action.trimTrailingWhitespace", "Remover espaços no fim das linhas"),
    ("editor.action.triggerSuggest", "Mostrar sugestões"),
    ("editor.action.showHover", "Mostrar informações"),
    ("editor.action.revealDefinition", "Ir para a definição"),
    ("editor.action.goToReferences", "Ir para as referências"),
    ("editor.action.rename", "Renomear símbolo"),
    ("editor.action.formatDocument", "Formatar documento"),
    ("editor.action.formatSelection", "Formatar a seleção"),
    ("editor.action.organizeImports", "Organizar importações"),
    ("editor.action.fixAll", "Corrigir tudo o que dá para corrigir"),
    ("editor.action.peekDefinition", "Espiar a definição"),
    ("references-view.showIncomingCalls", "Mostrar quem chama esta função"),
    ("references-view.showOutgoingCalls", "Mostrar o que esta função chama"),
    ("editor.action.quickFix", "Ações de código e correções rápidas"),
    ("editor.action.triggerParameterHints", "Mostrar a assinatura da função"),
    ("editor.action.marker.next", "Ir para o próximo problema"),
    ("editor.action.marker.prev", "Ir para o problema anterior"),
    ("workbench.action.terminal.new", "Terminal: novo terminal"),
    ("workbench.action.terminal.split", "Terminal: dividir"),
    ("workbench.action.terminal.focusNextPane", "Terminal: ir para o painel ao lado"),
    ("workbench.action.terminal.focusPreviousPane", "Terminal: ir para o painel anterior"),
    ("workbench.action.terminal.toggleTerminal", "Exibir: terminal"),
    ("workbench.action.terminal.newWithProfile", "Terminal: novo terminal, escolhendo o programa..."),
    ("workbench.action.terminal.rename", "Terminal: renomear..."),
    ("workbench.action.terminal.focusFind", "Terminal: localizar"),
    ("workbench.action.terminal.kill", "Terminal: fechar o terminal ativo"),
    ("workbench.action.terminal.clear", "Terminal: limpar"),
    ("workbench.action.tasks.runTask", "Tarefas: rodar tarefa"),
    ("workbench.action.tasks.build", "Tarefas: rodar build"),
    ("workbench.action.debug.start", "Depurar: iniciar"),
    ("workbench.action.debug.run", "Depurar: rodar sem depurar"),
    ("workbench.action.debug.stop", "Depurar: parar"),
    ("workbench.action.debug.restart", "Depurar: reiniciar"),
    ("editor.debug.action.runToCursor", "Depurar: rodar até o cursor"),
    ("workbench.debug.viewlet.action.removeAllBreakpoints", "Depurar: remover todos os breakpoints"),
    ("workbench.action.debug.continue", "Depurar: continuar"),
    ("workbench.action.debug.pause", "Depurar: pausar"),
    ("workbench.action.debug.stepOver", "Depurar: pular"),
    ("workbench.action.debug.stepInto", "Depurar: entrar"),
    ("workbench.action.debug.stepOut", "Depurar: sair"),
    ("editor.debug.action.toggleBreakpoint", "Depurar: ligar ou desligar breakpoint"),
    ("editor.debug.action.conditionalBreakpoint", "Depurar: breakpoint com condição..."),
    ("editor.debug.action.hitBreakpoint", "Depurar: breakpoint depois de N passagens..."),
    ("editor.debug.action.addLogPoint", "Depurar: ponto de log..."),
    ("debug.addWatch", "Depurar: adicionar expressão para inspecionar..."),
    ("debug.removeAllWatches", "Depurar: remover todas as expressões inspecionadas"),
    ("debug.addConfiguration", "Depurar: adicionar configuração..."),
    ("git.init", "Git: criar repositório"),
    ("git.refresh", "Git: atualizar"),
    ("git.commit", "Git: commit"),
    ("git.commitAmend", "Git: refazer o último commit (amend)"),
    ("git.undoCommit", "Git: desfazer o último commit"),
    ("git.stageSelectedRanges", "Git: preparar só esta alteração"),
    ("git.revertSelectedRanges", "Git: desfazer só esta alteração"),
    ("git.cleanAll", "Git: descartar todas as alterações..."),
    ("workbench.action.editor.nextChange", "Ir para a próxima alteração do arquivo"),
    ("workbench.action.editor.previousChange", "Ir para a alteração anterior do arquivo"),
    ("merge-conflict.accept.current", "Conflito: aceitar a atual"),
    ("merge-conflict.accept.incoming", "Conflito: aceitar a que chega"),
    ("merge-conflict.accept.both", "Conflito: aceitar as duas"),
    ("merge-conflict.accept.all-current", "Conflito: aceitar a atual em todos"),
    ("merge-conflict.accept.all-incoming", "Conflito: aceitar a que chega em todos"),
    ("merge-conflict.next", "Conflito: ir para o próximo"),
    ("git.openMergeEditor", "Conflito: resolver em três painéis"),
    ("merge.goToNextUnhandledConflict", "Três painéis: próximo conflito"),
    ("merge.goToPreviousUnhandledConflict", "Três painéis: conflito anterior"),
    ("merge.toggleActiveConflictInput1", "Três painéis: aceitar ou tirar a atual"),
    ("merge.toggleActiveConflictInput2", "Três painéis: aceitar ou tirar a que chega"),
    ("merge.acceptAllInput1", "Três painéis: aceitar a atual em todos"),
    ("merge.acceptAllInput2", "Três painéis: aceitar a que chega em todos"),
    ("merge.openResult", "Três painéis: voltar só ao texto"),
    ("mergeEditor.acceptMerge", "Três painéis: concluir o arquivo"),
    ("git.stageAll", "Git: preparar todas as alterações"),
    ("git.unstageAll", "Git: tirar todas da preparação"),
    ("git.pull", "Git: pull"),
    ("git.push", "Git: push"),
    ("git.fetch", "Git: fetch"),
    ("git.sync", "Git: sincronizar"),
    ("git.checkout", "Git: trocar de branch..."),
    ("git.branch", "Git: criar branch..."),
    ("git.renameBranch", "Git: renomear o branch..."),
    ("git.deleteBranch", "Git: apagar branch..."),
    ("git.rebase", "Git: rebase do branch..."),
    ("git.rebaseContinue", "Git: continuar o rebase"),
    ("git.rebaseAbort", "Git: cancelar o rebase"),
    ("git.createTag", "Git: criar tag..."),
    ("git.deleteTag", "Git: apagar tag..."),
    ("git.pushTags", "Git: enviar as tags"),
    ("git.pushForce", "Git: enviar por cima (force)..."),
    ("git.cherryPick", "Git: trazer um commit (cherry-pick)..."),
    ("git.addRemote", "Git: adicionar repositório remoto..."),
    ("git.clone", "Git: clonar um repositório..."),
    ("git.openChange", "Git: ver alterações"),
    ("git.stash", "Git: guardar alterações (stash)..."),
    ("git.stashPop", "Git: recuperar stash e apagar..."),
    ("git.stashApply", "Git: aplicar stash..."),
    ("git.stashDrop", "Git: apagar stash..."),
    ("git.merge", "Git: mesclar branch (merge)..."),
    ("git.mergeAbort", "Git: cancelar merge"),
    ("git.blame.toggleEditorDecoration", "Git: mostrar ou esconder o blame da linha"),
    ("explorer.newFile", "Arquivo: novo arquivo..."),
    ("explorer.newFolder", "Arquivo: nova pasta..."),
    ("workbench.action.quit", "Arquivo: sair"),
    ("workbench.profiles.actions.switchProfile", "Perfis: trocar de perfil..."),
    ("workbench.profiles.actions.createProfile", "Perfis: criar um perfil..."),
    ("workbench.profiles.actions.deleteProfile", "Perfis: apagar um perfil..."),
    ("workbench.profiles.actions.exportProfile", "Perfis: exportar o perfil em uso..."),
    ("workbench.profiles.actions.importProfile", "Perfis: importar de um arquivo..."),
];

/// Extension of an exported profile.
pub const PROFILE_EXT: &str = "code-profile";

pub fn save_file_dialog(folder: Option<&Path>, name: &str) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new().set_file_name(name);
    if let Some(f) = folder {
        d = d.set_directory(f);
    }
    d.save_file()
}

pub fn reveal_in_os(p: &Path) {
    let mut c = if cfg!(windows) {
        let mut c = std::process::Command::new("explorer");
        c.arg(format!("/select,{}", p.display()));
        c
    } else if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(p);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(p.parent().unwrap_or(p));
        c
    };
    let _ = c.spawn();
}

fn arg_path(args: &Option<Value>, key: &str) -> Option<PathBuf> {
    args.as_ref().and_then(|a| a[key].as_str()).map(PathBuf::from)
}

impl Workbench {
    pub(super) fn with_doc(&mut self, f: impl FnOnce(&mut super::document::Document)) {
        if let Some(id) = self.active_doc_id() {
            if let Some(d) = self.docs.get_mut(&id) {
                let before = d.ed.selections.iter().map(|s| s.start().line).min().unwrap_or(0);
                let v = d.version();
                f(d);
                if d.version() != v {
                    let after = d.ed.selections.iter().map(|s| s.start().line).min().unwrap_or(0);
                    d.changed_from(before.min(after).saturating_sub(1));
                    d.seen_version = d.version();
                }
                d.reveal = true;
            }
        }
    }

    pub fn file_dialog_result(&mut self, action: &str, target: &Path, value: &str) {
        use rustide_files::ops::{apply, FileOp};
        if action == "_update.install" {
            self.install_update();
            return;
        }
        if self.container_answer(action) {
            return;
        }
        if action == "deleteProfile" {
            self.delete_profile(target);
            return;
        }
        if let Some(how) = action.strip_prefix("newProfile:") {
            self.new_profile(value, how == "copy");
            return;
        }
        if action == "lspRename" {
            self.do_rename(value);
            return;
        }
        if action == "debugAddWatch" {
            self.add_watch(value);
            return;
        }
        if let Some(rest) = action.strip_prefix("debugBp:") {
            if let Some((kind, line)) = rest.split_once(':') {
                if let Ok(line) = line.parse() {
                    self.set_breakpoint_option(target, line, kind, value);
                }
            }
            return;
        }
        if let Some(rest) = action.strip_prefix("debugSetVar:") {
            if let Some((reference, name)) = rest.split_once(':') {
                if let (Ok(r), Some(c)) = (reference.parse(), self.debug.client.as_mut()) {
                    c.set_variable(r, name, value);
                }
            }
            return;
        }
        if action == "sshAddress" {
            self.ssh_address(value);
            return;
        }
        if action == "termRename" {
            if let Some(t) = self.terminals.get_mut(self.active_terminal) {
                t.name = Some(value.trim().to_string()).filter(|v| !v.is_empty());
            }
            return;
        }
        if let Some(what) = action.strip_prefix("git:") {
            self.git_dialog(what, target, value);
            return;
        }
        if action == "gitStash" {
            let msg = value.to_string();
            self.scm.run_op("stash", move |r| r.stash_push(&msg));
            return;
        }
        if action == "gitBranch" {
            let b = value.trim().replace(' ', "-");
            if !b.is_empty() {
                self.scm.run_op("checkout -b", move |r| r.create_branch(&b).map(|_| String::new()));
            }
            return;
        }
        if action != "delete" {
            if let Err(e) = rustide_files::ops::validate_name(value) {
                self.notify(Severity::Error, &e);
                return;
            }
        }
        let op = match action {
            "newFile" => FileOp::CreateFile(target.join(value)),
            "newFolder" => FileOp::CreateFolder(target.join(value)),
            "rename" => FileOp::Rename(target.to_path_buf(), target.with_file_name(value)),
            _ => FileOp::Delete(target.to_path_buf(), None),
        };
        match apply(&op) {
            Ok(undo) => {
                if let Some(u) = undo {
                    self.file_undo.push(u);
                }
                if let Some(t) = &mut self.tree {
                    t.refresh();
                }
                match &op {
                    FileOp::CreateFile(p) => self.open_path(p, None, false),
                    FileOp::Rename(a, b) => {
                        if let Some(id) = self.find_doc_by_path(a) {
                            let lang = self.language_for(b);
                            let d = self.docs.get_mut(&id).unwrap();
                            d.path = Some(b.clone());
                            d.set_language(&lang);
                        }
                    }
                    _ => {}
                }
                self.scm.request_refresh();
            }
            Err(e) => self.notify(Severity::Error, &e.to_string()),
        }
    }

    pub fn run_command(&mut self, ctx: &Context, cmd: &str, args: Option<Value>) {
        match cmd {
            "noop" => {}
            "workbench.action.showCommands" => self.open_quick(">"),
            "workbench.action.quickOpen" => self.open_quick(""),
            "workbench.action.gotoLine" => self.open_quick(":"),
            "workbench.action.gotoSymbol" => {
                let lang = self.active_doc_id().and_then(|id| self.docs.get(&id)).map(|d| d.language.clone());
                if lang.is_some_and(|l| self.lsp.status_for(&l).is_some()) {
                    // The list opens now with what is known and grows when the server answers.
                    self.lsp_request("symbols", None);
                } else if self.outline_items().is_empty() {
                    // Maybe an extension knows this language's symbols.
                    self.symbols_picker_pending = true;
                    self.lsp_request("symbols", None);
                    return;
                }
                self.open_quick("@");
            }
            "workbench.action.openRecent" => {
                let items: Vec<PickItem> = self
                    .recent
                    .iter()
                    .filter(|f| Some(*f) != self.folder.as_ref())
                    .map(|f| PickItem {
                        label: f.file_name().unwrap_or(f.as_os_str()).to_string_lossy().into_owned(),
                        detail: f.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
                        action: Action::Open { path: f.clone(), pos: None, preview: false },
                    })
                    .collect();
                if items.is_empty() {
                    self.status(crate::i18n::t("Nenhuma outra pasta recente"));
                } else {
                    self.open_picker(crate::i18n::t("Abrir recente"), items);
                }
            }
            "workbench.action.toggleZenMode" => {
                self.zen = !self.zen;
                ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Fullscreen(self.zen));
                if self.zen {
                    let key = self.keybindings.label_for(cmd).unwrap_or_default();
                    self.notify(Severity::Info, &crate::tf!("Modo zen. {key} para sair.", "Zen mode. {key} to leave."));
                    self.editor_focus_request = true;
                }
            }
            "_rustide.moveTab" => {
                let n: Vec<usize> = args.iter().filter_map(|a| a.as_array()).flatten().filter_map(|v| v.as_u64().map(|v| v as usize)).collect();
                if let [from, ti, to, at] = n[..] {
                    self.move_tab(from, ti, to, at);
                    self.editor_focus_request = true;
                }
            }
            "_rustide.splitWithTab" => {
                let n: Vec<usize> = args.iter().filter_map(|a| a.as_array()).flatten().filter_map(|v| v.as_u64().map(|v| v as usize)).collect();
                if let [from, ti, to, side] = n[..] {
                    use super::layout::Side;
                    self.split_with_tab(from, ti, to, [Side::Left, Side::Right, Side::Top, Side::Bottom][side.min(3)]);
                    self.editor_focus_request = true;
                }
            }
            "_rustide.goto" => {
                let at = |i: usize| args.as_ref().and_then(|a| a[i].as_u64()).unwrap_or(0) as usize;
                let pos = rustide_text::Position::new(at(0), at(1));
                if let Some(d) = self.active_doc() {
                    d.goto(pos);
                }
                self.editor_focus_request = true;
            }
            "workbench.action.files.newUntitledFile" => {
                let id = self.new_doc(None, "", "UTF-8", "plaintext");
                self.show_tab(Tab::Doc(id), false);
                self.editor_focus_request = true;
            }
            "workbench.action.files.openFile" => {
                let mut d = rfd::FileDialog::new();
                if let Some(f) = &self.folder {
                    d = d.set_directory(f);
                }
                if let Some(files) = d.pick_files() {
                    for f in files {
                        self.open_path(&f, None, false);
                    }
                }
            }
            "workbench.action.files.openFolder" => {
                if let Some(f) = rfd::FileDialog::new().pick_folder() {
                    self.replace_folder(f);
                }
            }
            "workbench.action.closeFolder" => {
                self.close_folder();
                self.groups = vec![Group { tabs: vec![Tab::Welcome], ..Default::default() }];
                self.docs.retain(|_, d| d.is_dirty());
            }
            "workbench.action.files.save" => {
                if let Some(id) = self.active_doc_id() {
                    if !self.format_then_save(id) {
                        self.save_doc(id, false);
                    }
                }
            }
            "workbench.action.files.saveAs" => {
                if let Some(id) = self.active_doc_id() {
                    self.save_doc(id, true);
                }
            }
            "workbench.action.files.saveAll" => {
                let ids: Vec<u64> = self.docs.iter().filter(|(_, d)| d.is_dirty() && d.path.is_some()).map(|(i, _)| *i).collect();
                for id in ids {
                    self.save_doc(id, false);
                }
            }
            "workbench.action.files.revert" => {
                if let Some(d) = self.active_doc() {
                    if let Some(p) = d.path.clone() {
                        if let Ok((t, _)) = rustide_files::read_text(&p) {
                            d.ed.set_text(&t);
                            d.ed.model.mark_saved();
                            d.changed_from(0);
                        }
                    }
                }
            }
            "workbench.action.closeActiveEditor" => {
                if self.close_modal() {
                    return;
                }
                let g = self.active_group;
                if !self.groups[g].tabs.is_empty() {
                    let a = self.groups[g].active;
                    if self.groups[g].is_pinned(a) {
                        // Ctrl+W leaves a pinned tab open and goes to the next one, if any.
                        let n = self.groups[g].pinned.len();
                        if n < self.groups[g].tabs.len() {
                            self.groups[g].active = n;
                        }
                        return;
                    }
                    self.close_tab(g, a, false);
                }
            }
            "workbench.action.closeAllEditors" | "workbench.action.closeEditorsInGroup" => {
                let groups: Vec<usize> =
                    if cmd == "workbench.action.closeAllEditors" { (0..self.groups.len()).rev().collect() } else { vec![self.active_group] };
                for g in groups {
                    if g >= self.groups.len() {
                        continue;
                    }
                    for t in (0..self.groups[g].tabs.len()).rev() {
                        if g < self.groups.len() && t < self.groups[g].tabs.len() && !self.groups[g].is_pinned(t) {
                            self.close_tab(g, t, false);
                            if self.dialog.is_some() {
                                return;
                            }
                        }
                    }
                }
            }
            "workbench.action.closeUnmodifiedEditors" => {
                let g = self.active_group;
                for t in (0..self.groups[g].tabs.len()).rev() {
                    let dirty = matches!(&self.groups[g].tabs[t], Tab::Doc(id) if self.docs.get(id).is_some_and(|d| d.is_dirty()));
                    if !dirty && !self.groups[g].is_pinned(t) {
                        self.close_tab(g, t, false);
                        // Closing the last tab closes the group.
                        if self.groups.get(g).is_none_or(|g| g.tabs.is_empty()) {
                            break;
                        }
                    }
                }
            }
            "workbench.action.closeOtherEditors" => {
                let (g, keep) = args
                    .as_ref()
                    .map(|a| (a["group"].as_u64().unwrap_or(0) as usize, a["keep"].as_u64().unwrap_or(0) as usize))
                    .unwrap_or((self.active_group, self.groups[self.active_group].active));
                for t in (0..self.groups[g].tabs.len()).rev() {
                    if t != keep && !self.groups[g].is_pinned(t) {
                        self.close_tab(g, t, false);
                    }
                }
            }
            "workbench.action.reopenClosedEditor" => {
                if let Some(p) = self.closed.pop() {
                    self.open_path(&p, None, false);
                }
            }
            "workbench.action.keepEditor" => self.pin_active(),
            "workbench.action.navigateBack" => self.navigate(false),
            "workbench.action.navigateForward" => self.navigate(true),
            "workbench.action.nextEditor" | "workbench.action.previousEditor" => {
                let g = &mut self.groups[self.active_group];
                let n = g.tabs.len();
                if n > 0 {
                    g.active = if cmd.ends_with("nextEditor") { (g.active + 1) % n } else { (g.active + n - 1) % n };
                }
                self.editor_focus_request = true;
            }
            "workbench.action.splitEditor" => self.split_group(false),
            "workbench.action.splitEditorDown" => self.split_group(true),
            "workbench.action.focusNextGroup" | "workbench.action.focusPreviousGroup" => {
                let n = self.groups.len();
                self.active_group = (self.active_group + if cmd.ends_with("NextGroup") { 1 } else { n - 1 }) % n;
                self.focus = Focus::Editor;
                self.editor_focus_request = true;
            }
            "workbench.action.focusFirstEditorGroup" | "workbench.action.focusSecondEditorGroup" | "workbench.action.focusThirdEditorGroup" => {
                let i = ["First", "Second", "Third"].iter().position(|n| cmd.contains(n)).unwrap_or(0);
                if i < self.groups.len() {
                    self.active_group = i;
                    self.focus = Focus::Editor;
                    self.editor_focus_request = true;
                } else if i == self.groups.len() {
                    self.active_group = i - 1;
                    self.split_group(false);
                }
            }
            "workbench.action.evenEditorWidths" => self.groups.iter_mut().for_each(|g| (g.width, g.height) = (1.0, 1.0)),
            "workbench.action.toggleSidebarVisibility" => self.sidebar_visible = !self.sidebar_visible,
            "workbench.action.togglePanel" => self.panel_visible = !self.panel_visible,
            "_rustide.welcomeOnStartup" => {
                let on = args.as_ref().and_then(|a| a.as_bool()).unwrap_or(true);
                self.save_setting("workbench.startupEditor", if on { "welcomePage" } else { "none" }.into());
            }
            "workbench.action.customizeLayout" => self.customize_layout(),
            "workbench.action.toggleSidebarPosition" => {
                let side = if self.side_bar_right() { "left" } else { "right" };
                self.save_setting("workbench.sideBar.location", side.into());
            }
            "workbench.action.toggleStatusbarVisibility" | "workbench.action.toggleActivityBarVisibility" => {
                let key = if cmd.contains("Statusbar") { "workbench.statusBar.visible" } else { "workbench.activityBar.visible" };
                self.save_setting(key, (!self.settings.bool(key, true)).into());
            }
            "workbench.view.explorer" | "workbench.view.search" | "workbench.view.scm" | "workbench.view.debug" | "workbench.view.extensions" => {
                self.view = match cmd {
                    "workbench.view.explorer" => View::Explorer,
                    "workbench.view.search" => View::Search,
                    "workbench.view.scm" => View::Scm,
                    "workbench.view.debug" => View::Debug,
                    _ => View::Extensions,
                };
                self.sidebar_visible = true;
                self.focus = Focus::Other;
                if self.view == View::Search {
                    if let Some(d) = self.active_doc() {
                        let s = d.ed.primary();
                        if !s.is_empty() && s.anchor.line == s.head.line {
                            let t = d.ed.model.text_in(s.start(), s.end());
                            self.search.query.pattern = t;
                        }
                    }
                    self.search.focus_request = true;
                }
            }
            "workbench.actions.view.problems" | "workbench.action.output.toggleOutput" => {
                let v = if cmd.contains("problems") { PanelView::Problems } else { PanelView::Output };
                if self.panel_visible && self.panel_view == v {
                    self.panel_visible = false;
                } else {
                    self.panel_visible = true;
                    self.panel_view = v;
                }
            }
            "workbench.files.action.showActiveFileInExplorer" => {
                if let Some(p) = self.active_doc().and_then(|d| d.path.clone()) {
                    if let Some(t) = &mut self.tree {
                        t.reveal(&p);
                    }
                    self.explorer_selected = Some(p);
                    self.view = View::Explorer;
                    self.sidebar_visible = true;
                }
            }
            "workbench.action.zoomIn" | "workbench.action.zoomOut" | "workbench.action.zoomReset" => {
                self.zoom_level = match cmd {
                    "workbench.action.zoomIn" => (self.zoom_level + 1.0).min(8.0),
                    "workbench.action.zoomOut" => (self.zoom_level - 1.0).max(-8.0),
                    _ => 0.0,
                };
                ctx.set_zoom_factor(1.2f32.powf(self.zoom_level));
                let _ = self.settings.set_user("window.zoomLevel", serde_json::json!(self.zoom_level));
            }
            "workbench.action.openSettings" => self.show_tab(Tab::Settings, false),
            "workbench.action.openSettingsJson" => {
                let f = self.settings.user_file.clone();
                if !f.exists() {
                    let _ = std::fs::create_dir_all(f.parent().unwrap());
                    let _ = std::fs::write(&f, "{\n}\n");
                }
                self.open_path(&f, None, false);
            }
            "workbench.action.openWorkspaceSettingsFile" => {
                if let Some(f) = self.settings.workspace_file.clone() {
                    if !f.exists() {
                        let _ = std::fs::create_dir_all(f.parent().unwrap());
                        let _ = std::fs::write(&f, "{\n}\n");
                    }
                    self.open_path(&f, None, false);
                }
            }
            "workbench.action.openGlobalKeybindings" => self.show_tab(Tab::Keybindings, false),
            "workbench.action.openGlobalKeybindingsFile" => {
                let f = rustide_config::paths::user_keybindings_file();
                if !f.exists() {
                    let _ = std::fs::create_dir_all(f.parent().unwrap());
                    let _ = std::fs::write(&f, "// Place your key bindings in this file to override the defaults\n[\n]\n");
                }
                self.open_path(&f, None, false);
            }
            "workbench.action.selectTheme" => {
                let items = self
                    .theme_labels()
                    .into_iter()
                    .map(|(l, _)| PickItem { label: l.clone(), detail: String::new(), action: Action::Run("rustide.setTheme".into(), Some(Value::String(l))) })
                    .collect();
                let current = self.theme_labels().iter().position(|(l, _)| *l == self.theme.name).unwrap_or(0);
                self.open_picker(crate::i18n::t("Escolha o tema de cor"), items);
                if let Some(q) = &mut self.quick {
                    q.selected = current;
                }
            }
            "rustide.setTheme" => {
                if let Some(Value::String(t)) = args {
                    let _ = self.settings.set_user("workbench.colorTheme", Value::String(t));
                    self.pending_settings_apply = true;
                }
            }
            "workbench.action.openWelcome" => self.show_tab(Tab::Welcome, false),
            "workbench.action.editor.changeLanguageMode" => {
                let mut known: Vec<(String, String)> = LANGUAGES.iter().map(|l| (super::document::language_name(l), l.to_string())).collect();
                for l in self.extensions.iter().chain(&self.base_languages).flat_map(|e| &e.languages) {
                    if !known.iter().any(|k| k.1 == l.id) {
                        known.push((l.aliases.first().unwrap_or(&l.id).clone(), l.id.clone()));
                    }
                }
                known.sort_by_key(|k| k.0.to_lowercase());
                let items = known
                    .into_iter()
                    .map(|(label, id)| PickItem {
                        label,
                        detail: format!("({id})"),
                        action: Action::Run("rustide.setLanguage".into(), Some(Value::String(id))),
                    })
                    .collect();
                self.open_picker(crate::i18n::t("Escolha a linguagem"), items);
            }
            "rustide.setLanguage" => {
                if let (Some(Value::String(l)), Some(id)) = (args, self.active_doc_id()) {
                    if let Some(d) = self.docs.get_mut(&id) {
                        if let Some(p) = d.path.clone() {
                            let old = d.language.clone();
                            self.lsp.close(&p, &old);
                        }
                    }
                    self.docs.get_mut(&id).unwrap().set_language(&l);
                    self.apply_editor_options(id);
                }
            }
            "workbench.action.editor.changeEOL" => {
                let items = vec![
                    PickItem { label: "LF".into(), detail: String::new(), action: Action::Run("rustide.setEol".into(), Some(Value::String("LF".into()))) },
                    PickItem { label: "CRLF".into(), detail: String::new(), action: Action::Run("rustide.setEol".into(), Some(Value::String("CRLF".into()))) },
                ];
                self.open_picker(crate::i18n::t("Escolha o fim de linha"), items);
            }
            "rustide.setEol" => {
                let crlf = args.as_ref().and_then(|v| v.as_str()) == Some("CRLF");
                self.with_doc(|d| {
                    d.ed.model.eol = if crlf { rustide_text::Eol::CrLf } else { rustide_text::Eol::Lf };
                    d.ed.model.version += 1;
                });
            }
            "editor.action.indentationToggle" => self.with_doc(|d| d.ed.options.insert_spaces = !d.ed.options.insert_spaces),
            "editor.action.toggleMinimap" => {
                let v = self.settings.bool("editor.minimap.enabled", true);
                let _ = self.settings.set_user("editor.minimap.enabled", Value::Bool(!v));
            }
            "editor.action.toggleWordWrap" => {
                let on = |v: Value| v.as_str().is_some_and(|v| v != "off");
                let default = on(self.settings.get_for("editor.wordWrap", self.active_doc_id().and_then(|id| self.docs.get(&id)).map(|d| d.language.as_str())));
                if let Some(d) = self.active_doc() {
                    d.wrap = Some(!d.wrap.unwrap_or(default));
                    d.reveal = true;
                }
            }
            "editor.fold" => self.with_doc(|d| d.fold_around(d.ed.primary().head.line)),
            "editor.unfold" => self.with_doc(|d| {
                let line = d.ed.primary().head.line;
                d.folds.remove(&line);
            }),
            "editor.toggleFold" => self.with_doc(|d| {
                let line = d.ed.primary().head.line;
                if d.folds.remove(&line).is_none() {
                    d.fold_around(line);
                }
            }),
            "editor.foldAll" => self.with_doc(|d| d.fold_all()),
            "editor.unfoldAll" => self.with_doc(|d| d.folds.clear()),
            "undo" => self.with_doc(|d| d.ed.undo()),
            "redo" => self.with_doc(|d| d.ed.redo()),
            "actions.find" | "editor.action.startFindReplaceAction" => {
                self.find.visible = true;
                self.find.replace_visible = cmd != "actions.find";
                self.find.focus_request = true;
                if let Some(d) = self.active_doc() {
                    let s = d.ed.primary();
                    let q = if !s.is_empty() && s.anchor.line == s.head.line {
                        Some(d.ed.model.text_in(s.start(), s.end()))
                    } else {
                        d.ed.word_at_cursor().map(|w| w.2)
                    };
                    if let Some(q) = q {
                        self.find.opts.query = q;
                    }
                }
            }
            "editor.action.nextMatchFindAction" | "editor.action.previousMatchFindAction" => {
                if let Some(id) = self.active_doc_id() {
                    if !self.find.visible {
                        self.run_command(ctx, "actions.find", None);
                    }
                    self.find_step(id, cmd == "editor.action.nextMatchFindAction");
                }
            }
            "closeFindWidget" => {
                self.find.visible = false;
                self.editor_focus_request = true;
            }
            "editor.action.selectAll" => self.with_doc(|d| d.ed.select_all()),
            "expandLineSelection" => self.with_doc(|d| d.ed.expand_line_selection()),
            "editor.action.addSelectionToNextFindMatch" => self.with_doc(|d| d.ed.add_next_occurrence()),
            "editor.action.insertCursorAbove" => self.with_doc(|d| d.ed.add_cursor_vertical(false)),
            "editor.action.insertCursorBelow" => self.with_doc(|d| d.ed.add_cursor_vertical(true)),
            "editor.action.moveLinesUpAction" => self.with_doc(|d| d.ed.move_lines(false)),
            "editor.action.moveLinesDownAction" => self.with_doc(|d| d.ed.move_lines(true)),
            "editor.action.copyLinesUpAction" => self.with_doc(|d| d.ed.copy_lines(false)),
            "editor.action.copyLinesDownAction" => self.with_doc(|d| d.ed.copy_lines(true)),
            "editor.action.deleteLines" => self.with_doc(|d| d.ed.delete_lines()),
            "editor.action.commentLine" => self.with_doc(|d| d.ed.toggle_line_comment()),
            "editor.action.indentLines" => self.with_doc(|d| d.ed.indent_lines(true)),
            "editor.action.outdentLines" | "outdent" => self.with_doc(|d| d.ed.indent_lines(false)),
            "editor.action.trimTrailingWhitespace" => self.with_doc(|d| d.ed.trim_trailing_whitespace()),
            "editor.action.triggerSuggest" => {
                if let Some(id) = self.active_doc_id() {
                    self.request_completion(id);
                }
            }
            "editor.action.showHover" => {
                if let (Some(id), Some(sp)) = (self.active_doc_id(), self.cursor_screen) {
                    let p = self.docs[&id].ed.primary().head;
                    self.hover = Some(super::editor_view::Hover { doc: id, text: String::new(), at: sp, pos: p });
                    self.request_hover(id, p);
                }
            }
            "editor.action.revealDefinition" => self.lsp_request("definition", None),
            "editor.action.goToTypeDefinition" => self.lsp_request("typeDefinition", None),
            "editor.action.goToImplementation" => self.lsp_request("implementation", None),
            "editor.action.clipboardCopyAction" => {
                if let Some(t) = self.active_doc().map(|d| d.ed.copy_text()) {
                    ctx.copy_text(t);
                }
            }
            "editor.action.clipboardCutAction" => {
                let mut cut = String::new();
                self.with_doc(|d| cut = d.ed.cut());
                ctx.copy_text(cut);
            }
            "editor.action.clipboardPasteAction" => {
                if let Ok(t) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                    self.with_doc(|d| d.ed.paste(&t));
                }
            }
            "editor.action.goToReferences" => self.lsp_request("references", None),
            "editor.action.formatDocument" => self.lsp_request("format", None),
            "editor.action.quickFix" => self.request_code_actions(),
            "editor.action.triggerParameterHints" => {
                if let Some(id) = self.active_doc_id() {
                    self.request_signature(id);
                }
            }
            "editor.action.applyCodeAction" => {
                let i = args.as_ref().and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                if let Some(a) = self.code_actions.get(i).cloned() {
                    self.apply_code_action(a, false);
                }
            }
            "editor.action.rename" => self.start_rename(),
            "_rename.apply" => {
                let (files, renames) = super::lsp::picked_rename(&self.pending_rename, &self.pending_file_renames, &self.rename_skip);
                self.pending_rename.clear();
                self.pending_file_renames.clear();
                let n = self.apply_edit_with_renames(files, renames);
                self.status(&crate::tf!("{n} alterações aplicadas", "{n} changes applied"));
            }
            "_rename.toggle" => {
                let a = args.as_ref().and_then(|v| v.as_array().cloned()).unwrap_or_default();
                let num = |i: usize| a.get(i).and_then(|v| v.as_i64()).unwrap_or(0);
                let key = (num(0), num(1) as usize);
                if !self.rename_skip.remove(&key) {
                    self.rename_skip.insert(key);
                }
                self.show_rename_preview(num(2) as usize);
            }
            "_lens.run" => {
                if let Some(c) = &args {
                    self.run_lens(c);
                }
            }
            "_lightbulb.open" => {
                if let Some(b) = self.lightbulb.take() {
                    self.show_code_actions(b.actions);
                }
            }
            "editor.action.marker.next" | "editor.action.marker.prev" => {
                let fwd = cmd.ends_with("next");
                if let Some(d) = self.active_doc() {
                    let cur = d.ed.primary().head;
                    let mut ds: Vec<Position> = d.diagnostics.iter().map(|g| Position::new(g.range.start.0, g.range.start.1)).collect();
                    ds.sort();
                    let target = if fwd { ds.iter().find(|p| **p > cur).or(ds.first()) } else { ds.iter().rev().find(|p| **p < cur).or(ds.last()) };
                    if let Some(p) = target.copied() {
                        d.goto(p);
                    }
                }
            }
            "workbench.action.terminal.new" => {
                let cwd = arg_path(&args, "cwd");
                self.new_terminal(cwd);
            }
            "workbench.action.terminal.toggleTerminal" => {
                if self.panel_visible && self.panel_view == PanelView::Terminal {
                    self.panel_visible = false;
                    self.editor_focus_request = true;
                    self.focus = Focus::Editor;
                } else {
                    self.panel_visible = true;
                    self.panel_view = PanelView::Terminal;
                    self.focus = Focus::Terminal;
                    self.terminal_focus_request = true;
                }
            }
            "workbench.action.terminal.kill" => {
                self.remove_terminal(self.active_terminal);
                if self.terminals.is_empty() {
                    self.panel_visible = false;
                }
            }
            "workbench.action.terminal.split" => self.split_terminal(),
            "workbench.action.terminal.focusNextPane" | "workbench.action.terminal.focusPreviousPane" => {
                let r = self.terminal_panes(self.active_terminal);
                if !r.is_empty() {
                    let step = if cmd.ends_with("NextPane") { 1 } else { r.len() - 1 };
                    self.active_terminal = r.start + (self.active_terminal - r.start + step) % r.len();
                    self.terminal_focus_request = true;
                }
            }
            "rustide.runCommandLine" => {
                if let Some(Value::String(c)) = args {
                    self.run_in_terminal(&c, None);
                }
            }
            "workbench.action.debug.start" => self.start_debugging(None),
            "workbench.action.debug.run" => {
                let line = self.run_command_line();
                match line {
                    Some(l) => self.run_in_terminal(&l, None),
                    None => self.status(crate::i18n::t("Não sei como rodar este arquivo. Adicione uma tarefa em .vscode/tasks.json.")),
                }
            }
            "workbench.action.debug.stop" => {
                if let Some(c) = self.debug.client.as_mut() {
                    c.disconnect();
                }
                self.debug.frames.clear();
            }
            "workbench.action.debug.continue" => {
                if let Some(c) = self.debug.client.as_mut() {
                    c.continue_();
                }
            }
            "workbench.action.debug.pause" => {
                if let Some(c) = self.debug.client.as_mut() {
                    c.pause();
                }
            }
            "workbench.action.debug.stepOver" => {
                if let Some(c) = self.debug.client.as_mut() {
                    c.next();
                }
            }
            "workbench.action.debug.stepInto" => {
                if let Some(c) = self.debug.client.as_mut() {
                    c.step_in();
                }
            }
            "workbench.action.debug.stepOut" => {
                if let Some(c) = self.debug.client.as_mut() {
                    c.step_out();
                }
            }
            "editor.debug.action.toggleBreakpoint" => {
                let (doc, line) = match &args {
                    Some(a) => (a["doc"].as_u64(), a["line"].as_u64().map(|l| l as usize)),
                    None => (self.active_doc_id(), self.active_doc().map(|d| d.ed.primary().head.line)),
                };
                if let (Some(id), Some(line)) = (doc, line) {
                    match self.docs.get(&id).and_then(|d| d.path.clone()) {
                        Some(p) => self.toggle_breakpoint(&p, line),
                        None => self.status(crate::i18n::t("Salve o arquivo para marcar breakpoints")),
                    }
                }
            }
            "editor.debug.action.conditionalBreakpoint" | "editor.debug.action.hitBreakpoint" | "editor.debug.action.addLogPoint" => {
                let kind = if cmd.ends_with("hitBreakpoint") {
                    "hit"
                } else if cmd.ends_with("LogPoint") {
                    "log"
                } else {
                    "condition"
                };
                let (path, line) = match &args {
                    Some(a) if a["path"].is_string() => (a["path"].as_str().map(PathBuf::from), a["line"].as_u64().map(|l| l as usize)),
                    _ => (self.active_doc().and_then(|d| d.path.clone()), self.active_doc().map(|d| d.ed.primary().head.line)),
                };
                match (path, line) {
                    (Some(p), Some(l)) => self.edit_breakpoint_dialog(&p, l, kind),
                    _ => self.status(crate::i18n::t("Salve o arquivo para marcar breakpoints")),
                }
            }
            "debug.addWatch" => {
                self.dialog = Some(super::Dialog::Input {
                    title: crate::i18n::t("Expressão para inspecionar").into(),
                    value: args.as_ref().and_then(|a| a.as_str()).unwrap_or("").to_string(),
                    action: "debugAddWatch".into(),
                    target: PathBuf::new(),
                });
            }
            "debug.removeAllWatches" => {
                self.debug.watches.clear();
                self.debug.watch_values.clear();
            }
            "debug.removeWatch" => {
                if let Some(w) = args.as_ref().and_then(|a| a.as_str()) {
                    self.remove_watch(w);
                }
            }
            "debug.setVariable" => {
                if let Some(a) = &args {
                    self.dialog = Some(super::Dialog::Input {
                        title: crate::tf!("Novo valor de {}", "New value of {}", a["name"].as_str().unwrap_or("")),
                        value: a["value"].as_str().unwrap_or("").to_string(),
                        action: format!("debugSetVar:{}:{}", a["reference"].as_i64().unwrap_or(0), a["name"].as_str().unwrap_or("")),
                        target: PathBuf::new(),
                    });
                }
            }
            "debug.addConfiguration" => {
                if let Some(f) = self.folder.clone() {
                    let p = f.join(".vscode").join("launch.json");
                    if !p.exists() {
                        let _ = std::fs::create_dir_all(p.parent().unwrap());
                        let _ = std::fs::write(&p, super::debug::LAUNCH_TEMPLATE);
                    }
                    self.debug.load_launch(&f);
                    self.open_path(&p, None, false);
                }
            }
            c if self.chat_command(c, args.as_ref()) => {}
            c if self.testing_command(c, args.as_ref()) => {}
            c if self.more_command(ctx, c, &args) => {}
            c if self.git_more_command(c, &args) => {}
            c if self.run_more_command(c, &args) => {}
            c if c.starts_with("git.") => self.git_command(c, args),
            "explorer.newFile" | "explorer.newFolder" => {
                let target = self.explorer_selected.clone().map(|p| if p.is_dir() { p } else { p.parent().unwrap().to_path_buf() }).or(self.folder.clone());
                if let Some(t) = target {
                    let file = cmd.ends_with("File");
                    self.dialog = Some(super::Dialog::Input {
                        title: if file { crate::i18n::t("Novo arquivo").into() } else { crate::i18n::t("Nova pasta").into() },
                        value: String::new(),
                        action: if file { "newFile".into() } else { "newFolder".into() },
                        target: t,
                    });
                }
            }
            "workbench.action.quit" => {
                self.save_session();
                ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
            }
            "notifications.toggleList" => {
                let n: Vec<String> = self.notifications.iter().rev().take(20).map(|n| n.text.clone()).collect();
                let items = n.into_iter().map(|t| PickItem { label: t, detail: String::new(), action: Action::Run("noop".into(), None) }).collect();
                self.open_picker(crate::i18n::t("Notificações"), items);
            }
            "workbench.extensions.action.installVSIX" => self.install_vsix_dialog(),
            "workbench.action.openSnippets" => self.open_user_snippets(),
            "rattle.check" => self.rattle_check(),
            "rattle.connectAi" => match args.as_ref().and_then(|a| a.as_str()) {
                Some(to) => self.rattle_connect(ctx, to),
                None => self.rattle_connect_picker(),
            },
            "update.checkForUpdates" => self.check_updates(true),
            "update.installUpdate" => self.install_update(),
            "workbench.action.installApp" => self.install_here(),
            "_extensions.uninstall" => {
                if let Some(id) = args.as_ref().and_then(|a| a.as_str()).map(String::from) {
                    self.uninstall_extension(&id);
                }
            }
            "workbench.profiles.actions.switchProfile" => match &args {
                Some(a) => self.switch_profile(a["name"].as_str()),
                None => self.pick_profile(crate::i18n::t("Escolha o perfil"), cmd, true),
            },
            "workbench.profiles.actions.deleteProfile" => match args.as_ref().and_then(|a| a["name"].as_str()) {
                Some(name) => self.ask_delete_profile(name),
                None if rustide_config::paths::profiles().is_empty() => self.status(crate::i18n::t("Só há o perfil padrão")),
                None => self.pick_profile(crate::i18n::t("Escolha o perfil a apagar"), cmd, false),
            },
            "workbench.profiles.actions.createProfile" => match args.as_ref().and_then(|a| a["from"].as_str()) {
                Some(from) => {
                    self.dialog = Some(super::Dialog::Input {
                        title: crate::i18n::t("Nome do perfil").into(),
                        value: String::new(),
                        action: format!("newProfile:{from}"),
                        target: PathBuf::new(),
                    })
                }
                None => {
                    let item = |label: &'static str, from: &str| PickItem {
                        label: crate::i18n::t(label).into(),
                        detail: String::new(),
                        action: Action::Run(cmd.into(), Some(serde_json::json!({ "from": from }))),
                    };
                    self.open_picker(crate::i18n::t("Criar um perfil..."), vec![item("Começar com o que está em uso", "copy"), item("Começar vazio", "empty")]);
                }
            },
            "workbench.profiles.actions.exportProfile" => self.profile_file_dialog(true),
            "workbench.profiles.actions.importProfile" => self.profile_file_dialog(false),
            "_extHost.openUrl" => {
                if let Some(url) = args.as_ref().and_then(|a| a.as_str()) {
                    ctx.open_url(eframe::egui::OpenUrl::new_tab(url));
                }
            }
            c if c.starts_with("_extHost.cancel:") => {
                if let Some(h) = &self.ext_host {
                    h.notify("cancelProgress", serde_json::json!({ "id": &c["_extHost.cancel:".len()..] }));
                }
            }
            // A click on an item extensions put in the status bar.
            c if c.starts_with("_extHost.status:") => {
                let id = &c["_extHost.status:".len()..];
                let item = self.ext_host.as_ref().and_then(|h| h.status_items.iter().find(|s| s.id == id).cloned());
                if let Some((s, cmd)) = item.and_then(|s| s.command.clone().map(|c| (s, c))) {
                    let args = s.args.as_array().filter(|a| !a.is_empty()).map(|_| s.args.clone());
                    self.actions.push(Action::Run(cmd, args));
                }
            }
            c if self.wsl_command(c, args.as_ref()) => {}
            c if self.ssh_command(c, args.as_ref()) => {}
            c if self.container_command(c, args.as_ref()) => {}
            c if self.sync_command(c) => {}
            other if self.is_ext_command(other) => {
                if let Some(h) = self.ext_host.as_mut() {
                    h.execute(other, args);
                }
            }
            other => self.status(&crate::tf!("O comando '{other}' não existe", "Command '{other}' not found")),
        }
    }

    fn run_command_line(&self) -> Option<String> {
        let d = self.active_doc_id().and_then(|id| self.docs.get(&id))?;
        let p = d.path.as_ref()?.to_string_lossy().into_owned();
        let linux = self.far_place().is_some();
        Some(match d.language.as_str() {
            "rust" => "cargo run".into(),
            "rattle" | "antt" => super::rattle::command(Path::new(&p), cfg!(windows) && !linux)?,
            "python" if linux => format!("python3 \"{p}\""),
            "python" => format!("python \"{p}\""),
            "javascript" => format!("node \"{p}\""),
            "typescript" => format!("npx tsx \"{p}\""),
            "go" => format!("go run \"{p}\""),
            "shellscript" => format!("bash \"{p}\""),
            "powershell" => format!("& \"{p}\""),
            _ => return None,
        })
    }

    /// Tasks from `.vscode/tasks.json` (`label`, `command`, `args`, `group`), plus detected
    /// ones (cargo, npm scripts) like VS Code's task providers.
    fn git_command(&mut self, cmd: &str, args: Option<Value>) {
        let path = arg_path(&args, "path");
        match cmd {
            "git.init" => {
                if let Some(f) = self.folder.clone() {
                    if let Err(e) = rustide_git::init(&f) {
                        self.notify(Severity::Error, &crate::tf!("Não deu para criar o repositório: {e}", "Couldn't create the repository: {e}"));
                    }
                    self.scm.open(&f, &self.settings);
                }
            }
            "git.refresh" => self.scm.request_refresh(),
            "git.commit" => {
                let msg = self.scm.message.trim().to_string();
                if msg.is_empty() {
                    self.notify(Severity::Warning, crate::i18n::t("Escreva a mensagem do commit."));
                    self.view = View::Scm;
                    self.sidebar_visible = true;
                    return;
                }
                if !self.scm.status.merge.is_empty() {
                    self.notify(Severity::Warning, crate::i18n::t("Resolva os arquivos em conflito antes do commit."));
                    return;
                }
                // Nothing staged: everything goes in, new files too.
                let all: Vec<PathBuf> =
                    if self.scm.status.staged.is_empty() { self.scm.status.changes.iter().map(|c| c.path.clone()).collect() } else { Vec::new() };
                self.scm.message.clear();
                self.scm.run_op("commit", move |r| {
                    if !all.is_empty() {
                        r.stage(&all)?;
                    }
                    r.commit(&msg, false)
                });
            }
            "git.stage" => {
                if let Some(p) = path.clone().filter(|p| self.scm.status.merge.iter().any(|c| c.path == *p)) {
                    self.stage_solved(vec![p]);
                } else if let Some(p) = path {
                    self.scm.run_op("add", move |r| r.stage(&[p]).map(|_| String::new()));
                }
            }
            "git.unstage" => {
                if let Some(p) = path {
                    self.scm.run_op("reset", move |r| r.unstage(&[p]).map(|_| String::new()));
                }
            }
            "git.stageAll" if args.as_ref().is_some_and(|a| a["merge"] == true) => {
                let ps = self.scm.status.merge.iter().map(|c| c.path.clone()).collect();
                self.stage_solved(ps);
            }
            "git.stageAll" => {
                let ps: Vec<PathBuf> = self.scm.status.changes.iter().map(|c| c.path.clone()).collect();
                self.scm.run_op("add", move |r| r.stage(&ps).map(|_| String::new()));
            }
            "git.unstageAll" => {
                let ps: Vec<PathBuf> = self.scm.status.staged.iter().map(|c| c.path.clone()).collect();
                self.scm.run_op("reset", move |r| r.unstage(&ps).map(|_| String::new()));
            }
            "git.pull" => self.scm.run_op("pull", |r| r.pull()),
            "git.push" => self.scm.run_op("push", |r| r.push()),
            "git.fetch" => self.scm.run_op("fetch", |r| r.fetch()),
            "git.sync" => self.scm.run_op("pull+push", |r| {
                let a = r.pull()?;
                let b = r.push()?;
                Ok(a + &b)
            }),
            "git.checkout" => {
                let mut items: Vec<PickItem> = self
                    .scm
                    .branches
                    .iter()
                    .map(|b| PickItem { label: b.clone(), detail: String::new(), action: Action::Run("git.checkoutTo".into(), Some(Value::String(b.clone()))) })
                    .collect();
                items.insert(
                    0,
                    PickItem { label: crate::i18n::t("+ Criar branch...").into(), detail: String::new(), action: Action::Run("git.branch".into(), None) },
                );
                for b in self.scm.repo().map(|r| r.remote_branches()).unwrap_or_default() {
                    let detail = crate::i18n::t("no servidor").into();
                    items.push(PickItem { label: b.clone(), detail, action: Action::Run("git.checkoutRemote".into(), Some(Value::String(b))) });
                }
                self.open_picker(crate::i18n::t("Escolha o branch ou tag"), items);
            }
            "git.checkoutTo" => {
                if let Some(Value::String(b)) = args {
                    self.scm.run_op("checkout", move |r| r.checkout(&b).map(|_| String::new()));
                }
            }
            "git.stash" => {
                self.dialog = Some(super::Dialog::Input {
                    title: crate::i18n::t("Mensagem do stash (opcional)").into(),
                    value: String::new(),
                    action: "gitStash".into(),
                    target: PathBuf::new(),
                })
            }
            "git.stashPop" | "git.stashApply" | "git.stashDrop" => {
                let op = &cmd["git.stash".len()..].to_lowercase();
                let list = self.scm.repo().map(|r| r.stash_list()).unwrap_or_default();
                if list.is_empty() {
                    self.notify(Severity::Info, crate::i18n::t("Não há nenhum stash."));
                    return;
                }
                let items = list
                    .into_iter()
                    .map(|(i, m)| PickItem {
                        label: m,
                        detail: format!("stash@{{{i}}}"),
                        action: Action::Run("git.stashOp".into(), Some(serde_json::json!({ "op": op, "index": i }))),
                    })
                    .collect();
                let title = match op.as_str() {
                    "pop" => crate::i18n::t("Escolha o stash para recuperar e apagar"),
                    "apply" => crate::i18n::t("Escolha o stash para aplicar"),
                    _ => crate::i18n::t("Escolha o stash para apagar"),
                };
                self.open_picker(title, items);
            }
            "git.stashOp" => {
                if let Some(a) = args {
                    let op = a["op"].as_str().unwrap_or("").to_string();
                    let i = a["index"].as_u64().unwrap_or(0) as usize;
                    self.scm.run_op("stash", move |r| r.stash(&op, i));
                }
            }
            "git.merge" => {
                let current = self.scm.status.branch.clone();
                let items = self
                    .scm
                    .branches
                    .iter()
                    .filter(|b| **b != current)
                    .map(|b| PickItem {
                        label: b.clone(),
                        detail: format!("em {current}"),
                        action: Action::Run("git.mergeFrom".into(), Some(Value::String(b.clone()))),
                    })
                    .collect();
                self.open_picker(crate::i18n::t("Escolha o branch para mesclar"), items);
            }
            "git.mergeFrom" => {
                if let Some(Value::String(b)) = args {
                    self.scm.run_op("merge", move |r| r.merge(&b));
                }
            }
            "git.mergeAbort" => self.scm.run_op("merge --abort", |r| r.merge_abort()),
            "git.blame.toggleEditorDecoration" => {
                let on = self.settings.bool("git.blame.editorDecoration.enabled", true);
                let _ = self.settings.set_user("git.blame.editorDecoration.enabled", Value::Bool(!on));
                self.status(if on { crate::i18n::t("Blame da linha escondido") } else { crate::i18n::t("Blame da linha visível") });
            }
            "git.branch" => {
                self.dialog = Some(super::Dialog::Input {
                    title: crate::i18n::t("Nome do branch").into(),
                    value: String::new(),
                    action: "gitBranch".into(),
                    target: PathBuf::new(),
                })
            }
            "git.openChange" => {
                if let (Some(p), Some(repo)) = (path, self.scm.repo()) {
                    // Staged: HEAD against the index. Otherwise the index (or HEAD) against the file.
                    let staged = args.as_ref().map(|a| a["staged"] == true).unwrap_or(false);
                    let head = repo.show_head(&p).unwrap_or_default();
                    let (old, new, left, right) = if staged {
                        (head, repo.show_index(&p).unwrap_or_default(), "HEAD", crate::i18n::t("Preparado"))
                    } else {
                        let base = repo.show_index(&p).unwrap_or(head);
                        (base, std::fs::read_to_string(&p).unwrap_or_default(), crate::i18n::t("Preparado / HEAD"), crate::i18n::t("Arquivo atual"))
                    };
                    self.open_diff(&p, &old, &new, left, right);
                }
            }
            _ => self.status(&crate::tf!("O comando '{cmd}' não existe", "Command '{cmd}' not found")),
        }
    }
}
