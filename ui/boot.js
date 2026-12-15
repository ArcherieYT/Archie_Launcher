(async () => {
  const T = window.__TAURI__;
  const internals = window.__TAURI_INTERNALS__;
  const invoke = (T && T.core && T.core.invoke) ? T.core.invoke.bind(T.core) : (internals && internals.invoke ? internals.invoke.bind(internals) : null);
  const fail = (msg) => {
    const overlay = document.getElementById('bootOverlay');
    if (overlay) overlay.remove();
    const view = document.getElementById('view');
    if (view) view.innerHTML = `<div class="page"><div class="empty-state panel"><div class="empty-icon"><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><circle cx="12" cy="12" r="9.5"/><line x1="12" y1="8" x2="12" y2="12"/><line x1="12" y1="16" x2="12.01" y2="16"/></svg></div><h3 class="empty-title">Archie Launcher can't connect to its Rust backend</h3><p class="empty-text">${String(msg || '').replace(/[<>&]/g, '')}</p></div></div>`;
  };
  if (!invoke) {
    fail('This page must be opened through the Archie Launcher desktop app.');
    return;
  }
  try {
    const boot = await invoke('get_bootstrap');
    window.__ARCHIE__ = { invoke, boot, mode: boot.mode, version: boot.version };
    const themePref = (boot.settings && boot.settings.theme) || 'system';
    const useDark = themePref === 'dark' || (themePref === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches);
    document.documentElement.dataset.theme = useDark ? 'dark' : 'light';
    document.documentElement.dataset.mode = boot.mode || 'launcher';
    const src = boot.mode === 'installer' ? 'installer.js' : 'app.js';
    const script = document.createElement('script');
    script.src = src;
    script.onerror = () => fail('Could not load ' + src);
    document.body.appendChild(script);
  } catch (err) {
    fail(err && (err.message || err.error) ? (err.message || err.error) : String(err));
  }
})();
