/* Archie Launcher — installer mode (runs when the exe is started as *Setup.exe or with --installer) */
(() => {
  'use strict';
  const invoke = window.__ARCHIE__.invoke;
  const T = window.__TAURI__;
  const root = document.getElementById('installerRoot');
  const appShell = document.getElementById('app');
  const bootOverlay = document.getElementById('bootOverlay');
  const savedTheme = ((window.__ARCHIE__ && window.__ARCHIE__.boot && window.__ARCHIE__.boot.settings && window.__ARCHIE__.boot.settings.theme) || 'system');
  const themeQuery = window.matchMedia('(prefers-color-scheme: dark)');
  const applyInstallerTheme = () => {
    const eff = savedTheme === 'system' ? (themeQuery.matches ? 'dark' : 'light') : (savedTheme === 'dark' ? 'dark' : 'light');
    document.documentElement.dataset.theme = eff;
  };
  applyInstallerTheme();
  if (themeQuery.addEventListener) themeQuery.addEventListener('change', () => { if (savedTheme === 'system') applyInstallerTheme(); });
  if (bootOverlay) bootOverlay.remove();
  if (appShell) appShell.hidden = true;
  if (root) root.hidden = false;
  document.body.classList.add('installer-mode');

  const esc = v => String(v ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const fmtBytes = n => {
    n = Number(n || 0);
    if (n >= 1e9) return (n / 1e9).toFixed(2) + ' GB';
    if (n >= 1e6) return (n / 1e6).toFixed(1) + ' MB';
    if (n >= 1e3) return Math.round(n / 1e3) + ' KB';
    return n + ' B';
  };
  const errMsg = e => (typeof e === 'string' ? e : (e && (e.message || e.error)) || String(e || 'Something went wrong.'));
  const icon = (name) => {
    const paths = {
      check: '<polyline points="20 6 9 17 4 12"/>',
      checkCircle: '<circle cx="12" cy="12" r="9.5"/><path d="m8.5 12.2 2.4 2.4 4.6-5"/>',
      x: '<path d="M18 6 6 18M6 6l12 12"/>',
      folder: '<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>',
      alert: '<circle cx="12" cy="12" r="9.5"/><line x1="12" y1="8" x2="12" y2="12"/><line x1="12" y1="16" x2="12.01" y2="16"/>',
      sparkles: '<path d="m12 3 1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9L12 3z"/><path d="m19 16 .8 2.2L22 19l-2.2.8L19 22l-.8-2.2L16 19l2.2-.8L19 16z"/>',
      download: '<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/>',
      globe: '<circle cx="12" cy="12" r="9.5"/><path d="M2.5 12h19"/><path d="M12 2.5a14.5 14.5 0 0 1 0 19 14.5 14.5 0 0 1 0-19z"/>'
    };
    return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths[name] || paths.alert}</svg>`;
  };

  let info = null;
  let installResult = null;
  let currentStep = 1;
  let busy = false;
  let installDeps = true;

  function shellHtml(step, mainHtml) {
    const steps = [
      [1, 'Welcome', 'Install the launcher'],
      [2, 'Installing', 'Launcher & dependencies'],
      [3, 'Finished', 'Ready to launch']
    ];
    return `<div class="installer-shell">
      <aside class="inst-side">
        <div class="inst-brand">
          <img src="assets/logo.png" alt="Archie">
          <div><strong><span>Archie</span><span>Launcher</span></strong><small>Setup</small></div>
        </div>
        <ol class="inst-steps">
          ${steps.map(([n, title, sub]) => `<li class="${n === step ? 'active' : n < step ? 'done' : ''}"><span class="num">${n < step ? '✓' : n}</span><div><b>${title}</b><small>${sub}</small></div></li>`).join('')}
        </ol>
        <div class="inst-side-foot"><span class="status-dot"></span> Personal build · v${esc((window.__ARCHIE__ && window.__ARCHIE__.version) || '0.1.0')}</div>
      </aside>
      <main class="inst-main" id="instMain">${mainHtml}</main>
    </div>`;
  }

  function setStep(step, mainHtml) {
    currentStep = step;
    root.innerHTML = shellHtml(step, mainHtml);
  }

  function renderLoading() {
    setStep(1, `<div class="inst-page"><span class="inst-kicker">Preparing</span><h1>Checking dependencies…</h1><p class="inst-lead"><span class="inst-spinner"></span> Asking Windows what is already installed and fetching package sizes.</p></div>`);
  }

  function renderError(message) {
    setStep(1, `<div class="inst-page"><span class="inst-kicker">Setup</span><h1>Couldn't start setup</h1><p class="inst-lead">${esc(message)}</p><div class="inst-actions"><button class="btn" data-action="cancel">Close</button><button class="btn primary" data-action="retry-load">Try again</button></div></div>`);
  }

  function depRowHtml(d, mode = 'list') {
    const required = !!d.required || d.id === 'sevenzip';
    const status = d.installed ? 'Already installed' : (required ? 'Required' : 'Will install');
    const rowCls = d.installed ? 'ok' : '';
    const statusCls = d.installed ? 'ok' : '';
    return `<div class="inst-dep-row ${rowCls}" data-dep-id="${esc(d.id)}" data-dep-name="${esc(d.name)}" data-required="${required}">
      <span class="inst-dep-dot"></span>
      <div class="inst-dep-info"><strong>${esc(d.name)}</strong><small>${esc(d.detail || '')}</small></div>
      <span class="inst-dep-size" data-role="size">${fmtBytes(d.size_bytes)}</span>
      <span class="inst-dep-status ${statusCls}" data-role="status">${status}</span>
    </div>`;
  }

  function depTotalHtml(checked) {
    const deps = info.dependencies || [];
    if (checked) {
      return {
        label: 'Total dependency storage',
        value: fmtBytes(info.total_bytes || 0),
        sub: info.missing_bytes
          ? fmtBytes(info.missing_bytes) + ' to download · ' + fmtBytes(Math.max(0, (info.total_bytes || 0) - (info.missing_bytes || 0))) + ' already installed'
          : 'Everything already installed on this PC'
      };
    }
    const req = deps.find(d => d.required || d.id === 'sevenzip');
    const missing = req && !req.installed ? req.size_bytes : 0;
    return {
      label: '7-Zip only — other runtimes skipped',
      value: missing ? fmtBytes(missing) : 'Already installed',
      sub: missing ? '7-Zip is required to extract game archives — one administrator prompt' : '7-Zip is already installed on this PC'
    };
  }

  function renderExistingPrompt() {
    setStep(1, `<div class="inst-page">
      <span class="inst-kicker">Existing install found</span>
      <h1>Want to remove the old Archie Launcher?</h1>
      <p class="inst-lead">Archie Launcher is already installed at <b>${esc((info && info.install_dir) || '')}</b>. Removing the old copy deletes its launcher files and shortcuts so this version installs cleanly. Your settings, games folder, custom games, playtime and game files are kept.</p>
      <div class="inst-error" id="instError" hidden></div>
      <div class="inst-actions">
        <button class="btn inst-cancel" type="button" data-action="keep-old">No, close setup</button>
        <button class="btn primary lg" type="button" data-action="remove-old" id="removeOldBtn">${icon('checkCircle')} Yes, remove old</button>
      </div>
    </div>`);
  }

  function renderWelcome() {
    const deps = info.dependencies || [];
    const totals = depTotalHtml(installDeps);
    const main = `<div class="inst-page">
      <span class="inst-kicker">Welcome</span>
      <h1>Install Archie Launcher</h1>
      <p class="inst-lead">A sleek, fast launcher for your games. Light on memory, built in Rust, and tuned for maximum download speed.</p>

      <div class="inst-path"><span>Launcher install location</span><b>${esc(info.install_dir || '')}</b></div>

      <label class="inst-dep-toggle">
        <input type="checkbox" id="depCheck" ${installDeps ? 'checked' : ''}>
        <span class="inst-checkbox">${icon('check')}</span>
        <span class="inst-dep-copy"><strong>Install all dependencies</strong><small>Everything games commonly need to run. 7-Zip is always installed because every game archive needs it to extract — missing runtimes need a Windows administrator prompt.</small></span>
      </label>

      <div class="inst-deps${installDeps ? '' : ' dim'}" id="depList">${deps.map(d => depRowHtml(d)).join('')}</div>

      <div class="inst-total">
        <span id="depTotalLabel">${esc(totals.label)}</span>
        <span><b id="depTotalValue">${esc(totals.value)}</b><small id="depTotalSub">${esc(totals.sub)}</small></span>
      </div>

      <div class="inst-error" id="instError" hidden></div>
      <div class="inst-actions">
        <button class="btn inst-cancel" type="button" data-action="cancel">Cancel</button>
        <button class="btn primary lg" type="button" data-action="install" id="installBtn">${icon('download')} Install now</button>
      </div>
    </div>`;
    setStep(1, main);
  }

  function renderProgressShell() {
    const deps = (info.dependencies || []).filter(d => !d.installed && (installDeps || d.required || d.id === 'sevenzip'));
    const logHtml = deps.length ? `<div class="inst-log" id="instLog">${deps.map(d => `<div class="inst-dep-row" data-dep-id="${esc(d.id)}">
        <span class="inst-dep-dot"></span>
        <div class="inst-dep-info"><strong>${esc(d.name)}</strong><small data-role="detail">Waiting…</small></div>
        <span class="inst-dep-status" data-role="status">Queued</span>
      </div>`).join('')}</div>` : '';
    setStep(2, `<div class="inst-page">
      <span class="inst-kicker">Installing</span>
      <h1 id="instProgTitle">Installing Archie Launcher…</h1>
      <p class="inst-lead" id="instProgMsg">Preparing the install folder.</p>
      <div class="inst-progress"><i id="instProgFill" style="width:2%"></i></div>
      <div class="inst-prog-meta"><span id="instProgPct">2%</span><span id="instProgDep"></span></div>
      ${logHtml}
      <div class="inst-error" id="instError" hidden></div>
      <div class="inst-actions" id="instProgActions"></div>
    </div>`);
  }

  function applyProgress(p) {
    if (!p) return;
    const title = document.getElementById('instProgTitle');
    const msg = document.getElementById('instProgMsg');
    const fill = document.getElementById('instProgFill');
    const pct = document.getElementById('instProgPct');
    if (title && p.phase === 'dependency_install') title.textContent = 'Installing dependencies…';
    if (title && p.phase === 'installed') title.textContent = 'Installation complete';
    if (msg && p.message) msg.textContent = p.message;
    if (typeof p.progress === 'number') {
      const v = Math.max(2, Math.min(100, p.progress));
      if (fill) fill.style.width = v.toFixed(1) + '%';
      if (pct) pct.textContent = Math.round(v) + '%';
    }
    if (p.dependency_id) {
      const row = root.querySelector(`.inst-dep-row[data-dep-id="${CSS.escape(p.dependency_id)}"]`);
      if (row) {
        const statusEl = row.querySelector('[data-role="status"]');
        const detailEl = row.querySelector('[data-role="detail"]');
        if (p.phase === 'dependency_download') {
          row.classList.add('downloading');
          const total = p.bytes_total || 0, done = p.bytes_done || 0;
          const pctDep = total > 0 ? Math.min(100, Math.round(done / total * 100)) : 0;
          if (statusEl) statusEl.textContent = `Downloading ${pctDep}%`;
          if (detailEl) detailEl.textContent = total > 0 ? `${fmtBytes(done)} of ${fmtBytes(total)}` : 'Downloading…';
        } else if (p.phase === 'dependency_install') {
          row.classList.remove('downloading', 'ok', 'fail');
          row.classList.add('downloading');
          if (statusEl) statusEl.textContent = 'Installing…';
          if (detailEl) detailEl.textContent = 'Approve the Windows prompt';
        } else if (p.phase === 'dependency_done') {
          row.classList.remove('downloading', 'fail');
          row.classList.add('ok');
          if (statusEl) statusEl.textContent = 'Installed';
          if (detailEl) detailEl.textContent = 'Done';
        } else if (p.phase === 'dependency_failed') {
          row.classList.remove('downloading', 'ok');
          row.classList.add('fail');
          if (statusEl) statusEl.textContent = 'Failed';
          if (detailEl) detailEl.textContent = p.message || 'Installer failed';
        }
      }
    }
    if (p.phase === 'dependencies_done') {
      root.querySelectorAll('.inst-dep-row.downloading').forEach(row => {
        row.classList.remove('downloading');
        row.classList.add('ok');
        const statusEl = row.querySelector('[data-role="status"]');
        if (statusEl && /Installing|Downloading|Queued/.test(statusEl.textContent)) statusEl.textContent = 'Done';
      });
    }
  }

  function outcomeRowClass(status) {
    if (status === 'installed' || status === 'already') return 'ok';
    if (status === 'failed') return 'fail';
    return '';
  }

  function renderFolder() {
    const res = installResult || { dependencies: [] };
    const deps = res.dependencies || [];
    const installed = deps.filter(d => d.status === 'installed').length;
    const already = deps.filter(d => d.status === 'already').length;
    const failed = deps.filter(d => d.status === 'failed');
    const skipped = deps.filter(d => d.status === 'skipped').length;
    const depSummaryParts = [];
    if (installed) depSummaryParts.push(`${installed} installed`);
    if (already) depSummaryParts.push(`${already} already present`);
    if (skipped) depSummaryParts.push(`${skipped} skipped`);
    if (failed.length) depSummaryParts.push(`${failed.length} failed`);
    const depSummary = installDeps ? (depSummaryParts.length ? depSummaryParts.join(' · ') : 'none needed') : 'skipped';
    const failedHtml = failed.length ? failed.map(f => `<div class="inst-summary-row bad">${icon('alert')}<span><strong>${esc(f.name)}</strong> — ${esc(f.message || 'did not install')}</span></div>`).join('') : '';

    const main = `<div class="inst-page">
      <span class="inst-kicker">Finished</span>
      <h1>You're all set</h1>
      <p class="inst-lead">Archie Launcher is installed. When you open it, choose your games folder before installing any AnkerGames titles — Archie never creates a folder for you, so you can point it at a folder you've already excluded from Windows Defender. Steam games are detected automatically.</p>

      <div class="inst-summary">
        <div class="inst-summary-row">${icon('checkCircle')}<span><strong>Archie Launcher</strong> installed to ${esc(res.install_dir || info.install_dir || '')}</span></div>
        <div class="inst-summary-row${failed.length ? ' warn' : ''}">${icon(failed.length ? 'alert' : 'checkCircle')}<span><strong>Dependencies</strong> — ${esc(depSummary)}</span></div>
        ${failedHtml}
      </div>

      <div class="inst-error" id="instError" hidden></div>
      <div class="inst-actions">
        <button class="btn primary lg" type="button" data-action="finish" id="finishBtn">${icon('sparkles')} Finish &amp; launch</button>
      </div>
    </div>`;
    setStep(3, main);
  }

  function showError(id, message) {
    const el = document.getElementById(id);
    if (!el) return;
    el.textContent = message;
    el.hidden = !message;
  }

  async function loadDependencies() {
    renderLoading();
    try {
      info = await invoke('installer_dependencies');
      if (info.existing_install) renderExistingPrompt();
      else renderWelcome();
    } catch (err) {
      renderError(errMsg(err));
    }
  }

  async function removeOldInstall() {
    const btn = document.getElementById('removeOldBtn');
    if (btn) { btn.disabled = true; btn.innerHTML = `<span class="inst-spinner"></span> Removing old files…`; }
    showError('instError', '');
    try {
      await invoke('installer_remove_old');
      info.existing_install = false;
      renderWelcome();
    } catch (err) {
      if (btn) { btn.disabled = false; btn.innerHTML = `${icon('checkCircle')} Yes, remove old`; }
      showError('instError', errMsg(err));
    }
  }

  async function beginInstall() {
    if (busy || !info) return;
    busy = true;
    installDeps = !!(document.getElementById('depCheck') && document.getElementById('depCheck').checked);
    renderProgressShell();
    try {
      const res = await invoke('installer_install', { installDependencies: installDeps });
      installResult = res || { dependencies: [] };
      // Mark rows from final results too
      applyProgress({ phase: 'installed', progress: 100, message: 'Installation complete' });
      busy = false;
      renderFolder();
    } catch (err) {
      busy = false;
      const msg = errMsg(err);
      const actions = document.getElementById('instProgActions');
      if (actions) actions.innerHTML = `<button class="btn" type="button" data-action="back">Back</button><button class="btn primary" type="button" data-action="retry-install">${icon('download')} Try again</button>`;
      showError('instError', msg);
      const title = document.getElementById('instProgTitle');
      if (title) title.textContent = 'Installation failed';
    }
  }

  async function finishInstall() {
    if (busy) return;
    busy = true;
    const btn = document.getElementById('finishBtn');
    if (btn) { btn.disabled = true; btn.innerHTML = `<span class="inst-spinner"></span> Launching…`; }
    showError('instError', '');
    try {
      await invoke('installer_finish');
    } catch (err) {
      busy = false;
      if (btn) { btn.disabled = false; btn.innerHTML = `${icon('sparkles')} Finish &amp; launch`; }
      showError('instError', errMsg(err));
    }
  }

  root.addEventListener('click', e => {
    const el = e.target.closest('[data-action]');
    if (!el) return;
    const action = el.dataset.action;
    if (action === 'cancel') { invoke('installer_cancel').catch(() => {}); return; }
    if (action === 'keep-old') { invoke('installer_cancel').catch(() => {}); return; }
    if (action === 'remove-old') { removeOldInstall(); return; }
    if (action === 'retry-load') { loadDependencies(); return; }
    if (action === 'install') { beginInstall(); return; }
    if (action === 'finish') { finishInstall(); return; }
    if (action === 'back') { busy = false; renderWelcome(); return; }
    if (action === 'retry-install') { busy = false; beginInstall(); return; }
  });
  root.addEventListener('change', e => {
    if (e.target && e.target.id === 'depCheck') {
      installDeps = e.target.checked;
      const list = document.getElementById('depList');
      if (list) list.classList.toggle('dim', !installDeps);
      const totals = depTotalHtml(installDeps);
      const label = document.getElementById('depTotalLabel');
      const value = document.getElementById('depTotalValue');
      const sub = document.getElementById('depTotalSub');
      if (label) label.textContent = totals.label;
      if (value) value.textContent = totals.value;
      if (sub) sub.textContent = totals.sub;
    }
  });
  if (T && T.event && T.event.listen) {
    T.event.listen('installer://progress', e => applyProgress(e.payload)).catch(() => {});
  }

  loadDependencies();
})();
