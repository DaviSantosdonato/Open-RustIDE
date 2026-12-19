const vscode = require('vscode');
exports.activate = (ctx) => {
  ctx.subscriptions.push(vscode.window.registerWebviewViewProvider('exemplo.notas', {
    resolveWebviewView(view) {
      view.webview.options = { enableScripts: true };
      view.webview.html = `<!DOCTYPE html><html><body style="padding:10px">
<h3 style="margin:0 0 8px">Notas rápidas</h3><textarea id="t" style="width:100%;height:90px">lembrar de revisar o renomear</textarea>
<p id="s" style="opacity:.7">esperando…</p>
<script>
const api = acquireVsCodeApi();
window.addEventListener('message', (e) => { document.getElementById('s').textContent = 'a extensão respondeu: ' + e.data.eco; api.postMessage({ confirmou: e.data.eco }); });
api.postMessage({ pronto: true });
</script></body></html>`;
      view.webview.onDidReceiveMessage((m) => {
        if (m.pronto) view.webview.postMessage({ eco: 'oi da barra lateral' });
        if (m.confirmou) vscode.window.setStatusBarMessage('painel ok: ' + m.confirmou);
      });
    },
  }));
};
