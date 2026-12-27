/* Archie Launcher — real desktop app frontend (Tauri + Rust backend) */
(() => {
  'use strict';

  const ARCHIE = window.__ARCHIE__ || {};
  const invoke = (cmd, args) => window.__ARCHIE__.invoke(cmd, args || {});
  const errMsg = e => (typeof e === 'string' ? e : (e && (e.message || e.error)) || String(e || 'Something went wrong.'));

  let DATA = { meta: { total: 0, synced_at: null }, home: {}, games: [] };
  let GAMES = [];
  let BY_ID = new Map();
  let SEARCH = new Map();
  let STEAM_BY_APP = new Map();
  let visibleGames = [];
  let syncedLabel = fmtDate(Date.now());
  const LS = 'archie-launcher-v1:';
  const $view = document.getElementById('view');
  const $toasts = document.getElementById('toasts');
  const $modal = document.getElementById('modalRoot');
  let lastScrollAt = 0;
  $view.addEventListener('scroll', () => { lastScrollAt = performance.now(); }, { passive: true });
  const isScrolling = () => performance.now() - lastScrollAt < 350;

  /* ---------------- helpers ---------------- */
  const esc = v => String(v ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const fmtNum = n => Number(n || 0).toLocaleString('en-AU');
  const store = {
    get(k, d) { try { const v = localStorage.getItem(LS + k); return v == null ? d : JSON.parse(v); } catch { return d; } },
    set(k, v) { try { localStorage.setItem(LS + k, JSON.stringify(v)); } catch {} },
    clearAll() { try { Object.keys(localStorage).filter(k => k.startsWith(LS)).forEach(k => localStorage.removeItem(k)); } catch {} }
  };
  function fmtSizeGB(gb) {
    if (gb == null || isNaN(gb)) return '—';
    if (gb >= 1) {
      const digits = gb >= 100 ? 0 : gb >= 10 ? 1 : 2;
      return Number(gb).toFixed(digits).replace(/\.0+$/, '') + ' GB';
    }
    return Math.max(1, Math.round(gb * 1024)) + ' MB';
  }
  function fmtBytes(n) {
    n = Number(n || 0);
    if (n >= 1e9) return (n / 1e9).toFixed(n >= 1e10 ? 1 : 2).replace(/\.0+$/, '') + ' GB';
    if (n >= 1e6) return Math.round(n / 1e6) + ' MB';
    if (n >= 1e3) return Math.round(n / 1e3) + ' KB';
    return Math.round(n) + ' B';
  }
  function fmtPlaytime(m) {
    m = Number(m || 0);
    if (!m) return 'Not played yet';
    if (m < 60) return `${m} min played`;
    const h = Math.floor(m / 60), r = m % 60;
    return r ? `${h}h ${r}m played` : `${h}h played`;
  }
  function fmtDate(iso) {
    const d = iso instanceof Date ? iso : new Date(iso);
    if (isNaN(d)) return iso ? String(iso) : '—';
    return d.toLocaleDateString('en-AU', { day: 'numeric', month: 'short', year: 'numeric' });
  }
  const truncate = (s, n) => { s = String(s || ''); return s.length > n ? s.slice(0, n - 1).trimEnd() + '…' : s; };
  const initialOf = t => (String(t || '?').trim().charAt(0) || '?').toUpperCase();
  const yearOf = g => (g.release_date || g.published_at || '').slice(0, 4) || '—';
  const primaryGenre = g => (g.genres && g.genres[0]) || 'PC';

  function stripStep(s) { return String(s || '').replace(/\s+/g, ' ').trim(); }
  function resolveMediaUrl(p) {
    if (!p) return '';
    if (/^(https?:|data:|blob:)/i.test(p)) return p;
    try {
      const core = window.__TAURI__ && window.__TAURI__.core;
      if (core && core.convertFileSrc) return core.convertFileSrc(p);
    } catch (e) {}
    return '';
  }

  /* ---------------- icons ---------------- */
  const ICONS = {
    home: '<path d="M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8"/><path d="M3 10a2 2 0 0 1 .709-1.528l7-5.999a2 2 0 0 1 2.582 0l7 5.999A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
    compass: '<circle cx="12" cy="12" r="9.5"/><polygon points="16.24 7.76 14.12 14.12 7.76 16.24 9.88 9.88 16.24 7.76"/>',
    grid: '<rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/>',
    download: '<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/>',
    settings: '<line x1="4" x2="20" y1="6" y2="6"/><circle cx="9" cy="6" r="2.1"/><line x1="4" x2="20" y1="12" y2="12"/><circle cx="15" cy="12" r="2.1"/><line x1="4" x2="20" y1="18" y2="18"/><circle cx="8" cy="18" r="2.1"/>',
    search: '<circle cx="11" cy="11" r="7"/><path d="m20 20-3.2-3.2"/>',
    sun: '<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.42 1.42M17.65 17.65l1.42 1.42M2 12h2M20 12h2M4.93 19.07l1.42-1.42M17.65 6.35l1.42-1.42"/>',
    moon: '<path d="M20.5 14.5A8.5 8.5 0 1 1 9.5 3.5a7 7 0 0 0 11 11z"/>',
    monitor: '<rect x="2" y="3" width="20" height="14" rx="2"/><line x1="8" y1="21" x2="16" y2="21"/><line x1="12" y1="17" x2="12" y2="21"/>',
    monitorPlay: '<rect x="2" y="3" width="20" height="14" rx="2"/><polygon points="10 7 15 10 10 13 10 7" fill="currentColor" stroke="none"/><line x1="8" y1="21" x2="16" y2="21"/><line x1="12" y1="17" x2="12" y2="21"/>',
    play: '<polygon points="7 4 20 12 7 20 7 4" fill="currentColor" stroke="none"/>',
    pause: '<rect x="6" y="4" width="4" height="16" rx="1" fill="currentColor" stroke="none"/><rect x="14" y="4" width="4" height="16" rx="1" fill="currentColor" stroke="none"/>',
    stopSquare: '<rect x="6" y="6" width="12" height="12" rx="2.2" fill="currentColor" stroke="none"/>',
    x: '<path d="M18 6 6 18M6 6l12 12"/>',
    check: '<polyline points="20 6 9 17 4 12"/>',
    checkCircle: '<circle cx="12" cy="12" r="9.5"/><path d="m8.5 12.2 2.4 2.4 4.6-5"/>',
    chevronLeft: '<polyline points="15 18 9 12 15 6"/>',
    chevronRight: '<polyline points="9 18 15 12 9 6"/>',
    chevronDown: '<polyline points="6 9 12 15 18 9"/>',
    heart: '<path d="M20.8 4.6a5.5 5.5 0 0 0-7.8 0L12 5.6l-1-1a5.5 5.5 0 0 0-7.8 7.8l1 1L12 21l7.8-7.6 1-1a5.5 5.5 0 0 0 0-7.8z"/>',
    folder: '<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>',
    star: '<polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2"/>',
    clock: '<circle cx="12" cy="12" r="9.5"/><polyline points="12 6.5 12 12 15.8 14"/>',
    hardDrive: '<line x1="22" y1="12" x2="2" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><line x1="6" y1="16" x2="6.01" y2="16"/><line x1="10" y1="16" x2="10.01" y2="16"/>',
    cpu: '<rect x="5" y="5" width="14" height="14" rx="2"/><rect x="9" y="9" width="6" height="6"/><path d="M9 2v3M15 2v3M9 19v3M15 19v3M2 9h3M2 15h3M19 9h3M19 15h3"/>',
    gamepad: '<rect x="2" y="6" width="20" height="12" rx="4"/><path d="M6 12h4M8 10v4"/><circle cx="15" cy="12.5" r=".8" fill="currentColor" stroke="none"/><circle cx="17.8" cy="10.5" r=".8" fill="currentColor" stroke="none"/>',
    sparkles: '<path d="m12 3 1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9L12 3z"/><path d="m19 16 .8 2.2L22 19l-2.2.8L19 22l-.8-2.2L16 19l2.2-.8L19 16z"/>',
    trash: '<path d="M3 6h18"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><line x1="10" y1="11" x2="10" y2="17"/><line x1="14" y1="11" x2="14" y2="17"/>',
    refresh: '<path d="M21 12a9 9 0 0 0-15.5-6.3L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 15.5 6.3L21 16"/><path d="M21 21v-5h-5"/>',
    arrowUpDown: '<path d="m3 16 4 4 4-4"/><path d="M7 20V4"/><path d="m21 8-4-4-4 4"/><path d="M17 4v16"/>',
    info: '<circle cx="12" cy="12" r="9.5"/><path d="M12 16v-4"/><path d="M12 8h.01"/>',
    shield: '<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="m9 12 2 2 4-4"/>',
    plus: '<path d="M5 12h14"/><path d="M12 5v14"/>',
    list: '<line x1="8" y1="6" x2="21" y2="6"/><line x1="8" y1="12" x2="21" y2="12"/><line x1="8" y1="18" x2="21" y2="18"/><circle cx="3.5" cy="6" r="1" fill="currentColor" stroke="none"/><circle cx="3.5" cy="12" r="1" fill="currentColor" stroke="none"/><circle cx="3.5" cy="18" r="1" fill="currentColor" stroke="none"/>',
    layoutGrid: '<rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/>',
    zap: '<polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/>',
    users: '<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>',
    globe: '<circle cx="12" cy="12" r="9.5"/><path d="M2.5 12h19"/><path d="M12 2.5a14.5 14.5 0 0 1 0 19 14.5 14.5 0 0 1 0-19z"/>',
    calendar: '<rect x="3" y="4" width="18" height="17" rx="2"/><line x1="16" y1="2" x2="16" y2="6"/><line x1="8" y1="2" x2="8" y2="6"/><line x1="3" y1="10" x2="21" y2="10"/>',
    tag: '<path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z"/><circle cx="7.5" cy="7.5" r=".8" fill="currentColor" stroke="none"/>',
    alert: '<circle cx="12" cy="12" r="9.5"/><line x1="12" y1="8" x2="12" y2="12"/><line x1="12" y1="16" x2="12.01" y2="16"/>',
    image: '<rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="9" cy="9" r="1.6"/><path d="m21 15-5-5L5 21"/>',
    sliders: '<line x1="4" x2="20" y1="6" y2="6"/><circle cx="9" cy="6" r="2.1"/><line x1="4" x2="20" y1="12" y2="12"/><circle cx="15" cy="12" r="2.1"/><line x1="4" x2="20" y1="18" y2="18"/><circle cx="8" cy="18" r="2.1"/>',
    database: '<ellipse cx="12" cy="5" rx="8" ry="3"/><path d="M4 5v6c0 1.66 3.58 3 8 3s8-1.34 8-3V5"/><path d="M4 11v6c0 1.66 3.58 3 8 3s8-1.34 8-3v-6"/>',
    eye: '<path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>',
    eyeOff: '<path d="M9.88 9.88a3 3 0 1 0 4.24 4.24"/><path d="M10.73 5.08A10.43 10.43 0 0 1 12 5c7 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68"/><path d="M6.61 6.61A13.526 13.526 0 0 0 2 12s3 7 10 7a9.74 9.74 0 0 0 5.39-1.61"/><line x1="2" x2="22" y1="2" y2="22"/>'
  };
  function iconInner(name) {
    return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name] || ICONS.info}</svg>`;
  }
  function svg(name) { return `<span class="ico">${iconInner(name)}</span>`; }

  /* ---------------- defaults & state ---------------- */
  const DEFAULT_SETTINGS = {
    theme: 'system', compact: false, lowPerf: false,
    installPath: '',
    concurrent: 2, limit: 0, deleteArchive: true, fastInstall: true,
    scanSteam: true, installRuntimes: true, autoDetectExe: true,
    pauseWhilePlaying: true, closeToTray: true, startMinimized: false, startWithOs: false, notifications: true
  };
  const state = {
    route: { name: 'home' },
    settings: Object.assign({}, DEFAULT_SETTINGS),
    favorites: new Set(store.get('favorites', [])),
    installed: [],
    ankerRaw: [],
    steamRaw: [],
    customRaw: [],
    hiddenRaw: [],
    hidden: [],
    library: { root: '', ready: false, configured: false },
    pendingInstall: null,
    gameEditor: null,
    downloads: new Map(),
    history: [],
    store: { query: '', genre: 'All', sort: 'popular', limit: 36 },
    libraryFilter: 'all',
    libraryView: 'grid',
    detailCache: new Map(),
    detailLoading: new Set(),
    auth: { signedIn: false, deviceName: '', expiresAt: '' },
    pairing: null,
    running: new Set(),
    backTarget: '#/store',
    pendingUninstall: null,
    syncing: false,
    updateProgressHandler: null,
    version: '0.2.10'
  };
  const entryKey = e => e.source === 'steam' ? ('s:' + e.steam_app_id) : e.source === 'custom' ? ('c:' + e.custom_id) : ('a:' + e.id);
  const isEntryRunning = e => !!e && state.running.has(entryKey(e));
  const isGameRunning = id => { const e = installedEntry(Number(id)); return !!(e && isEntryRunning(e)); };

  function rebuildInstalled() {
    const anker = (state.ankerRaw || []).map(e => {
      const bg = resolveMediaUrl(e.background || '');
      const out = Object.assign({}, e, { source: 'archie', bytes: e.bytes ?? e.size_bytes ?? 0, catalog_id: e.id });
      if (bg) { out.poster = bg; out.cover = bg; }
      return out;
    });
    const seenIds = new Set(anker.map(e => e.id));
    const seenSteam = new Set();
    const steam = [];
    if (state.settings.scanSteam !== false) {
      for (const s of (state.steamRaw || [])) {
        const appid = String(s.steam_app_id || '');
        if (!appid || seenSteam.has(appid)) continue;
        const cg = STEAM_BY_APP.get(appid);
        const bg = resolveMediaUrl(s.background || '');
        if (cg) {
          if (seenIds.has(cg.id)) { seenSteam.add(appid); continue; }
          if (seenSteam.has('id:' + cg.id)) continue;
          seenSteam.add(appid);
          seenSteam.add('id:' + cg.id);
          seenIds.add(cg.id);
          steam.push(Object.assign({}, s, {
            id: cg.id, catalog_id: cg.id, title: s.title || cg.title,
            poster: bg || s.poster || cg.poster, cover: bg || s.cover || cg.cover || cg.poster,
            source: 'steam', bytes: s.size_bytes ?? s.bytes ?? 0
          }));
        } else {
          seenSteam.add(appid);
          const sid = Number(s.id) || (1000000000 + (Number(appid) || 0));
          steam.push(Object.assign({}, s, {
            id: sid, catalog_id: null, title: s.title || 'Steam game',
            poster: bg || s.poster || `https://cdn.cloudflare.steamstatic.com/steam/apps/${appid}/library_600x900.jpg`,
            cover: bg || s.cover || `https://cdn.cloudflare.steamstatic.com/steam/apps/${appid}/header.jpg`,
            source: 'steam', bytes: s.size_bytes ?? s.bytes ?? 0
          }));
        }
      }
    }
    const custom = (state.customRaw || []).map(c => {
      const bg = resolveMediaUrl(c.background || '');
      return Object.assign({}, c, { source: 'custom', bytes: 0, poster: bg, cover: bg, catalog_id: null });
    });
    const hidden = (state.hiddenRaw || []).map(h => {
      const bg = resolveMediaUrl(h.background || '');
      return Object.assign({}, h, { poster: h.poster || bg || null, cover: h.cover || bg || null });
    });
    state.installed = anker.concat(steam, custom);
    state.hidden = hidden;
  }
  function loadLibraryPayload(payload) {
    if (Array.isArray(payload)) {
      state.ankerRaw = payload;
      state.steamRaw = [];
      state.customRaw = [];
      state.hiddenRaw = [];
    } else if (payload && typeof payload === 'object') {
      state.ankerRaw = Array.isArray(payload.anker) ? payload.anker : (Array.isArray(payload.installed) ? payload.installed : state.ankerRaw);
      state.steamRaw = Array.isArray(payload.steam) ? payload.steam : state.steamRaw;
      state.customRaw = Array.isArray(payload.custom) ? payload.custom : state.customRaw;
      state.hiddenRaw = Array.isArray(payload.hidden) ? payload.hidden : state.hiddenRaw;
      const root = payload.library_root !== undefined ? (payload.library_root || '') : (state.settings.installPath || '');
      state.library = { root, ready: !!payload.library_ready, configured: !!root };
      if (payload.library_root !== undefined) state.settings.installPath = root;
    }
    rebuildInstalled();
  }
  let lastLibrarySig = null;
  let librarySyncing = false;
  const librarySignature = payload => JSON.stringify([
    (payload.anker || []).map(e => [e.id, e.installed_at]),
    (payload.steam || []).map(e => [e.steam_app_id, e.installed_at]),
    (payload.custom || []).map(e => e.custom_id),
    (payload.hidden || []).map(e => e.hidden_key)
  ]);
  async function refreshLibrary() {
    try {
      const payload = await invoke('get_library');
      lastLibrarySig = librarySignature(payload);
      loadLibraryPayload(payload);
      updateChrome();
    } catch (e) { /* keep current list */ }
  }
  async function syncLibraryIfChanged() {
    if (librarySyncing || document.hidden || isScrolling()) return;
    librarySyncing = true;
    try {
      const payload = await invoke('get_library');
      const sig = librarySignature(payload);
      if (sig === lastLibrarySig) return;
      const ae = document.activeElement;
      if (ae && (ae.tagName === 'INPUT' || ae.tagName === 'TEXTAREA')) return;
      lastLibrarySig = sig;
      loadLibraryPayload(payload);
      updateChrome();
      render();
      toast('Library synced with Steam and your games folder', 'refresh', 3200);
    } catch (e) { /* ignore poll errors */ } finally {
      librarySyncing = false;
    }
  }
  function setCatalogueData(payload) {
    DATA = payload && typeof payload === 'object' ? payload : { meta: { total: 0, synced_at: null }, home: {}, games: [] };
    GAMES = Array.isArray(DATA.games) ? DATA.games : [];
    BY_ID = new Map(GAMES.map(g => [g.id, g]));
    SEARCH = new Map(GAMES.map(g => [g.id, [g.title, g.subtitle, g.slug, (g.genres || []).join(' '), g.developer || '', (g.tags || []).join(' ')].join(' ').toLowerCase()]));
    STEAM_BY_APP = new Map(GAMES.filter(g => g.steam_app_id).map(g => [String(g.steam_app_id), g]));
    visibleGames = GAMES.filter(g => !g.nsfw);
    syncedLabel = DATA.meta && DATA.meta.synced_at
      ? fmtDate(new Date(Number(DATA.meta.synced_at) * 1000))
      : (DATA.meta && DATA.meta.synced_through ? fmtDate(DATA.meta.synced_through) : fmtDate(Date.now()));
    rebuildInstalled();
  }
  const isInstalled = id => state.installed.some(e => e.id === id);
  const installedEntry = id => state.installed.find(e => e.id === id);
  const installedSorted = () => [...state.installed].sort((a, b) => (b.last_played_at || b.installed_at || 0) - (a.last_played_at || a.installed_at || 0));
  const totalLibraryBytes = () => state.installed.reduce((s, e) => s + (e.bytes || (BY_ID.get(e.id)?.size_gb || 0) * 1e9), 0);
  const totalPlayMinutes = () => state.installed.reduce((s, e) => s + (e.playtime_minutes || 0), 0);
  const getActiveJobForGame = gameId => [...state.downloads.values()].find(j => j.gameId === gameId) || null;

  /* ---------------- theme & chrome ---------------- */
  const mq = window.matchMedia('(prefers-color-scheme: dark)');
  function effectiveTheme() {
    if (state.settings.theme === 'system') return mq.matches ? 'dark' : 'light';
    return state.settings.theme === 'dark' ? 'dark' : 'light';
  }
  function applyTheme() {
    const eff = effectiveTheme();
    document.documentElement.dataset.theme = eff;
    document.documentElement.dataset.compact = state.settings.compact ? 'true' : 'false';
    document.documentElement.dataset.lowPerf = state.settings.lowPerf ? 'true' : 'false';
    const btn = document.getElementById('themeBtn');
    if (btn) btn.innerHTML = svg(eff === 'dark' ? 'sun' : 'moon');
  }
  function updateChrome() {
    const activeName = state.route.name === 'game' ? 'store' : state.route.name;
    document.querySelectorAll('.nav-item').forEach(a => a.classList.toggle('active', a.dataset.route === activeName));
    const libCount = document.getElementById('navLibraryCount');
    if (libCount) libCount.textContent = String(state.installed.length);
    const dlCount = document.getElementById('navDlCount');
    if (dlCount) { dlCount.hidden = state.downloads.size === 0; dlCount.textContent = String(state.downloads.size); }
    const quickBadge = document.getElementById('dlQuickBadge');
    if (quickBadge) { quickBadge.hidden = state.downloads.size === 0; quickBadge.textContent = String(state.downloads.size); }
    const catCount = document.getElementById('railCatCount');
    if (catCount) catCount.textContent = fmtNum((DATA.meta && DATA.meta.total) || GAMES.length || 0);
    const catSub = document.getElementById('railCatSub');
    if (catSub) catSub.textContent = GAMES.length ? `games indexed · synced ${syncedLabel}` : 'syncing with AnkerGames';
    const authLabel = document.getElementById('railAuthLabel');
    if (authLabel) authLabel.textContent = state.auth.signedIn ? 'Signed in · AnkerGames' : 'Local mode · not signed in';
    const verEl = document.getElementById('railVersion');
    if (verEl) verEl.textContent = 'v' + (state.version || '0.1.0');
  }
  function hydrateStaticIcons() {
    document.querySelectorAll('[data-icon]').forEach(el => { el.innerHTML = iconInner(el.dataset.icon); });
  }

  /* ---------------- toasts & modal ---------------- */
  function toast(text, icon = 'checkCircle', ms = 3400) {
    const el = document.createElement('div');
    el.className = 'toast';
    const message = String(text ?? '');
    el.innerHTML = `${svg(icon)}<span>${esc(message)}</span>`;
    $toasts.appendChild(el);
    const duration = Math.max(ms, Math.min(11000, 2200 + message.length * 32));
    setTimeout(() => { el.classList.add('out'); setTimeout(() => el.remove(), 260); }, duration);
  }
  function openLightbox(src) {
    $modal.innerHTML = `<div class="modal-back" data-action="close-modal"><div class="lightbox" role="dialog" aria-modal="true" aria-label="Screenshot preview"><img class="lightbox-img" src="${esc(src)}" alt=""><button class="lightbox-close" data-action="close-modal" aria-label="Close">${iconInner('x')}</button></div></div>`;
  }
  let pairingTimer = null;
  function stopPairingPoll() {
    if (pairingTimer) { clearInterval(pairingTimer); pairingTimer = null; }
  }
  function closeModal() {
    stopPairingPoll();
    state.pairing = null;
    state.pendingInstall = null;
    state.pendingUninstall = null;
    state.gameEditor = null;
    $modal.innerHTML = '';
  }
  function renderAccountModal() {
    let body;
    if (state.pairing) {
      const p = state.pairing;
      body = `<div class="auth-head"><span class="auth-icon">${svg('shield')}</span><h3>Approve this device</h3><p>Approve the code on the AnkerGames page in your browser. This window updates automatically.</p></div>
        <div class="auth-code">${esc(p.user_code || '')}</div>
        <div class="auth-actions"><button class="btn primary" data-action="open-pairing-url">${svg('globe')} Open sign-in page</button><button class="btn" data-action="refresh-pairing">Start over</button></div>
        <p class="auth-status"><span class="auth-pulse"></span> Waiting for approval on ankergames.net/link-device…</p>`;
    } else if (state.auth.signedIn) {
      body = `<div class="auth-head"><span class="auth-icon ok">${svg('checkCircle')}</span><h3>Signed in to AnkerGames</h3><p>This device is linked. Downloads and catalogue sync are ready.</p></div>
        <div class="auth-info"><div><span>Device</span><b>${esc(state.auth.deviceName || 'Windows PC')}</b></div><div><span>Session expires</span><b>${esc(state.auth.expiresAt ? fmtDate(state.auth.expiresAt) : '—')}</b></div></div>
        <div class="auth-actions"><button class="btn" data-action="sign-out">${svg('x')} Sign out</button><button class="btn primary" data-action="close-modal">Done</button></div>`;
    } else {
      body = `<div class="auth-head"><span class="auth-icon">${svg('users')}</span><h3>Sign in to AnkerGames</h3><p>Sign in opens <strong>ankergames.net</strong> in your browser to approve this device. Your password stays in the browser and is never entered in Archie Launcher.</p></div>
        <ul class="auth-points"><li>${svg('check')} Required for game downloads</li><li>${svg('check')} Free device pairing — no password stored here</li><li>${svg('check')} Personal use only</li></ul>
        <div class="auth-actions"><button class="btn primary" data-action="start-pairing">${svg('globe')} Continue to sign in</button><button class="btn" data-action="close-modal">Cancel</button></div>`;
    }
    $modal.innerHTML = `<div class="modal-back" data-action="close-modal"><div class="modal-card auth-card" role="dialog" aria-modal="true" aria-label="AnkerGames account"><button class="modal-x" data-action="close-modal" aria-label="Close">${iconInner('x')}</button>${body}</div></div>`;
  }
  function openAccountModal() {
    renderAccountModal();
  }
  async function startPairing() {
    stopPairingPoll();
    state.pairing = null;
    try {
      const res = await invoke('start_pairing');
      state.pairing = res;
      renderAccountModal();
      const intervalMs = Math.max(3, Number(res.interval || 5)) * 1000;
      pairingTimer = setInterval(async () => {
        if (!state.pairing) { stopPairingPoll(); return; }
        try {
          const r = await invoke('poll_pairing');
          if (r && r.status === 'approved') {
            stopPairingPoll();
            state.pairing = null;
            state.auth = { signedIn: true, deviceName: r.device_name || '', expiresAt: r.expires_at || '' };
            toast(`Signed in to AnkerGames${state.auth.deviceName ? ' as ' + state.auth.deviceName : ''}`, 'checkCircle');
            renderAccountModal();
            render();
          } else if (r && r.status === 'pending') {
            // keep waiting
          } else {
            throw new Error('AnkerGames did not approve the sign-in.');
          }
        } catch (err) {
          stopPairingPoll();
          state.pairing = null;
          toast(errMsg(err), 'alert', 6500);
          renderAccountModal();
        }
      }, intervalMs);
    } catch (err) {
      stopPairingPoll();
      state.pairing = null;
      toast(errMsg(err), 'alert', 6500);
      renderAccountModal();
    }
  }
  async function signOut() {
    stopPairingPoll();
    try { await invoke('sign_out'); } catch (e) {}
    state.auth = { signedIn: false, deviceName: '', expiresAt: '' };
    toast('Signed out of AnkerGames', 'checkCircle');
    renderAccountModal();
    render();
  }

  /* ---------------- real download queue ---------------- */
  function phaseLabel(job) {
    if (job.status === 'paused') return 'Paused · press play to continue';
    switch (job.phase) {
      case 'preparing': return 'Fetching game details';
      case 'authorizing': return 'Waiting for AnkerGames to authorise the download';
      case 'downloading': return 'Downloading archive';
      case 'verifying': return 'Verifying archive';
      case 'extracting': return 'Extracting files';
      case 'finalizing': return 'Finishing installation';
      default: return job.message || 'Preparing';
    }
  }
  function upsertJob(p) {
    let job = state.downloads.get(p.job_id);
    if (!job) {
      const g = BY_ID.get(p.game_id);
      job = { id: p.job_id, gameId: p.game_id, title: (g && g.title) || p.title || 'Game', status: 'running', phase: 'preparing', progress: 0, bytesDone: 0, bytesTotal: 0, speedBps: 0, message: '', createdAt: Date.now() };
    }
    const catalogTitle = (BY_ID.get(job.gameId) || {}).title;
    if (p.title && !(p.title === 'Game' && catalogTitle)) job.title = p.title;
    if (!job.title || job.title === 'Game') job.title = catalogTitle || job.title || 'Game';
    job.phase = p.phase || job.phase;
    if (typeof p.progress === 'number') job.progress = p.progress;
    if (typeof p.bytes_done === 'number') job.bytesDone = p.bytes_done;
    if (typeof p.bytes_total === 'number') job.bytesTotal = p.bytes_total;
    if (typeof p.speed_bps === 'number') job.speedBps = p.speed_bps;
    job.paused = !!p.paused;
    job.status = p.paused ? 'paused' : 'running';
    if (p.message) job.message = p.message;
    state.downloads.set(job.id, job);
    return job;
  }
  async function handleDownloadProgress(p) {
    if (!p || !p.job_id) return;
    const job = upsertJob(p);
    if (p.phase === 'done') {
      state.downloads.delete(job.id);
      state.history.unshift({ id: job.id, gameId: job.gameId, title: job.title, completedAt: Date.now() });
      toast(`Installed ${job.title}`, 'checkCircle');
      await refreshLibrary();
      updateChrome();
      render();
      return;
    }
    if (p.phase === 'error' || p.phase === 'cancelled') {
      state.downloads.delete(job.id);
      if (p.phase === 'error') toast(p.message || `Could not install ${job.title}`, 'alert', 8500);
      else toast(p.message || `Cancelled ${job.title}`, 'x');
      updateChrome();
      render();
      return;
    }
    updateChrome();
    if (state.route.name === 'downloads') updateDownloadCard(job);
    else if (state.route.name === 'game' && state.route.id === job.gameId) {
      const btn = document.querySelector('[data-detail-job]');
      if (btn) btn.innerHTML = `${svg('download')} ${Math.floor(job.progress || 0)}% · View download`;
      else render();
    }
  }
  function openLibraryGate(game) {
    state.pendingInstall = game || null;
    renderLibraryGate();
  }
  function renderLibraryGate() {
    const p = state.pendingInstall;
    const current = state.settings.installPath || '';
    const invalid = current && !state.library.ready;
    $modal.innerHTML = `<div class="modal-back" data-action="close-modal"><div class="modal-card auth-card" role="dialog" aria-modal="true" aria-label="Choose games folder">
      <button class="modal-x" data-action="close-modal" aria-label="Close">${iconInner('x')}</button>
      <div class="auth-head"><span class="auth-icon">${svg('folder')}</span><h3>Choose a games folder</h3>
        <p>Before ${p ? `installing <strong>${esc(p.title)}</strong>` : 'playing AnkerGames titles'}, point Archie Launcher at an existing folder. Games are extracted straight into it — Archie never creates its own library folder.</p></div>
      <ul class="auth-points">
        <li>${svg('check')} Pick a folder you already have (and have excluded from Windows Defender)</li>
        <li>${svg('check')} Each game gets its own subfolder inside it</li>
        <li>${svg('check')} Steam games launch separately and don't need this folder</li>
      </ul>
      ${current ? `<div class="auth-info"><div style="grid-column:1/-1"><span>${invalid ? 'Current folder is missing' : 'Current games folder'}</span><b>${esc(current)}</b></div></div>` : ''}
      <div class="auth-actions">
        <button class="btn" data-action="close-modal">Cancel</button>
        <button class="btn primary" data-action="gate-pick-folder">${svg('folder')} Choose folder</button>
      </div>
    </div></div>`;
  }
  async function chooseGateFolder() {
    const pending = state.pendingInstall;
    try {
      const p = await invoke('pick_folder', { defaultPath: state.library.ready ? (state.library.root || '') : '' });
      if (!p) return;
      state.settings.installPath = p;
      persistSettings();
      await refreshLibrary();
      updateChrome();
      state.pendingInstall = null;
      closeModal();
      toast(`Games folder set to ${p}`, 'folder');
      if (pending) startInstall(pending);
      else render();
    } catch (err) {
      toast(errMsg(err), 'alert', 5500);
    }
  }
  function startInstall(game) {
    if (!game) return;
    if (isInstalled(game.id)) { toast(`${game.title} is already in your library`, 'info'); return; }
    const hiddenMatch = (state.hidden || []).find(h => h.hidden_key === `a:${game.id}`);
    if (hiddenMatch) {
      invoke('unhide_game', { key: hiddenMatch.hidden_key }).then(async () => {
        await refreshLibrary();
        updateChrome();
        render();
        toast(`${game.title} is back in your library`, 'eye');
      }).catch(err => toast(errMsg(err), 'alert', 5500));
      return;
    }
    const existing = getActiveJobForGame(game.id);
    if (existing) { navigate('#/downloads'); return; }
    if (!state.library.ready) {
      openLibraryGate(game);
      return;
    }
    if (!state.auth.signedIn) {
      openAccountModal();
      toast('Sign in to AnkerGames to download games.', 'alert', 5200);
      return;
    }
    invoke('start_download', { gameId: Number(game.id) }).then(jobId => {
      upsertJob({ job_id: jobId, game_id: game.id, title: game.title, phase: 'preparing', progress: 0, bytes_done: 0, bytes_total: 0 });
      toast(`Preparing ${game.title}…`, 'download');
      updateChrome();
      render();
    }).catch(err => {
      const msg = errMsg(err);
      toast(msg.includes(game.title) ? msg : `Couldn't start installing ${game.title}: ${msg}`, 'alert', 8000);
    });
  }
  function toggleJobPause(id) {
    const job = state.downloads.get(id);
    if (!job) return;
    const paused = job.status !== 'paused';
    invoke('set_download_paused', { jobId: id, paused }).then(() => {
      job.paused = paused;
      job.status = paused ? 'paused' : 'running';
      updateChrome();
      render();
    }).catch(err => toast(errMsg(err), 'alert', 5500));
  }
  function cancelJob(id) {
    const job = state.downloads.get(id);
    if (!job) return;
    invoke('cancel_download', { jobId: id }).catch(err => toast(errMsg(err), 'alert', 5500));
  }
  async function playGame(id) {
    const entry = installedEntry(Number(id));
    const game = BY_ID.get(Number(id)) || entry;
    if (!entry) { toast(`${game ? game.title : 'That game'} is not installed yet`, 'info'); return; }
    const title = entry.title || (game && game.title) || 'game';
    try {
      const args = { gameId: Number(id) };
      if (entry.source === 'steam') {
        args.steamAppId = entry.steam_app_id;
        await invoke('play_game', args);
        toast(`Launching ${title} via Steam…`, 'play');
        refreshRunning();
        return;
      }
      if (entry.source === 'custom') {
        args.customId = entry.custom_id;
        await invoke('play_game', args);
        toast(`Launching ${title}…`, 'play');
        refreshRunning();
        return;
      }
      if (!state.library.ready) await refreshLibrary();
      if (!state.library.ready) { openLibraryGate(null); return; }
      await invoke('play_game', args);
      toast(`Launching ${title}…`, 'play');
      refreshRunning();
    } catch (err) {
      const msg = errMsg(err);
      toast(msg.includes(title) ? msg : `Couldn't launch ${title}: ${msg}`, 'alert', 7500);
    }
  }
  async function stopGame(id) {
    const entry = installedEntry(Number(id));
    if (!entry) return;
    const title = entry.title || 'game';
    const args = { gameId: Number(id) };
    if (entry.source === 'steam') args.steamAppId = entry.steam_app_id;
    if (entry.source === 'custom') args.customId = entry.custom_id;
    try {
      await invoke('stop_game', args);
      toast(`Stopped ${title}`, 'stopSquare');
      await refreshLibrary();
      await refreshRunning();
      render();
    } catch (err) {
      toast(errMsg(err), 'alert', 6000);
    }
  }
  function openGameFolder(id) {
    const entry = installedEntry(Number(id));
    if (!entry) return;
    const args = { gameId: Number(id) };
    if (entry.source === 'steam') args.steamAppId = entry.steam_app_id;
    if (entry.source === 'custom') args.customId = entry.custom_id;
    invoke('open_folder', args).catch(err => toast(`Couldn't open ${entry.title || 'the game'} folder: ${errMsg(err)}`, 'alert', 6500));
  }
  function toggleFavorite(id, btn) {
    const game = BY_ID.get(id) || installedEntry(id);
    if (!game) return;
    const on = !state.favorites.has(id);
    if (on) state.favorites.add(id); else state.favorites.delete(id);
    store.set('favorites', [...state.favorites]);
    if (state.route.name === 'library') {
      render();
    } else if (btn) {
      btn.classList.toggle('on', on);
    }
    toast(on ? `Added ${game.title} to favourites` : `Removed ${game.title} from favourites`, 'heart', 2400);
  }
  function openUninstallModal(entry) {
    if (!entry) return;
    state.pendingUninstall = entry;
    const title = entry.title || (BY_ID.get(entry.id) && BY_ID.get(entry.id).title) || 'this game';
    const isSteam = entry.source === 'steam';
    const isCustom = entry.source === 'custom';
    const cancelAction = state.gameEditor ? 'cancel-uninstall' : 'close-modal';
    const body = isSteam
      ? `<div class="auth-head"><span class="auth-icon">${svg('trash')}</span><h3>Delete ${esc(title)}?</h3><p>Steam manages this game's files. Archie will open Steam's uninstall dialog — confirm there to remove it.</p></div>
         <div class="auth-actions"><button class="btn" data-action="${cancelAction}">Cancel</button><button class="btn danger-solid" data-action="confirm-uninstall">Uninstall via Steam</button></div>`
      : isCustom
      ? `<div class="auth-head"><span class="auth-icon">${svg('trash')}</span><h3>Delete ${esc(title)}?</h3><p>This removes the custom game from Archie. The game files where it's installed are left untouched.</p></div>
         <div class="auth-actions"><button class="btn" data-action="${cancelAction}">Cancel</button><button class="btn danger-solid" data-action="confirm-uninstall">Delete game</button></div>`
      : `<div class="auth-head"><span class="auth-icon">${svg('trash')}</span><h3>Delete ${esc(title)}?</h3><p>This deletes the game files in <strong>${esc(entry.root || '')}</strong>. This can't be undone.</p></div>
         <div class="auth-actions"><button class="btn" data-action="${cancelAction}">Cancel</button><button class="btn danger-solid" data-action="confirm-uninstall">Delete game</button></div>`;
    $modal.innerHTML = `<div class="modal-back" data-action="close-modal"><div class="modal-card auth-card" role="dialog" aria-modal="true" aria-label="Delete game"><button class="modal-x" data-action="close-modal" aria-label="Close">${iconInner('x')}</button>${body}</div></div>`;
  }
  async function confirmUninstall() {
    const entry = state.pendingUninstall;
    if (!entry) return;
    const title = entry.title || (BY_ID.get(entry.id) && BY_ID.get(entry.id).title) || 'Game';
    const args = {
      gameId: entry.source === 'archie' ? Number(entry.id) : null,
      steamAppId: entry.source === 'steam' ? entry.steam_app_id : null,
      customId: entry.source === 'custom' ? entry.custom_id : null
    };
    try {
      await invoke('uninstall_game', args);
      closeModal();
      if (entry.source === 'steam') toast(`Opened Steam's uninstall dialog for ${title}`, 'trash', 4500);
      else if (entry.source === 'custom') toast(`Deleted ${title}`, 'trash', 3500);
      else toast(`Deleted ${title}`, 'trash', 3500);
      await refreshLibrary();
      render();
    } catch (err) {
      closeModal();
      toast(errMsg(err), 'alert', 6000);
    }
  }
  function gameInvokeArgs(entry) {
    return {
      gameId: entry.source === 'archie' ? Number(entry.id) : null,
      steamAppId: entry.source === 'steam' ? String(entry.steam_app_id || '') : null,
      customId: entry.source === 'custom' ? entry.custom_id : null
    };
  }
  async function removeGameFromView() {
    const ed = state.gameEditor;
    if (!ed) return;
    const entry = installedEntry(Number(ed.id)) || ed;
    const title = entry.title || ed.title || 'Game';
    try {
      await invoke('hide_game', Object.assign({ source: ed.source }, gameInvokeArgs(entry)));
      closeModal();
      await refreshLibrary();
      updateChrome();
      render();
      toast(`Removed ${title} from view — restore it in Settings → Library`, 'eyeOff', 4200);
    } catch (err) {
      showEditorError(errMsg(err));
    }
  }
  function openHiddenGamesModal() {
    const items = state.hidden || [];
    const rows = items.map(h => {
      const title = h.title || 'Unknown game';
      const source = h.source === 'steam' ? 'Steam' : h.source === 'custom' ? 'Custom' : 'AnkerGames';
      const poster = h.poster || h.cover || '';
      return `<div class="hidden-row">
        <div class="hidden-thumb img-wrap"><span class="img-ph">${esc(initialOf(title))}</span>${poster ? `<img class="img-cover" loading="lazy" decoding="async" referrerpolicy="no-referrer" src="${esc(poster)}" alt="">` : ''}</div>
        <div class="hidden-info"><strong>${esc(title)}</strong><small>${esc(source)}</small></div>
        <button class="btn sm" type="button" data-action="unhide-game" data-key="${esc(h.hidden_key || '')}">${svg('eye')} Show</button>
      </div>`;
    }).join('');
    const body = items.length
      ? `<div class="hidden-list">${rows}</div>`
      : `<div class="hidden-empty">${svg('checkCircle')} No hidden games. Use <strong>Remove from view</strong> in a game's settings to hide it.</div>`;
    $modal.innerHTML = `<div class="modal-back" data-action="close-modal"><div class="modal-card auth-card hidden-games-modal" role="dialog" aria-modal="true" aria-label="Hidden games"><button class="modal-x" data-action="close-modal" aria-label="Close">${iconInner('x')}</button>
      <div class="auth-head"><span class="auth-icon">${svg('eyeOff')}</span><h3>Hidden games</h3><p>These games are removed from your library and skipped when Archie rescans. Showing one puts it back in your library.</p></div>
      ${body}
      <div class="auth-actions" style="margin-top:16px"><button class="btn primary" type="button" data-action="close-modal">Done</button></div>
    </div></div>`;
  }
  async function unhideGame(key) {
    const item = (state.hidden || []).find(h => h.hidden_key === key);
    const title = (item && item.title) || 'Game';
    try {
      await invoke('unhide_game', { key });
      await refreshLibrary();
      updateChrome();
      if (state.route.name === 'settings') render();
      openHiddenGamesModal();
      toast(`Showing ${title} in your library`, 'eye', 3000);
    } catch (err) {
      toast(errMsg(err), 'alert', 5500);
    }
  }
  async function patchLauncher() {
    try {
      toast('Checking GitHub for the latest release…', 'refresh', 2800);
      const res = await invoke('patch_launcher');
      if (res && res.status === 'update') {
        await showUpdatePrompt(res, true);
        return;
      }
      if (res && res.message) toast(res.message, res.status === 'repaired' ? 'refresh' : 'checkCircle', 5200);
    } catch (err) {
      toast(`Patch couldn't finish: ${errMsg(err)}`, 'alert', 8000);
    }
  }
  function parseReleaseNotes(body) {
    const lines = String(body || '').split(/\r?\n/).map(l => l.trim()).filter(Boolean);
    const notes = [];
    for (let line of lines) {
      line = line.replace(/^#+\s*/, '').replace(/^[-*•]\s+/, '').replace(/^\d+[.)]\s+/, '');
      line = line.replace(/\*\*(.*?)\*\*/g, '$1').replace(/`([^`]+)`/g, '$1').replace(/\[([^\]]+)\]\([^)]+\)/g, '$1');
      if (!line || /^full changelog/i.test(line)) continue;
      notes.push(line);
      if (notes.length >= 12) break;
    }
    return notes.length ? notes : ['Bug fixes and performance improvements.'];
  }
  function updateUpdateProgress(p) {
    p = p || {};
    const label = document.getElementById('updateProgressLabel');
    const pctEl = document.getElementById('updateProgressPct');
    const fill = document.getElementById('updateProgressFill');
    const pct = Number.isFinite(Number(p.percent)) ? Math.max(0, Math.min(100, Number(p.percent))) : 0;
    if (label) {
      let text = p.message || 'Working…';
      if (p.phase === 'downloading' && Number(p.bytes_total) > 0) text = `${text} — ${fmtBytes(p.bytes_done)} / ${fmtBytes(p.bytes_total)}`;
      label.textContent = text;
    }
    if (pctEl) pctEl.textContent = `${Math.round(pct)}%`;
    if (fill) fill.style.width = `${pct.toFixed(1)}%`;
  }
  function showUpdatePrompt(info, autoStart = false) {
    return new Promise(resolve => {
      const el = document.getElementById('updateOverlay');
      if (!el) { resolve('skip'); return; }
      const notes = parseReleaseNotes(info.notes);
      const repair = info.reason === 'inconsistent';
      const title = repair ? 'Repair Archie Launcher' : 'Update available';
      const buttonLabel = repair ? `Reinstall v${esc(info.latest_version)}` : 'Update now';
      el.hidden = false;
      el.innerHTML = `<div class="update-card" role="dialog" aria-modal="true" aria-label="${esc(title)}">
        <div class="update-head">
          <img src="assets/logo.png" alt="" class="update-logo">
          <div><span class="update-kicker">${esc(title)}</span><div class="update-brand">Archie Launcher</div></div>
        </div>
        <div class="update-versions">
          <span class="update-ver"><small>You have</small><b>v${esc(info.current_version)}</b></span>
          <span class="update-arrow">${svg('chevronRight')}</span>
          <span class="update-ver latest"><small>Latest on GitHub</small><b>v${esc(info.latest_version)}</b></span>
        </div>
        <div class="update-notes"><h3>What's new in v${esc(info.latest_version)}</h3><ul>${notes.map(n => `<li>${esc(n)}</li>`).join('')}</ul></div>
        <div class="inst-error update-error" id="updateError" hidden></div>
        <div class="update-progress" id="updateProgress" hidden>
          <div class="update-progress-head"><span id="updateProgressLabel">Preparing update…</span><b id="updateProgressPct">0%</b></div>
          <div class="progress"><i class="progress-fill" id="updateProgressFill" style="width:0%"></i></div>
        </div>
        <div class="update-actions">
          <button class="btn" type="button" id="updateSkipBtn">Not now</button>
          <button class="btn primary" type="button" id="updateNowBtn">${svg('refresh')} ${buttonLabel}</button>
        </div>
      </div>`;
      const finish = () => {
        el.hidden = true;
        el.innerHTML = '';
        state.updateProgressHandler = null;
        resolve('skip');
      };
      const skipBtn = document.getElementById('updateSkipBtn');
      const nowBtn = document.getElementById('updateNowBtn');
      const errorEl = document.getElementById('updateError');
      const startUpdate = async () => {
        nowBtn.disabled = true;
        skipBtn.disabled = true;
        document.getElementById('updateProgress').hidden = false;
        errorEl.hidden = true;
        state.updateProgressHandler = updateUpdateProgress;
        updateUpdateProgress({ phase: 'starting', message: `Preparing v${info.latest_version}…`, percent: 0 });
        try {
          const dl = await invoke('download_update', { tag: info.tag });
          updateUpdateProgress({ phase: 'installing', message: `Installing v${info.latest_version} — Archie Launcher will restart…`, percent: 100 });
          await invoke('apply_update', { setupPath: dl.path });
        } catch (err) {
          state.updateProgressHandler = null;
          errorEl.textContent = errMsg(err);
          errorEl.hidden = false;
          nowBtn.disabled = false;
          skipBtn.disabled = false;
          skipBtn.textContent = 'Continue without updating';
        }
      };
      skipBtn.onclick = finish;
      nowBtn.onclick = startUpdate;
      if (autoStart) startUpdate();
    });
  }
  async function checkForUpdateOnBoot() {
    const note = document.querySelector('#bootOverlay .boot-note');
    if (note) note.textContent = 'Checking for updates…';
    let info = null;
    try { info = await invoke('check_update'); } catch (e) { info = null; }
    if (info && info.available) {
      if (note) note.textContent = 'Update available';
      try { await invoke('show_main_window'); } catch (e) {}
      await showUpdatePrompt(info, false);
    }
  }
  async function autoDailyRescan() {
    try {
      const res = await invoke('auto_rescan');
      if (res && res.rescanned) {
        if (res.catalogue && Array.isArray(res.catalogue.games)) setCatalogueData(res.catalogue);
        await refreshLibrary();
        updateChrome();
        render();
        toast('Daily rescan complete — library and catalogue refreshed.', 'refresh', 4200);
      }
    } catch (e) { /* stay quiet when offline; next launch retries */ }
  }
  function maybeShowFirstRunNotice() {
    if (store.get('exclusionNoticeSeen', false)) return;
    store.set('exclusionNoticeSeen', true);
    const folder = state.settings.installPath || '';
    const where = folder ? ` (<strong>${esc(folder)}</strong>)` : '';
    $modal.innerHTML = `<div class="modal-back" data-action="close-modal"><div class="modal-card auth-card" role="dialog" aria-modal="true" aria-label="Virus exclusion notice"><button class="modal-x" data-action="close-modal" aria-label="Close">${iconInner('x')}</button>
      <div class="auth-head"><span class="auth-icon">${svg('shield')}</span><h3>Make sure your game folder is virus-excluded</h3><p>Windows Defender (or another antivirus) can quarantine files while Archie extracts a game, which makes installs fail. Before installing games, add your Archie games folder${where} to your antivirus exclusions.</p></div>
      <div class="set-row" style="border:0;padding:0 0 4px">
        <div class="set-copy"><strong>Don't know how to do this?</strong><p>Follow this short guide to exclude a folder in Windows Defender.</p></div>
        <div class="set-control"><button class="btn sm" type="button" data-action="open-exclusion-guide">${svg('play')} Learn how to do it here</button></div>
      </div>
      <div class="auth-actions" style="margin-top:16px"><button class="btn primary" type="button" data-action="close-modal">OK</button></div>
    </div></div>`;
  }
  function openUninstallLauncherModal() {
    $modal.innerHTML = `<div class="modal-back" data-action="close-modal"><div class="modal-card auth-card" role="dialog" aria-modal="true" aria-label="Uninstall Archie Launcher"><button class="modal-x" data-action="close-modal" aria-label="Close">${iconInner('x')}</button>
      <div class="auth-head"><span class="auth-icon">${svg('trash')}</span><h3>Uninstall Archie Launcher?</h3><p>This closes Archie and removes the launcher from this PC (its install folder and shortcuts). Your installed games, games folder and Steam library are not touched.</p></div>
      <label class="check-row"><input type="checkbox" id="uninstallRemoveData"><span><strong>Also delete launcher settings</strong><small>Settings, AnkerGames sign-in, custom game list and playtime. Leave unticked to keep everything for next time — game files are never deleted.</small></span></label>
      <div class="auth-actions"><button class="btn" type="button" data-action="close-modal">Cancel</button><button class="btn danger-solid" type="button" data-action="confirm-uninstall-launcher">Uninstall Archie Launcher</button></div>
    </div></div>`;
  }
  async function confirmUninstallLauncher() {
    const cb = document.getElementById('uninstallRemoveData');
    const removeData = !!(cb && cb.checked);
    try {
      await invoke('uninstall_launcher', { removeData });
      closeModal();
      toast('Uninstalling Archie Launcher…', 'trash', 5000);
    } catch (err) {
      closeModal();
      toast(errMsg(err), 'alert', 6000);
    }
  }
  function openGameSettings(entry) {
    if (!entry) {
      state.gameEditor = { mode: 'add', source: 'custom', id: null, catalog_id: null, steam_app_id: null, custom_id: '', title: '', background: '', executable: '', args: '', working_dir: '', derived: false };
    } else {
      const isCustom = entry.source === 'custom';
      state.gameEditor = {
        mode: 'edit',
        source: isCustom ? 'custom' : entry.source,
        id: entry.id,
        catalog_id: entry.source === 'archie' ? entry.id : null,
        steam_app_id: entry.source === 'steam' ? String(entry.steam_app_id || '') : null,
        custom_id: isCustom ? entry.custom_id : '',
        title: entry.title || (BY_ID.get(entry.id) && BY_ID.get(entry.id).title) || '',
        background: entry.background || '',
        executable: entry.executable || '',
        args: entry.args || '',
        working_dir: entry.working_dir || '',
        derived: false
      };
    }
    renderGameSettingsModal();
  }
  function renderGameSettingsModal() {
    const ed = state.gameEditor;
    if (!ed) return;
    const isCustom = ed.source === 'custom';
    const adding = ed.mode === 'add';
    const bgPreview = resolveMediaUrl(ed.background || '');
    const title = adding ? 'Add your own game' : 'Game settings';
    const subtitle = adding
      ? 'Point Archie at the game\'s executable. The name and background are filled in automatically when possible — edit anything you like.'
      : (isCustom ? 'Change the game\'s name, background, executable or launch options.' : 'Change how this game appears in your library.');
    const body = `<div class="auth-head"><span class="auth-icon">${svg(isCustom ? 'gamepad' : 'sliders')}</span><h3>${esc(title)}</h3><p>${esc(subtitle)}</p></div>
      <div class="form-grid">
        ${isCustom ? `<div class="form-field"><label>Executable</label>
          <div class="input-row"><input class="field" id="edExecutable" readonly value="${esc(ed.executable || '')}" placeholder="Choose an .exe, .bat or .cmd"><button class="btn sm" type="button" data-action="choose-executable">${ed.executable ? 'Change' : 'Choose'}…</button></div>
          ${ed.derived ? `<p class="editor-hint">Auto-filled from the executable — edit anything below.</p>` : ''}
        </div>` : ''}
        <div class="form-field"><label>Name</label>
          <input class="field" data-editor="title" value="${esc(ed.title || '')}" placeholder="Game name" autocomplete="off" spellcheck="false">
        </div>
        ${isCustom ? `<div class="form-field"><label>Launch arguments <span>optional</span></label>
          <input class="field" data-editor="args" value="${esc(ed.args || '')}" placeholder="e.g. --windowed" autocomplete="off" spellcheck="false">
        </div>
        <div class="form-field"><label>Start in folder <span>optional</span></label>
          <input class="field" data-editor="working_dir" value="${esc(ed.working_dir || '')}" placeholder="Same folder as the executable" autocomplete="off" spellcheck="false">
        </div>` : ''}
        <div class="form-field"><label>Background image <span>optional</span></label>
          <div class="input-row"><input class="field" data-editor="background" value="${esc(ed.background || '')}" placeholder="Detected automatically or choose an image" autocomplete="off" spellcheck="false"><button class="btn sm" type="button" data-action="choose-background">Choose…</button><button class="btn sm" type="button" data-action="clear-background">Clear</button></div>
        </div>
        <div class="editor-preview ${bgPreview ? 'has-image' : ''}">
          ${bgPreview ? `<img src="${esc(bgPreview)}" alt="">` : `<span>No background image — the library card will use the name initial.</span>`}
        </div>
      </div>
      <div class="inst-error" id="editorError" hidden></div>
      <div class="auth-actions game-modal-actions">
        ${adding ? '' : `<div class="game-modal-actions-left">
          <button class="btn danger" type="button" data-action="delete-game">${svg('trash')} Delete game</button>
          <button class="btn" type="button" data-action="remove-from-view" title="Hide from your library and future rescans">${svg('eyeOff')} Remove from view</button>
        </div>`}
        <div class="game-modal-actions-right">
          <button class="btn" type="button" data-action="close-modal">Cancel</button>
          <button class="btn primary" type="button" data-action="save-game-settings" id="saveGameBtn">${adding ? 'Add game' : 'Save changes'}</button>
        </div>
      </div>`;
    $modal.innerHTML = `<div class="modal-back" data-action="close-modal"><div class="modal-card auth-card game-modal" role="dialog" aria-modal="true" aria-label="Game settings"><button class="modal-x" data-action="close-modal" aria-label="Close">${iconInner('x')}</button>${body}</div></div>`;
  }
  function showEditorError(message) {
    const el = document.getElementById('editorError');
    if (!el) return;
    el.textContent = message;
    el.hidden = !message;
  }
  async function chooseExecutable() {
    const ed = state.gameEditor;
    if (!ed) return;
    try {
      const p = await invoke('pick_executable');
      if (!p) return;
      ed.executable = p;
      try {
        const info = await invoke('derive_custom_game_info', { executable: p });
        if (!ed.title) ed.title = info.title || '';
        if (!ed.working_dir) ed.working_dir = info.working_dir || '';
        if (!ed.background) ed.background = info.background || '';
        ed.derived = true;
      } catch (e) {}
      renderGameSettingsModal();
    } catch (err) {
      showEditorError(errMsg(err));
    }
  }
  async function chooseBackground() {
    const ed = state.gameEditor;
    if (!ed) return;
    try {
      const p = await invoke('pick_image');
      if (!p) return;
      ed.background = p;
      renderGameSettingsModal();
    } catch (err) {
      showEditorError(errMsg(err));
    }
  }
  async function saveGameSettings() {
    const ed = state.gameEditor;
    if (!ed) return;
    const title = (ed.title || '').trim();
    if (!title) { showEditorError('Give the game a name.'); return; }
    if (ed.source === 'custom' && !(ed.executable || '').trim()) { showEditorError('Choose the game\'s executable first.'); return; }
    const payload = {
      source: ed.source,
      id: ed.id,
      catalog_id: ed.catalog_id,
      steam_app_id: ed.steam_app_id,
      custom_id: ed.custom_id,
      title,
      background: (ed.background || '').trim(),
      executable: (ed.executable || '').trim(),
      args: (ed.args || '').trim(),
      working_dir: (ed.working_dir || '').trim()
    };
    const btn = document.getElementById('saveGameBtn');
    if (btn) btn.disabled = true;
    try {
      await invoke('save_game_settings', { payload });
      closeModal();
      await refreshLibrary();
      render();
      toast(ed.mode === 'add' ? `Added ${title}` : `Saved ${title}`, 'checkCircle');
    } catch (err) {
      if (btn) btn.disabled = false;
      showEditorError(errMsg(err));
      toast(errMsg(err), 'alert', 5500);
    }
  }
  async function refreshRunning() {
    try {
      const keys = await invoke('get_running_games');
      const next = new Set((Array.isArray(keys) ? keys : []).map(String));
      let changed = next.size !== state.running.size;
      if (!changed) { for (const k of next) if (!state.running.has(k)) { changed = true; break; } }
      if (changed) {
        let stopped = false;
        for (const k of state.running) if (!next.has(k)) { stopped = true; break; }
        state.running = next;
        if (stopped) await refreshLibrary();
        render();
      }
    } catch (e) { /* ignore poll errors */ }
    if (++libraryPollTick % 3 === 0) syncLibraryIfChanged();
  }
  let runningTimer = null;
  let libraryPollTick = 0;
  function startRunningPoll() {
    if (runningTimer) clearInterval(runningTimer);
    refreshRunning();
    runningTimer = setInterval(() => { if (!document.hidden && !isScrolling()) refreshRunning(); }, 1200);
  }

  /* ---------------- shared components ---------------- */
  function posterCard(g) {
    const installed = isInstalled(g.id);
    const entry = installed ? installedEntry(g.id) : null;
    const job = getActiveJobForGame(g.id);
    const running = entry && isEntryRunning(entry);
    let badge = '';
    if (job) badge = `<span class="corner-badge accent">${Math.floor(job.progress)}%</span>`;
    else if (installed) badge = `<span class="corner-badge green">Installed</span>`;
    let primary;
    if (job) primary = `<button class="mini-btn primary" data-action="go-downloads" title="View download" aria-label="View download">${svg('download')}</button>`;
    else if (running) primary = `<button class="mini-btn primary stop" data-action="stop" data-id="${g.id}" title="Stop" aria-label="Stop">${svg('stopSquare')}</button>`;
    else if (installed) primary = `<button class="mini-btn primary" data-action="play" data-id="${g.id}" title="Play" aria-label="Play">${svg('play')}</button>`;
    else primary = `<button class="mini-btn primary" data-action="install" data-id="${g.id}" title="Install" aria-label="Install">${svg('download')}</button>`;
    const sub = [yearOf(g), fmtSizeGB(g.size_gb), primaryGenre(g)].filter(Boolean);
    return `<article class="poster-card" data-open-game="${g.id}" role="link" tabindex="0" aria-label="${esc(g.title)}">
      <div class="poster img-wrap">
        <span class="img-ph">${esc(initialOf(g.title))}</span>
        <img class="img-cover" loading="lazy" decoding="async" referrerpolicy="no-referrer" src="${esc(g.poster || '')}" alt="">
        ${badge}
        <div class="poster-hover">${primary}</div>
      </div>
      <div class="poster-meta">
        <h3 class="poster-title">${esc(g.title)}</h3>
        <div class="poster-sub">${sub.map((x, i) => `${i ? '<span class="dot-sep">·</span>' : ''}<span>${esc(x)}</span>`).join('')}</div>
      </div>
    </article>`;
  }
  function shelfSection(id, title, sub, games, linkLabel = 'Browse all', linkHref = '#/store') {
    if (!games.length) return '';
    return `<section>
      <div class="section-head">
        <div><h2 class="section-title">${esc(title)}</h2>${sub ? `<p class="section-sub">${esc(sub)}</p>` : ''}</div>
        <div class="section-actions">
          <button class="arrow-btn" data-action="scroll-shelf" data-target="${id}" data-dir="-1" aria-label="Scroll left">${svg('chevronLeft')}</button>
          <button class="arrow-btn" data-action="scroll-shelf" data-target="${id}" data-dir="1" aria-label="Scroll right">${svg('chevronRight')}</button>
          <a class="text-btn" href="${linkHref}">${esc(linkLabel)} ${svg('chevronRight')}</a>
        </div>
      </div>
      <div class="shelf-wrap"><div class="shelf" id="${id}">${games.map(posterCard).join('')}</div></div>
    </section>`;
  }
  function continueCard(entry) {
    const g = BY_ID.get(entry.id) || { id: entry.id, title: entry.title || 'Game', cover: entry.cover || entry.poster, poster: entry.poster };
    const title = entry.title || (BY_ID.get(entry.id) && BY_ID.get(entry.id).title) || 'Game';
    const source = entry.source === 'steam' ? 'Steam' : entry.source === 'custom' ? 'Custom game' : 'AnkerGames';
    const pt = entry.playtime_minutes ? fmtPlaytime(entry.playtime_minutes) : '';
    const sub = entry.source === 'custom'
      ? (pt ? `${pt} · Custom game` : 'Custom game')
      : entry.source === 'steam' ? `Steam · ${fmtBytes(entry.bytes || 0)}` : `${fmtPlaytime(entry.playtime_minutes)} · ${fmtBytes(entry.bytes || 0)}`;
    const image = entry.cover || entry.poster || (g && (g.cover || g.poster)) || '';
    const openAttr = BY_ID.has(entry.id) ? `data-open-game="${entry.id}" role="link" tabindex="0"` : '';
    const running = isEntryRunning(entry);
    const btn = running
      ? `<button class="continue-play stop" data-action="stop" data-id="${entry.id}" title="Stop" aria-label="Stop ${esc(title)}">${svg('stopSquare')}</button>`
      : `<button class="continue-play" data-action="play" data-id="${entry.id}" title="Play" aria-label="Play ${esc(title)}">${svg('play')}</button>`;
    return `<article class="continue-card" ${openAttr} aria-label="${esc(title)}">
      <span class="img-ph">${esc(initialOf(title))}</span>
      <img class="continue-bg" loading="lazy" decoding="async" referrerpolicy="no-referrer" src="${esc(image)}" alt="">
      <div class="continue-shade"></div>
      <div class="continue-top"><span class="continue-badge">${esc(source)}</span></div>
      <div class="continue-body">
        <div style="min-width:0"><div class="continue-title">${esc(title)}</div><div class="continue-sub">${esc(sub)}</div></div>
        ${btn}
      </div>
    </article>`;
  }

  /* ---------------- home ---------------- */
  let heroTimer = null, heroIndex = 0;
  function heroGames() {
    const ids = [...new Set([4149, ...(DATA.home.spotlight || []), 4192, 4197])];
    return ids.map(id => BY_ID.get(id)).filter(Boolean).slice(0, 4);
  }
  function heroSecondaryBtn(g) {
    if (isInstalled(g.id)) return `<button class="btn glass lg" data-action="play" data-id="${g.id}">${svg('play')} Play now</button>`;
    const job = getActiveJobForGame(g.id);
    if (job) return `<button class="btn glass lg" data-action="go-downloads">${svg('download')} ${Math.floor(job.progress)}% · Downloading</button>`;
    return `<button class="btn glass lg" data-action="install" data-id="${g.id}">${svg('download')} Install</button>`;
  }
  function renderHome() {
    const heroes = heroGames();
    heroIndex = 0;
    const installedList = installedSorted();
    const libBytes = totalLibraryBytes();
    const activeJobs = [...state.downloads.values()];
    const trending = (DATA.home.trending || []).map(id => BY_ID.get(id)).filter(Boolean);
    const updated = (DATA.home.updated || []).map(id => BY_ID.get(id)).filter(Boolean).slice(0, 14);
    const fallbackTrending = [...GAMES].filter(g => !g.nsfw).sort((a, b) => b.weekly_downloads - a.weekly_downloads).slice(0, 16);
    const trendList = trending.length ? trending : fallbackTrending;
    const scanCount = GAMES.filter(g => !g.nsfw).length;
    const genres = ['Action', 'Adventure', 'RPG', 'Shooter', 'Simulation', 'Racing', 'Horror', 'Strategy', 'Co-op', 'Indie', 'VR'];

    const slides = heroes.map((g, i) => {
      const desc = g.overview ? truncate(g.overview, 155) : `${(g.genres || []).slice(0, 3).join(' · ') || 'PC'} title — ready to install from your local catalogue.`;
      const meta = [
        [`calendar`, yearOf(g)],
        [`hardDrive`, fmtSizeGB(g.size_gb)],
        [`download`, `${fmtNum(g.downloads)} downloads`],
        [`zap`, `${fmtNum(g.weekly_downloads)} this week`]
      ];
      return `<div class="hero-slide${i === 0 ? ' active' : ''}" data-slide="${i}">
        <img class="hero-bg" decoding="async" referrerpolicy="no-referrer" src="${esc(g.cover || g.poster || '')}" alt="">
        <div class="hero-shade"></div>
        <div class="hero-content">
          <span class="hero-kicker"><span class="status-dot"></span> Spotlight · ${esc(primaryGenre(g))}</span>
          <h2 class="hero-title">${esc(g.title)}</h2>
          <p class="hero-sub">${esc(desc)}</p>
          <div class="hero-meta">${meta.map(m => `<span class="hero-chip">${svg(m[0])}${esc(m[1])}</span>`).join('')}</div>
          <div class="hero-actions">
            <button class="btn light lg" data-action="open-game" data-id="${g.id}">View game ${svg('chevronRight')}</button>
            ${heroSecondaryBtn(g)}
          </div>
        </div>
      </div>`;
    }).join('');
    const dots = heroes.length > 1 ? `<div class="hero-dots">${heroes.map((g, i) => `<button class="hero-dot${i === 0 ? ' active' : ''}" data-action="hero-dot" data-index="${i}" aria-label="Show ${esc(g.title)}"></button>`).join('')}</div>` : '';

    const libMini = installedList.slice(0, 2).map(e => {
      const g = BY_ID.get(e.id);
      const title = e.title || (g && g.title) || 'Game';
      const poster = e.cover || e.poster || (g && g.poster) || null;
      const sub = e.source === 'steam' ? 'Steam library' : e.source === 'custom' ? 'Custom game' : (e.playtime_minutes ? fmtPlaytime(e.playtime_minutes) : 'Installed');
      const openAttr = BY_ID.has(e.id) ? `data-open-game="${e.id}" role="link" tabindex="0"` : '';
      return `<div class="mini-row" ${openAttr}>
        <span class="mini-thumb">${poster ? `<img loading="lazy" referrerpolicy="no-referrer" src="${esc(poster)}" alt="">` : esc(initialOf(title))}</span>
        <span class="mini-info"><span class="mini-title">${esc(title)}</span><span class="mini-sub">${esc(sub)}</span></span>
      </div>`;
    }).join('');

    const queueHtml = activeJobs.length
      ? `<div class="queue-list">${activeJobs.slice(0, 2).map(j => {
          const g = BY_ID.get(j.gameId);
          return `<div class="queue-row"><div class="queue-top"><strong>${esc(g ? g.title : 'Download')}</strong><span>${Math.floor(j.progress)}%${j.status === 'paused' ? ' · paused' : ''}</span></div><div class="queue-bar"><i style="width:${j.progress.toFixed(1)}%"></i></div></div>`;
        }).join('')}</div>`
      : `<div class="queue-empty"><strong>All caught up</strong><span>Installs you start will show up here.</span></div>`;

    return `<div class="page home-page">
      <section class="hero-grid">
        <div class="hero" aria-label="Featured games">${slides}${dots}</div>
        <div class="home-side">
          <div class="side-panel panel">
            <div class="side-head"><h3 class="side-title">Your library</h3><a class="side-link" href="#/library">Open library</a></div>
            <div class="stat-pair">
              <div><div class="stat-num">${state.installed.length}</div><div class="stat-label">In your library</div></div>
              <div><div class="stat-num">${fmtBytes(libBytes)}</div><div class="stat-label">Disk used</div></div>
            </div>
            <div class="mini-list">${libMini}</div>
          </div>
          <div class="side-panel panel">
            <div class="side-head"><h3 class="side-title">Download queue</h3><a class="side-link" href="${activeJobs.length ? '#/downloads' : '#/store'}">${activeJobs.length ? 'Manage' : 'Browse games'}</a></div>
            ${queueHtml}
          </div>
        </div>
      </section>

      ${installedList.length ? `<section>
        <div class="section-head">
          <div><h2 class="section-title">Continue playing</h2></div>
          <div class="section-actions"><a class="text-btn" href="#/library">Open library ${svg('chevronRight')}</a></div>
        </div>
        <div class="shelf-wrap"><div class="shelf">${installedList.slice(0, 6).map(continueCard).join('')}</div></div>
      </section>` : ''}

      ${shelfSection('shelf-trending', 'Trending this week', '', trendList.slice(0, 16), 'Browse all', '#/store')}

      ${shelfSection('shelf-updated', 'Recently updated', '', updated, 'View catalogue', '#/store')}

      <section class="genre-strip panel">
        <div class="genre-head"><strong>Browse by genre</strong></div>
        <div class="genre-chips">${genres.map(x => `<button class="filter-chip" data-action="browse-genre" data-genre="${esc(x)}">${esc(x)}</button>`).join('')}</div>
      </section>
    </div>`;
  }
  function setHeroSlide(i) {
    const slides = [...document.querySelectorAll('.hero-slide')];
    if (!slides.length) return;
    heroIndex = (i + slides.length) % slides.length;
    slides.forEach((s, idx) => s.classList.toggle('active', idx === heroIndex));
    document.querySelectorAll('.hero-dot').forEach((d, idx) => d.classList.toggle('active', idx === heroIndex));
  }
  function scheduleHero() {
    clearInterval(heroTimer);
    if (document.querySelectorAll('.hero-slide').length < 2) return;
    heroTimer = setInterval(() => setHeroSlide(heroIndex + 1), 7000);
  }

  /* ---------------- store ---------------- */
  const GENRES = ['All', 'Action', 'Adventure', 'RPG', 'Shooter', 'Simulation', 'Racing', 'Horror', 'Strategy', 'Co-op', 'Indie', 'VR'];
  const SORTS = { popular: 'Most downloaded', trending: 'Trending this week', newest: 'Newest releases', name: 'Name A–Z', size: 'Smallest first' };
  const matchesGenre = (g, genre) => {
    if (genre === 'All') return true;
    const gs = (g.genres || []).map(x => x.toLowerCase());
    const t = genre.toLowerCase();
    if (t === 'co-op') return g.co_op === true || gs.includes('co-op');
    if (t === 'shooter') return gs.some(x => x === 'shooters' || x === 'shooter' || x === 'fps' || x === 'third-person-shooter');
    if (t === 'rpg') return gs.some(x => x === 'rpg' || x.includes('rpg'));
    return gs.some(x => x === t || x.includes(t));
  };
  function getStoreResults() {
    const q = state.store.query.trim().toLowerCase();
    const tokens = q.split(/\s+/).filter(Boolean);
    let list = visibleGames;
    if (state.store.genre !== 'All') list = list.filter(g => matchesGenre(g, state.store.genre));
    if (tokens.length) list = list.filter(g => { const hay = SEARCH.get(g.id) || ''; return tokens.every(t => hay.includes(t)); });
    const sort = state.store.sort;
    list = [...list].sort((a, b) => {
      if (sort === 'trending') return (b.weekly_downloads - a.weekly_downloads) || (b.downloads - a.downloads);
      if (sort === 'newest') return String(b.release_date || b.published_at || '').localeCompare(String(a.release_date || a.published_at || ''));
      if (sort === 'name') return String(a.title).localeCompare(String(b.title));
      if (sort === 'size') return (a.size_gb || 0) - (b.size_gb || 0);
      return (b.downloads || 0) - (a.downloads || 0);
    });
    return { total: list.length, items: list.slice(0, state.store.limit) };
  }
  function storeResultsBarHtml(res) {
    const hasFilters = state.store.query.trim() || state.store.genre !== 'All';
    const filterBits = [];
    if (state.store.genre !== 'All') filterBits.push(`in <strong>${esc(state.store.genre)}</strong>`);
    if (state.store.query.trim()) filterBits.push(`matching “<strong>${esc(state.store.query.trim())}</strong>”`);
    return `<div class="results-bar">
      <div class="results-left"><span><strong>${fmtNum(res.total)}</strong> ${res.total === 1 ? 'game' : 'games'} ${filterBits.join(' ')}</span>${hasFilters ? `<span class="results-sep">·</span><button class="text-btn" data-action="clear-filters">${svg('x')} Reset filters</button>` : ''}</div>
      <span class="store-hint">Synced ${esc(syncedLabel)}</span>
    </div>`;
  }
  function storeGridHtml(res) {
    if (!res.items.length) {
      return `<div class="grid-empty"><div class="empty-state panel"><div class="empty-icon">${svg('search')}</div><h3 class="empty-title">No games matched</h3><p class="empty-text">Try a shorter search or clear the filters.</p><div class="empty-actions"><button class="btn primary" data-action="clear-filters">Reset filters</button></div></div></div>`;
    }
    return res.items.map(posterCard).join('');
  }
  function renderStore() {
    const res = getStoreResults();
    const searchVal = esc(state.store.query);
    return `<div class="page store-page">
      <div class="store-toolbar panel">
        <label class="store-search" for="storeSearch">
          ${svg('search')}
          <input id="storeSearch" type="search" value="${searchVal}" placeholder="Search by title, genre or developer…" autocomplete="off" spellcheck="false">
          <button class="clear-btn" type="button" data-action="clear-search" id="storeClearBtn" aria-label="Clear search" ${state.store.query ? '' : 'hidden'}>${svg('x')}</button>
        </label>
        <div class="store-selects">
          <label class="select-wrap">Sort
            <select class="select-field" id="storeSort" aria-label="Sort games">
              ${Object.entries(SORTS).map(([k, v]) => `<option value="${k}" ${state.store.sort === k ? 'selected' : ''}>${esc(v)}</option>`).join('')}
            </select>
          </label>
        </div>
      </div>

      <div class="chip-row" id="genreChips">
        ${GENRES.map(x => `<button class="filter-chip${state.store.genre === x ? ' active' : ''}" data-action="set-genre" data-genre="${esc(x)}">${esc(x)}</button>`).join('')}
      </div>

      <div id="storeResultsBar">${storeResultsBarHtml(res)}</div>
      <div class="grid" id="storeGrid">${storeGridHtml(res)}</div>
      <div class="load-more-wrap" id="loadMoreWrap">${res.items.length < res.total ? `<button class="btn" data-action="store-more">Show more games (${fmtNum(res.total - res.items.length)} left)</button>` : ''}</div>
    </div>`;
  }
  function updateStoreGridOnly() {
    if (state.route.name !== 'store') return;
    const res = getStoreResults();
    const bar = document.getElementById('storeResultsBar');
    const grid = document.getElementById('storeGrid');
    const more = document.getElementById('loadMoreWrap');
    const clear = document.getElementById('storeClearBtn');
    if (bar) bar.innerHTML = storeResultsBarHtml(res);
    if (grid) grid.innerHTML = storeGridHtml(res);
    if (more) more.innerHTML = res.items.length < res.total ? `<button class="btn" data-action="store-more">Show more games (${fmtNum(res.total - res.items.length)} left)</button>` : '';
    if (clear) clear.hidden = !state.store.query;
  }

  /* ---------------- detail ---------------- */
  function detailPrimaryBtn(g) {
    const entry = installedEntry(g.id);
    if (entry) {
      if (isEntryRunning(entry)) return `<button class="btn stop-btn lg" data-action="stop" data-id="${g.id}">${svg('stopSquare')} Stop</button>`;
      return `<button class="btn primary lg" data-action="play" data-id="${g.id}">${svg('play')} Play now</button>`;
    }
    const job = getActiveJobForGame(g.id);
    if (job) return `<button class="btn primary lg" data-action="go-downloads" data-detail-job="${esc(job.id)}">${svg('download')} ${Math.floor(job.progress)}% · View download</button>`;
    return `<button class="btn primary lg" data-action="install" data-id="${g.id}">${svg('download')} Install · ${esc(fmtSizeGB(g.size_gb))}</button>`;
  }
  function similarGames(g) {
    const my = new Set((g.genres || []).map(x => x.toLowerCase()));
    return visibleGames.filter(x => x.id !== g.id).map(x => {
      const shared = (x.genres || []).filter(y => my.has(y.toLowerCase())).length;
      return { g: x, score: shared * 1000000 + x.weekly_downloads };
    }).filter(o => o.score >= 1000000).sort((a, b) => b.score - a.score).slice(0, 4).map(o => o.g);
  }
  function backInfo() {
    const target = state.backTarget || '#/store';
    const label = target === '#/library' ? 'Library' : target === '#/home' ? 'Home' : target === '#/downloads' ? 'Downloads' : 'Discover';
    return { target, label };
  }
  function mergedDetail(id) {
    const base = BY_ID.get(id);
    const d = state.detailCache.get(id);
    if (!d) return base;
    const m = Object.assign({}, base || {}, d);
    if (d.version && typeof d.version === 'object') m.version = d.version.label || (base && base.version) || null;
    if (!m.cover && m.poster) m.cover = m.poster;
    return m;
  }
  async function loadDetail(id) {
    if (state.detailLoading.has(id) || state.detailCache.has(id)) return;
    state.detailLoading.add(id);
    try {
      const data = await invoke('get_game_detail', { id: Number(id) });
      if (data && typeof data === 'object') state.detailCache.set(id, data);
      if (state.route.name === 'game' && state.route.id === Number(id)) {
        const scrolled = $view.scrollTop;
        render();
        $view.scrollTop = scrolled;
      }
    } catch (e) {
      // Keep showing the cached catalogue summary.
    } finally {
      state.detailLoading.delete(id);
    }
  }
  function renderDetail(id) {
    const g = mergedDetail(id);
    const back = backInfo();
    if (!g) {
      return `<div class="page"><div class="empty-state panel"><div class="empty-icon">${svg('alert')}</div><h3 class="empty-title">Game not found</h3><p class="empty-text">That title isn't in the local catalogue cache.</p><div class="empty-actions"><a class="btn primary" href="${back.target}">Back to ${back.label}</a></div></div></div>`;
    }
    if (BY_ID.has(id) && !state.detailCache.has(id)) loadDetail(id);
    const entry = installedEntry(g.id);
    const installed = !!entry;
    const displayTitle = (entry && entry.title) || g.title;
    const job = getActiveJobForGame(g.id);
    const chips = [];
    if (yearOf(g) !== '—') chips.push(['calendar', yearOf(g)]);
    if (g.size_gb) chips.push(['hardDrive', fmtSizeGB(g.size_gb)]);
    if (g.weekly_downloads) chips.push(['zap', `${fmtNum(g.weekly_downloads)} this week`]);
    if (g.downloads) chips.push(['download', `${fmtNum(g.downloads)} downloads`]);
    if (g.steam_deck) chips.push(['gamepad', `Steam Deck · ${g.steam_deck}`]);
    if (g.version) chips.push(['tag', g.version]);
    const overview = g.overview || `${g.title} is a ${(g.genres || []).slice(0, 3).join(', ') || 'PC'} game${yearOf(g) !== '—' ? ` (${yearOf(g)})` : ''}. Detailed metadata for this title isn't cached yet.`;
    const shots = g.screenshots && g.screenshots.length ? `<div class="shot-grid">${g.screenshots.slice(0, 5).map(src => `<button class="shot" data-action="open-shot" data-src="${esc(src)}" aria-label="Open screenshot"><img loading="lazy" decoding="async" referrerpolicy="no-referrer" src="${esc(src)}" alt=""></button>`).join('')}</div>` : '';
    const reqLines = String(g.system_requirements || '').split(/\r?\n/).map(stripStep).filter(Boolean);
    const reqHtml = reqLines.length ? `<div class="content-card panel"><h3 class="card-title">System requirements</h3><div class="req-list">${reqLines.map(l => `<div class="req-line${/^(minimum|recommended|system requirements)/i.test(l) ? ' heading' : ''}">${esc(l)}</div>`).join('')}</div></div>` : '';
    const infoRows = [];
    if (yearOf(g) !== '—') infoRows.push(['Release', yearOf(g)]);
    if (g.developer) infoRows.push(['Developer', g.developer]);
    if (g.publisher && g.publisher !== g.developer) infoRows.push(['Publisher', g.publisher]);
    infoRows.push(['Platform', 'PC · Windows']);
    if (g.size_gb) infoRows.push(['Download', fmtSizeGB(g.size_gb)]);
    if (g.version) infoRows.push(['Version', g.version]);
    if (g.steam_app_id) infoRows.push(['Steam App ID', g.steam_app_id]);
    if ((g.genres || []).length) infoRows.push(['Genres', g.genres.slice(0, 3).join(', ')]);
    const sims = similarGames(g);
    return `<div class="page detail-page">
      <a class="back-link" href="${back.target}" data-action="back">${svg('chevronLeft')} Back to ${esc(back.label)}</a>
      <section class="detail-hero">
        <img class="detail-bg" decoding="async" referrerpolicy="no-referrer" src="${esc((entry && entry.cover) || g.cover || g.poster || '')}" alt="">
        <div class="detail-shade"></div>
        <div class="detail-inner">
          <div class="detail-poster img-wrap"><span class="img-ph">${esc(initialOf(displayTitle))}</span><img class="img-cover" decoding="async" referrerpolicy="no-referrer" src="${esc((entry && entry.poster) || g.poster || '')}" alt=""></div>
          <div class="detail-info">
            <span class="detail-kicker">PC · ${esc(primaryGenre(g))}${yearOf(g) !== '—' ? ` · ${esc(yearOf(g))}` : ''}</span>
            <h1 class="detail-title">${esc(displayTitle)}</h1>
            <p class="detail-sub">${esc(g.overview ? truncate(g.overview, 160) : (g.subtitle || 'PC game'))}</p>
            <div class="detail-chips">${chips.map(c => `<span class="detail-chip">${svg(c[0])}${esc(c[1])}</span>`).join('')}</div>
            <div class="detail-actions">
              ${detailPrimaryBtn(g)}
              ${installed ? `<button class="btn glass lg icon-only" data-action="open-folder" data-id="${g.id}" title="Open game folder" aria-label="Open game folder">${svg('folder')}</button>` : ''}
              ${installed ? `<button class="btn glass lg icon-only" data-action="game-settings" data-id="${g.id}" title="Game settings" aria-label="Game settings">${svg('settings')}</button>` : ''}
            </div>
          </div>
        </div>
      </section>

      <div class="detail-grid">
        <div class="stack">
          <div class="content-card panel">
            <h3 class="card-title">About</h3>
            <p class="prose">${esc(overview)}</p>
            ${shots}
          </div>
          ${reqHtml}
        </div>

        <aside class="stack">
          <div class="content-card panel">
            <h3 class="card-title">Details</h3>
            <dl class="info-list">${infoRows.map(r => `<div class="info-row"><dt>${esc(r[0])}</dt><dd>${esc(r[1])}</dd></div>`).join('')}</dl>
          </div>
          ${sims.length ? `<div class="content-card panel">
            <h3 class="card-title">More like this</h3>
            <div class="similar-list">${sims.map(s => `<div class="similar-row" data-open-game="${s.id}" role="link" tabindex="0"><div class="similar-thumb">${s.poster ? `<img loading="lazy" referrerpolicy="no-referrer" src="${esc(s.poster)}" alt="">` : esc(initialOf(s.title))}</div><div class="similar-info"><div class="similar-title">${esc(s.title)}</div><div class="similar-meta">${esc(primaryGenre(s))} · ${esc(fmtSizeGB(s.size_gb))}</div></div>${svg('chevronRight')}</div>`).join('')}</div>
          </div>` : ''}
        </aside>
      </div>
    </div>`;
  }

  /* ---------------- library ---------------- */
  function fmtPlaytimeShort(m) {
    m = Number(m || 0);
    if (m < 60) return `${m}m`;
    const h = Math.floor(m / 60), r = m % 60;
    return r ? `${h}h ${r}m` : `${h}h`;
  }
  function renderLibrary() {
    const entries = installedSorted();
    const filter = state.libraryFilter;
    const shown = entries.filter(e => filter === 'all'
      || (filter === 'archie' && e.source === 'archie')
      || (filter === 'steam' && e.source === 'steam')
      || (filter === 'custom' && e.source === 'custom'));
    const counts = {
      all: entries.length,
      archie: entries.filter(e => e.source === 'archie').length,
      steam: entries.filter(e => e.source === 'steam').length,
      custom: entries.filter(e => e.source === 'custom').length
    };

    const cardHtml = e => {
      const g = BY_ID.get(e.id);
      const title = e.title || (g && g.title) || 'Unknown game';
      const poster = e.cover || e.poster || (g ? (g.cover || g.poster) : null);
      const isSteam = e.source === 'steam';
      const isCustom = e.source === 'custom';
      const size = fmtBytes(e.bytes || ((g && g.size_gb) || 0) * 1e9);
      const pt = e.playtime_minutes ? fmtPlaytime(e.playtime_minutes) : '';
      const sub = isCustom
        ? (pt ? `${pt} · Custom game` : 'Custom game')
        : isSteam ? (pt ? `${pt} · ${size}` : `Steam · ${size}`) : `${fmtPlaytime(e.playtime_minutes)} · ${size}`;
      const canOpen = isSteam ? !!e.catalog_id : (isCustom ? false : !!g);
      const openAttr = canOpen ? `data-open-game="${e.id}" role="link" tabindex="0"` : '';
      const fav = state.favorites.has(e.id);
      const running = isEntryRunning(e);
      const playBtn = running
        ? `<button class="lib-action primary stop" data-action="stop" data-id="${e.id}" title="Stop" aria-label="Stop ${esc(title)}">${svg('stopSquare')}</button>`
        : `<button class="lib-action primary" data-action="play" data-id="${e.id}" title="Play" aria-label="Play ${esc(title)}">${svg('play')}</button>`;
      const badge = isCustom ? '<span class="lib-badge">Custom</span>'
        : isSteam ? '<span class="lib-badge">Steam</span>'
        : '<span class="lib-badge accent">AnkerGames</span>';
      return `<article class="lib-card" ${openAttr} aria-label="${esc(title)}">
        <span class="img-ph">${esc(initialOf(title))}</span>
        ${poster ? `<img class="lib-bg" loading="lazy" decoding="async" referrerpolicy="no-referrer" src="${esc(poster)}" alt="">` : ''}
        <div class="lib-shade"></div>
        <div class="lib-top">
          ${badge}
          <button class="lib-fav${fav ? ' on' : ''}" data-action="favorite" data-id="${e.id}" title="${fav ? 'Remove from favourites' : 'Add to favourites'}" aria-label="${fav ? 'Remove from favourites' : 'Add to favourites'}">${svg('heart')}</button>
        </div>
        <div class="lib-bottom">
          <div class="lib-info"><div class="lib-title">${esc(title)}</div><div class="lib-sub">${esc(sub)}</div></div>
          <div class="lib-actions">
            <button class="lib-action" data-action="open-folder" data-id="${e.id}" title="Open folder" aria-label="Open folder">${svg('folder')}</button>
            <button class="lib-action" data-action="game-settings" data-id="${e.id}" title="Game settings" aria-label="Game settings for ${esc(title)}">${svg('settings')}</button>
            ${playBtn}
          </div>
        </div>
      </article>`;
    };

    const groupHtml = (title, list, isFav = false) => !list.length ? '' : `<section class="lib-section">
      <div class="lib-section-head"><h2>${isFav ? `${svg('heart')}` : ''}${esc(title)}</h2><span>${list.length}</span></div>
      <div class="lib-grid">${list.map(cardHtml).join('')}</div>
    </section>`;

    const favShown = shown.filter(e => state.favorites.has(e.id));
    const rest = shown.filter(e => !state.favorites.has(e.id));
    let sections = '';
    if (favShown.length) sections += groupHtml('Favourites', favShown, true);
    if (filter === 'all') {
      sections += groupHtml('AnkerGames', rest.filter(e => e.source === 'archie'));
      sections += groupHtml('Steam library', rest.filter(e => e.source === 'steam'));
      sections += groupHtml('Your games', rest.filter(e => e.source === 'custom'));
    } else if (filter === 'archie') {
      sections += groupHtml('AnkerGames', rest);
    } else if (filter === 'steam') {
      sections += groupHtml('Steam library', rest);
    } else if (filter === 'custom') {
      sections += groupHtml('Your games', rest);
    }

    let empty;
    if (filter === 'archie' && !state.library.ready) {
      empty = `<div class="empty-state panel"><div class="empty-icon">${svg('folder')}</div><h3 class="empty-title">Choose your games folder</h3><p class="empty-text">Point Archie Launcher at an existing folder before installing or playing AnkerGames titles. Pick a folder you already have — ideally one excluded from Windows Defender.</p><div class="empty-actions"><button class="btn primary" data-action="pick-folder">${svg('folder')} Choose folder</button><a class="btn" href="#/store">${svg('compass')} Discover</a></div></div>`;
    } else if (filter === 'steam' && counts.steam === 0) {
      empty = `<div class="empty-state panel"><div class="empty-icon">${svg('gamepad')}</div><h3 class="empty-title">No Steam games detected</h3><p class="empty-text">Launch Steam once so its library folders are registered, then rescan.</p><div class="empty-actions"><button class="btn primary" data-action="rescan-library">${svg('refresh')} Rescan</button><button class="btn" data-action="lib-filter" data-filter="all">Show all</button></div></div>`;
    } else if (filter === 'custom' && counts.custom === 0) {
      empty = `<div class="empty-state panel"><div class="empty-icon">${svg('gamepad')}</div><h3 class="empty-title">Add your own games</h3><p class="empty-text">Point Archie at any game executable on your PC. It fills in the name and background where it can, and you can change them any time.</p><div class="empty-actions"><button class="btn primary" data-action="add-custom-game">${svg('plus')} Add your own game</button></div></div>`;
    } else {
      empty = `<div class="empty-state panel"><div class="empty-icon">${svg('grid')}</div><h3 class="empty-title">No games here yet</h3><p class="empty-text">Install something from Discover, choose a games folder with existing AnkerGames titles, or add a game you already have on your PC.</p><div class="empty-actions"><a class="btn primary" href="#/store">${svg('compass')} Discover</a><button class="btn" data-action="add-custom-game">${svg('plus')} Add your own game</button></div></div>`;
    }

    const folderNote = !state.library.ready ? `<div class="lib-folder-note panel">
      <div class="lib-folder-copy">
        <span class="lib-folder-icon">${svg('folder')}</span>
        <div><strong>${state.library.configured ? 'Games folder not found' : 'No games folder selected'}</strong>
        <p>${state.library.configured ? `Couldn't find <b>${esc(state.library.root)}</b>. Pick an existing folder to install or play AnkerGames titles.` : 'Choose an existing folder for AnkerGames titles — ideally one excluded from Windows Defender.'}</p></div>
      </div>
      <button class="btn primary sm" data-action="pick-folder">${svg('folder')} Choose folder</button>
    </div>` : '';

    return `<div class="page library-page">
      ${folderNote}
      <div class="lib-toolbar">
        <div class="lib-toolbar-left">
          <div class="seg" role="tablist" aria-label="Library filter">
            <button class="${filter === 'all' ? 'active' : ''}" data-action="lib-filter" data-filter="all">All <span class="dot-sep">${counts.all}</span></button>
            <button class="${filter === 'archie' ? 'active' : ''}" data-action="lib-filter" data-filter="archie">AnkerGames <span class="dot-sep">${counts.archie}</span></button>
            <button class="${filter === 'steam' ? 'active' : ''}" data-action="lib-filter" data-filter="steam">Steam <span class="dot-sep">${counts.steam}</span></button>
            <button class="${filter === 'custom' ? 'active' : ''}" data-action="lib-filter" data-filter="custom">Custom <span class="dot-sep">${counts.custom}</span></button>
          </div>
        </div>
        <div class="lib-toolbar-right">
          <button class="btn sm" type="button" data-action="rescan-library" title="Rescan games folder and Steam library">${svg('refresh')} Rescan</button>
          <button class="btn sm" type="button" data-action="add-custom-game" title="Add a game already installed on your PC">${svg('plus')} Add your own game</button>
          <a class="btn primary sm" href="#/store">${svg('compass')} Discover</a>
        </div>
      </div>
      ${shown.length ? sections : empty}
    </div>`;
  }

  /* ---------------- downloads ---------------- */
  function fmtSpeed(bps) {
    bps = Number(bps || 0);
    if (bps >= 1e9) return (bps / 1e9).toFixed(2) + ' GB/s';
    if (bps >= 1e6) return (bps / 1e6).toFixed(1) + ' MB/s';
    if (bps >= 1e3) return Math.round(bps / 1e3) + ' KB/s';
    return Math.round(bps) + ' B/s';
  }
  function jobView(job) {
    const g = BY_ID.get(job.gameId);
    const title = (g && g.title) || job.title || 'Download';
    const doneBytes = Number(job.bytesDone || 0);
    const totalBytes = Number(job.bytesTotal || 0);
    const speed = Number(job.speedBps || 0);
    const paused = job.status === 'paused' || job.paused;
    const pct = Math.max(0, Math.min(100, Number(job.progress) || 0));
    const eta = !paused && speed > 0 && totalBytes > doneBytes ? Math.ceil((totalBytes - doneBytes) / speed) : null;
    const etaText = paused ? 'Paused' : eta ? `~${eta >= 60 ? `${Math.floor(eta / 60)}m ${eta % 60}s` : eta + 's'} left` : job.phase === 'downloading' ? 'Measuring speed…' : 'Working…';
    const statPhase = paused ? 'Paused' : job.phase === 'downloading' ? `<b>${fmtSpeed(speed)}</b>` : `<b>${esc(phaseLabel(job))}</b>`;
    const sizeText = totalBytes > 0 ? `<span><b>${fmtBytes(doneBytes)}</b> of ${fmtBytes(totalBytes)}</span>` : `<span>${esc(job.message || 'Starting…')}</span>`;
    const statsHtml = `<span><b>${Math.floor(pct)}%</b></span>${sizeText}<span>${statPhase}</span><span>${etaText}</span>`;
    return { g, title, poster: (g && g.poster) || '', paused, pct, phase: phaseLabel(job), statsHtml };
  }
  function updateDownloadCard(job) {
    const card = document.querySelector(`[data-job-card="${CSS.escape(job.id)}"]`);
    if (!card) { render(); return; }
    const v = jobView(job);
    const titleEl = card.querySelector('.dl-title');
    if (titleEl && titleEl.textContent !== v.title) titleEl.textContent = v.title;
    const phaseEl = card.querySelector('.dl-phase');
    if (phaseEl && phaseEl.textContent !== v.phase) phaseEl.textContent = v.phase;
    const bar = card.querySelector('.progress');
    const fill = card.querySelector('.progress-fill');
    if (fill) {
      fill.className = `progress-fill${v.paused ? ' paused' : ''}`;
      const w = `${v.pct.toFixed(1)}%`;
      if (fill.style.width !== w) fill.style.width = w;
    }
    if (bar) bar.setAttribute('aria-valuenow', String(Math.floor(v.pct)));
    const stats = card.querySelector('.dl-stats');
    if (stats && stats.dataset.html !== v.statsHtml) {
      stats.dataset.html = v.statsHtml;
      stats.innerHTML = v.statsHtml;
    }
    const btn = card.querySelector('[data-action="toggle-job"]');
    if (btn && btn.dataset.paused !== String(v.paused)) {
      btn.dataset.paused = String(v.paused);
      btn.title = v.paused ? 'Resume' : 'Pause';
      btn.setAttribute('aria-label', v.paused ? 'Resume' : 'Pause');
      btn.innerHTML = svg(v.paused ? 'play' : 'pause');
    }
  }
  function renderDownloads() {
    const jobs = [...state.downloads.values()].sort((a, b) => (a.createdAt || 0) - (b.createdAt || 0));
    const libBytes = totalLibraryBytes();
    const activeHtml = jobs.length ? `<div class="dl-list">${jobs.map(job => {
      const v = jobView(job);
      return `<article class="dl-card panel" data-job-card="${esc(job.id)}">
        <div class="dl-poster img-wrap"><span class="img-ph">${esc(initialOf(v.title))}</span><img class="img-cover" loading="lazy" decoding="async" referrerpolicy="no-referrer" src="${esc(v.poster)}" alt=""></div>
        <div class="dl-main">
          <div class="dl-head">
            <div class="dl-title">${esc(v.title)}</div>
            <div class="dl-actions">
              <button class="dl-action" data-action="toggle-job" data-id="${job.id}" data-paused="${v.paused}" title="${v.paused ? 'Resume' : 'Pause'}" aria-label="${v.paused ? 'Resume' : 'Pause'}">${svg(v.paused ? 'play' : 'pause')}</button>
              <button class="dl-action danger" data-action="cancel-job" data-id="${job.id}" title="Cancel" aria-label="Cancel">${svg('x')}</button>
            </div>
          </div>
          <div class="dl-phase">${esc(v.phase)}</div>
          <div class="progress" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${Math.floor(v.pct)}"><i class="progress-fill${v.paused ? ' paused' : ''}" style="width:${v.pct.toFixed(1)}%"></i></div>
          <div class="dl-stats" data-html="${esc(v.statsHtml)}">${v.statsHtml}</div>
        </div>
      </article>`;
    }).join('')}</div>` : `<div class="empty-state panel">
        <div class="empty-icon">${svg('download')}</div>
        <h3 class="empty-title">No downloads</h3>
        <p class="empty-text">Games you install from Discover will show up here with live progress and speed.</p>
        <div class="empty-actions">
          <a class="btn primary" href="#/store">${svg('compass')} Discover</a>
          ${state.auth.signedIn ? '' : `<button class="btn" data-action="open-account">${svg('users')} Sign in</button>`}
        </div>
      </div>`;

    const historyHtml = state.history.length ? `<section>
      <div class="section-head section-head-tight">
        <div><h3 class="section-title">Completed</h3></div>
        <div class="section-actions"><a class="text-btn" href="#/library">Open library ${svg('chevronRight')}</a></div>
      </div>
      <div style="display:flex;flex-direction:column;gap:8px">${state.history.map(h => {
        const g = BY_ID.get(h.gameId);
        const title = (g && g.title) || h.title || 'Game';
        const poster = (g && g.poster) || '';
        return `<div class="completed-row">
          <div class="completed-thumb">${poster ? `<img loading="lazy" referrerpolicy="no-referrer" src="${esc(poster)}" alt="">` : esc(initialOf(title))}</div>
          <div class="completed-info"><div class="completed-title">${esc(title)}</div><div class="completed-sub">Installed</div></div>
          <div class="completed-right">${svg('checkCircle')} Ready <a class="btn sm" href="#/library">Library</a></div>
        </div>`;
      }).join('')}</div>
    </section>` : '';

    return `<div class="page downloads-page">
      <div class="downloads-layout">
        <div class="dl-column">
          ${jobs.length ? `<div class="section-head section-head-tight"><div><h3 class="section-title">In progress</h3></div></div>` : ''}
          ${activeHtml}
          ${historyHtml}
        </div>
        <aside class="side-column">
          <div class="side-panel panel">
            <h3 class="side-panel-title">Storage</h3>
            <div class="queue-setting-row" style="border:0;padding-top:2px"><span>Used for games</span><strong>${fmtBytes(libBytes)}</strong></div>
            <p class="dep-note">${state.installed.length} game${state.installed.length === 1 ? '' : 's'} in your library.</p>
          </div>
          <div class="side-panel panel">
            <h3 class="side-panel-title">Install options</h3>
            <div class="queue-setting-row"><span>Delete archive after install</span><strong>${state.settings.deleteArchive ? 'On' : 'Off'}</strong></div>
            <a class="text-btn" href="#/settings" style="margin-top:8px">Change in Settings ${svg('chevronRight')}</a>
          </div>
        </aside>
      </div>
    </div>`;
  }
  function toggleJob(id) { toggleJobPause(id); }

  /* ---------------- settings ---------------- */
  function toggleRow(key, title, desc) {
    const on = !!state.settings[key];
    return `<div class="set-row">
      <div class="set-copy"><strong>${esc(title)}</strong>${desc ? `<p>${esc(desc)}</p>` : ''}</div>
      <div class="set-control"><button class="toggle${on ? ' on' : ''}" type="button" data-action="toggle-setting" data-key="${key}" role="switch" aria-checked="${on}" aria-label="${esc(title)}"></button></div>
    </div>`;
  }
  function renderSettings() {
    const s = state.settings;
    const steamCount = (state.steamRaw || []).length;
    const hiddenCount = (state.hidden || []).length;
    return `<div class="page settings-page">
      <div class="settings-cols">
        <div class="settings-col">
          <section class="settings-card panel">
            <div class="settings-head"><span class="settings-icon">${svg('sun')}</span><h3 class="settings-title">Appearance</h3></div>
            <div class="set-row">
              <div class="set-copy"><strong>Theme</strong></div>
              <div class="set-control"><div class="segmented" role="group" aria-label="Theme">
                ${['light', 'dark', 'system'].map(v => `<button type="button" class="${s.theme === v ? 'active' : ''}" data-action="set-theme" data-value="${v}">${v[0].toUpperCase() + v.slice(1)}</button>`).join('')}
              </div></div>
            </div>
            ${toggleRow('compact', 'Compact density', 'Tighter spacing for smaller windows.')}
            ${toggleRow('lowPerf', 'Low performance mode', 'Turns off backdrop blur effects for smoother scrolling. Turn off to keep the full glass effects.')}
          </section>

          <section class="settings-card panel">
            <div class="settings-head"><span class="settings-icon">${svg('folder')}</span><h3 class="settings-title">Library</h3></div>
            <div class="set-row">
              <div class="set-copy"><strong>Games folder</strong><p>${s.installPath && !state.library.ready ? `Folder not found: ${esc(s.installPath)}. Pick an existing folder again.` : 'AnkerGames titles download and extract straight into this folder. Pick one you already have — ideally excluded from Windows Defender.'}</p></div>
              <div class="set-control"><div class="input-row"><input class="field" value="${esc(s.installPath || '')}" placeholder="No folder selected" aria-label="Games folder" readonly><button class="btn sm" type="button" data-action="pick-folder">${s.installPath ? 'Change' : 'Choose'}</button></div></div>
            </div>
            ${toggleRow('scanSteam', 'Scan Steam library', `Detect installed Steam games and launch them through Steam. ${steamCount ? steamCount + ' found.' : 'None found yet.'}`)}
            <div class="set-row">
              <div class="set-copy"><strong>Hidden games</strong><p>${hiddenCount ? `${hiddenCount} game${hiddenCount === 1 ? '' : 's'} removed from view. They stay hidden after a rescan until you show them again.` : 'Games removed from view are hidden from your library and skipped by future rescans.'}</p></div>
              <div class="set-control"><button class="btn sm" type="button" data-action="manage-hidden"${hiddenCount ? '' : ' disabled'}>${svg('eyeOff')} ${hiddenCount ? `Manage (${hiddenCount})` : 'None hidden'}</button></div>
            </div>
          </section>

          <section class="settings-card panel">
            <div class="settings-head"><span class="settings-icon">${svg('download')}</span><h3 class="settings-title">Downloads &amp; account</h3></div>
            ${toggleRow('deleteArchive', 'Delete archive after install', 'Remove the downloaded archive once extraction succeeds to save disk space.')}
            <div class="set-row">
              <div class="set-copy"><strong>AnkerGames account</strong><p>${state.auth.signedIn ? `Signed in${state.auth.deviceName ? ' · ' + esc(state.auth.deviceName) : ''}.` : 'Not signed in. Sign in to download games.'}</p></div>
              <div class="set-control"><button class="btn sm" type="button" data-action="open-account">${svg('users')} ${state.auth.signedIn ? 'Manage' : 'Sign in'}</button></div>
            </div>
          </section>
        </div>

        <div class="settings-col">
          <section class="settings-card panel">
            <div class="settings-head"><span class="settings-icon">${svg('refresh')}</span><h3 class="settings-title">Launcher</h3></div>
            ${toggleRow('closeToTray', 'Close to tray', 'Closing hides Archie in the tray so downloads and playtime keep running and reopening is instant. When off, closing quits Archie, cancels all active downloads and stops playtime tracking.')}
            ${toggleRow('startMinimized', 'Start minimised', 'Launch hidden in the system tray; opening Archie again restores the window.')}
            <div class="set-row">
              <div class="set-copy"><strong>Patch &amp; repair</strong><p>Checks GitHub for the latest release and repairs or reinstalls missing/stale files. Settings and game data are kept.</p></div>
              <div class="set-control"><button class="btn sm" type="button" data-action="patch-launcher">${svg('refresh')} Patch</button></div>
            </div>
            <div class="set-row">
              <div class="set-copy"><strong>Quit Archie Launcher</strong><p>Fully exits Archie and its background tray process.</p></div>
              <div class="set-control"><button class="btn sm" type="button" data-action="quit-launcher">${svg('x')} Quit</button></div>
            </div>
            <div class="set-row">
              <div class="set-copy"><strong>Uninstall Archie Launcher</strong><p>Removes the launcher and its shortcuts; games and Steam libraries stay.</p></div>
              <div class="set-control"><button class="btn sm danger" type="button" data-action="uninstall-launcher">${svg('trash')} Uninstall</button></div>
            </div>
          </section>

          <section class="settings-card about-card panel">
            <div class="settings-head"><span class="settings-icon">${svg('info')}</span><h3 class="settings-title">About</h3></div>
            <div class="about-line"><span>Catalogue</span><b>${fmtNum((DATA.meta && DATA.meta.total) || GAMES.length || 0)} games</b></div>
            <div class="about-line"><span>Data synced</span><b>${esc(syncedLabel)}</b></div>
            <div class="about-line"><span>Version</span><b>Archie Launcher v${esc(state.version || '0.2.10')}</b></div>
            <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;padding:13px 0 6px">
              <button class="btn sm" type="button" data-action="refresh-catalog">${svg('refresh')} Refresh catalogue</button>
              <button class="btn sm danger" type="button" data-action="reset-demo">${svg('trash')} Reset preferences</button>
            </div>
          </section>
        </div>
      </div>
    </div>`;
  }

  /* ---------------- render ---------------- */
  function parseHash() {
    const raw = location.hash.replace(/^#\/?/, '');
    const parts = raw.split('/').filter(Boolean);
    if (!parts.length || parts[0] === 'home') return { name: 'home' };
    if (parts[0] === 'store') return { name: 'store' };
    if (parts[0] === 'game') return { name: 'game', id: Number(parts[1]) };
    if (['library', 'downloads', 'settings'].includes(parts[0])) return { name: parts[0] };
    return { name: 'home' };
  }
  function navigate(hash) {
    if (location.hash === hash) {
      state.route = parseHash();
      render(true);
    } else {
      location.hash = hash;
    }
  }
  const PAGE_META = {
    home: ['Overview', 'Home'],
    store: ['Catalogue', 'Discover'],
    library: ['Your games', 'Library'],
    downloads: ['Transfers', 'Downloads'],
    settings: ['System', 'Settings']
  };
  function render(resetScroll = false) {
    clearInterval(heroTimer);
    const prevScroll = $view.scrollTop;
    const r = state.route;
    let html = '';
    let meta = PAGE_META[r.name] || ['Overview', 'Home'];
    if (r.name === 'home') html = renderHome();
    else if (r.name === 'store') html = renderStore();
    else if (r.name === 'game') {
      const g = mergedDetail(r.id);
      meta = ['Catalogue', g ? g.title : 'Game details'];
      html = renderDetail(r.id);
    }
    else if (r.name === 'library') html = renderLibrary();
    else if (r.name === 'downloads') html = renderDownloads();
    else if (r.name === 'settings') html = renderSettings();

    document.getElementById('pageKicker').textContent = meta[0];
    document.getElementById('pageTitle').textContent = meta[1];
    document.title = `${meta[1]} · Archie Launcher`;
    $view.innerHTML = html;
    $view.scrollTop = resetScroll ? 0 : prevScroll;
    updateChrome();
    if (r.name === 'home') scheduleHero();
  }

  function persistSettings() {
    invoke('save_settings', { settings: state.settings }).catch(err => toast(errMsg(err), 'alert', 5500));
  }
  function updateSetting(key, value) {
    state.settings[key] = value;
    if (key === 'scanSteam') rebuildInstalled();
    persistSettings();
    applyTheme();
    updateChrome();
    if (state.route.name === 'settings') render();
    else if (state.route.name === 'downloads') render();
    else if (state.route.name === 'library') render();
  }
  function resetDemo() {
    store.clearAll();
    state.favorites = new Set();
    const keepPath = state.settings.installPath || '';
    state.settings = Object.assign({}, DEFAULT_SETTINGS, { installPath: keepPath });
    state.store = { query: '', genre: 'All', sort: 'popular', limit: 36 };
    state.libraryFilter = 'all';
    state.libraryView = 'grid';
    persistSettings();
    applyTheme();
    rebuildInstalled();
    toast('Preferences reset', 'refresh');
    render(true);
  }

  /* ---------------- catalogue fetching ---------------- */
  function showLoading(message) {
    $view.innerHTML = `<div class="page"><div class="empty-state panel"><div class="empty-icon"><span class="spinner"></span></div><h3 class="empty-title">${esc(message)}</h3><p class="empty-text">Talking to ankergames.net…</p></div></div>`;
  }
  async function initialSync() {
    showLoading('Fetching the AnkerGames catalogue');
    try {
      const payload = await invoke('sync_catalogue');
      setCatalogueData(payload);
      render(true);
      toast(`Catalogue synced · ${fmtNum((payload.games || []).length)} games`, 'checkCircle');
    } catch (err) {
      $view.innerHTML = `<div class="page"><div class="empty-state panel"><div class="empty-icon">${svg('alert')}</div><h3 class="empty-title">Couldn't fetch the catalogue</h3><p class="empty-text">${esc(errMsg(err))}</p><div class="empty-actions"><button class="btn primary" data-action="retry-sync">${svg('refresh')} Try again</button></div></div></div>`;
    }
  }
  async function refreshCatalogue() {
    if (state.syncing) return;
    state.syncing = true;
    toast('Refreshing catalogue from AnkerGames…', 'refresh', 4500);
    try {
      const payload = await invoke('sync_catalogue');
      setCatalogueData(payload);
      toast(`Catalogue updated · ${fmtNum((payload.games || []).length)} games`, 'checkCircle');
      render();
    } catch (err) {
      toast(`Couldn't refresh catalogue: ${errMsg(err)}`, 'alert', 6000);
    } finally {
      state.syncing = false;
    }
  }
  async function applyLibraryFolder(p) {
    state.settings.installPath = p;
    persistSettings();
    await refreshLibrary();
    updateChrome();
    toast(`Games folder set to ${p}`, 'folder');
    render();
  }
  async function pickLibraryFolder() {
    try {
      const startedReady = state.library.ready;
      const startDir = startedReady ? (state.library.root || '') : '';
      const p = await invoke('pick_folder', { defaultPath: startDir });
      if (p) await applyLibraryFolder(p);
    } catch (err) {
      toast(errMsg(err), 'alert', 5500);
    }
  }
  async function rescanLibrary() {
    await refreshLibrary();
    const anker = state.ankerRaw.length;
    const steam = state.steamRaw.length;
    const customCount = state.customRaw.length;
    toast(`Library rescanned · ${anker} AnkerGames · ${steam} Steam · ${customCount} Custom`, 'refresh');
    render();
  }

  /* ---------------- interactions ---------------- */
  function openGame(id) {
    if (state.route.name !== 'game') state.backTarget = location.hash || '#/home';
    navigate('#/game/' + id);
  }
  function handleAction(action, el) {
    const id = el.dataset.id;
    switch (action) {
      case 'install': { const g = BY_ID.get(Number(id)); if (g) startInstall(g); break; }
      case 'play': playGame(Number(id)); break;
      case 'stop': stopGame(Number(id)); break;
      case 'delete-game': {
        const ed = state.gameEditor;
        const entry = ed ? installedEntry(Number(ed.id)) : null;
        if (entry) openUninstallModal(entry);
        break;
      }
      case 'remove-from-view': removeGameFromView(); break;
      case 'cancel-uninstall': {
        state.pendingUninstall = null;
        if (state.gameEditor) renderGameSettingsModal();
        else closeModal();
        break;
      }
      case 'confirm-uninstall': confirmUninstall(); break;
      case 'manage-hidden': openHiddenGamesModal(); break;
      case 'unhide-game': unhideGame(el.dataset.key || ''); break;
      case 'add-custom-game': openGameSettings(null); break;
      case 'game-settings': openGameSettings(installedEntry(Number(id))); break;
      case 'choose-executable': chooseExecutable(); break;
      case 'choose-background': chooseBackground(); break;
      case 'clear-background': { if (state.gameEditor) { state.gameEditor.background = ''; renderGameSettingsModal(); } break; }
      case 'save-game-settings': saveGameSettings(); break;
      case 'patch-launcher': patchLauncher(); break;
      case 'quit-launcher': invoke('quit_app').catch(err => toast(`Couldn't quit Archie Launcher: ${errMsg(err)}`, 'alert', 6000)); break;
      case 'open-exclusion-guide': invoke('open_external', { url: 'https://www.youtube.com/watch?v=s8JPi-027ac&t=9s' }).catch(err => toast(`Couldn't open the guide: ${errMsg(err)}`, 'alert', 6000)); break;
      case 'uninstall-launcher': openUninstallLauncherModal(); break;
      case 'confirm-uninstall-launcher': confirmUninstallLauncher(); break;
      case 'back': navigate(state.backTarget || '#/store'); break;
      case 'favorite': toggleFavorite(Number(id), el); break;
      case 'open-game': openGame(id); break;
      case 'go-downloads': navigate('#/downloads'); break;
      case 'toggle-job': toggleJob(el.dataset.id); break;
      case 'cancel-job': cancelJob(el.dataset.id); break;
      case 'scroll-shelf': { const target = document.getElementById(el.dataset.target); if (target) target.scrollBy({ left: Number(el.dataset.dir) * 540, behavior: 'smooth' }); break; }
      case 'hero-dot': setHeroSlide(Number(el.dataset.index)); scheduleHero(); break;
      case 'browse-genre': state.store.query = ''; state.store.genre = el.dataset.genre || 'All'; state.store.sort = 'popular'; state.store.limit = 36; navigate('#/store'); break;
      case 'set-genre': state.store.genre = el.dataset.genre || 'All'; state.store.limit = 36; render(); break;
      case 'clear-search': state.store.query = ''; state.store.limit = 36; { const input = document.getElementById('storeSearch'); if (input) { input.value = ''; input.focus(); } } updateStoreGridOnly(); break;
      case 'clear-filters': state.store.query = ''; state.store.genre = 'All'; state.store.sort = 'popular'; state.store.limit = 36; render(); break;
      case 'store-more': state.store.limit += 36; updateStoreGridOnly(); break;
      case 'lib-filter': state.libraryFilter = el.dataset.filter || 'all'; render(); break;
      case 'open-folder': openGameFolder(Number(id)); break;
      case 'open-shot': openLightbox(el.dataset.src); break;
      case 'close-modal': closeModal(); break;
      case 'toggle-setting': { const key = el.dataset.key; updateSetting(key, !state.settings[key]); break; }
      case 'set-theme': updateSetting('theme', el.dataset.value || 'light'); break;
      case 'pick-folder': pickLibraryFolder(); break;
      case 'rescan-library': rescanLibrary(); break;
      case 'gate-pick-folder': chooseGateFolder(); break;
      case 'refresh-catalog': refreshCatalogue(); break;
      case 'reset-demo': resetDemo(); break;
      case 'retry-sync': initialSync(); break;
      case 'open-account': openAccountModal(); break;
      case 'start-pairing': startPairing(); break;
      case 'open-pairing-url': {
        const url = state.pairing && state.pairing.verification_uri_complete;
        if (url) invoke('open_external', { url }).catch(err => toast(errMsg(err), 'alert', 5500));
        break;
      }
      case 'refresh-pairing': startPairing(); break;
      case 'sign-out': signOut(); break;
      default: break;
    }
  }

  document.addEventListener('click', e => {
    const actionEl = e.target.closest('[data-action]');
    if (actionEl) {
      if (actionEl.dataset.action === 'close-modal' && actionEl.classList.contains('modal-back') && e.target !== actionEl) {
        // clicking inside the dialog should not close it — only the backdrop or explicit close buttons
        return;
      }
      e.preventDefault();
      handleAction(actionEl.dataset.action, actionEl);
      return;
    }
    const openEl = e.target.closest('[data-open-game]');
    if (openEl) {
      e.preventDefault();
      openGame(openEl.dataset.openGame);
    }
  });

  document.addEventListener('change', e => {
    const t = e.target;
    if (t.id === 'storeSort') { state.store.sort = t.value; state.store.limit = 36; updateStoreGridOnly(); return; }
    if (t.matches('[data-setting-select]')) {
      const key = t.dataset.settingSelect;
      const val = key === 'concurrent' || key === 'limit' ? Number(t.value) : t.value;
      updateSetting(key, val);
      return;
    }
    if (t.matches('[data-setting-input]')) {
      const key = t.dataset.settingInput;
      const val = String(t.value || '').trim();
      if (val) updateSetting(key, val);
      else { t.value = state.settings[key] || ''; }
    }
  });

  document.addEventListener('input', e => {
    const t = e.target;
    if (t.id === 'storeSearch') {
      state.store.query = t.value;
      state.store.limit = 36;
      updateStoreGridOnly();
    } else if (t.dataset && t.dataset.editor && state.gameEditor) {
      state.gameEditor[t.dataset.editor] = t.value;
      if (t.dataset.editor === 'background') {
        const preview = document.querySelector('.editor-preview');
        if (preview) {
          const url = resolveMediaUrl(t.value.trim());
          preview.classList.toggle('has-image', !!url);
          preview.innerHTML = url ? `<img src="${esc(url)}" alt="">` : `<span>No background image — the library card will use the name initial.</span>`;
        }
      }
    }
  });

  document.addEventListener('keydown', e => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      const input = document.getElementById('globalSearch');
      if (input) { input.focus(); input.select(); }
      return;
    }
    if (e.key === 'Escape') {
      if ($modal.innerHTML) { closeModal(); return; }
      if (document.activeElement && document.activeElement.tagName === 'INPUT') document.activeElement.blur();
      return;
    }
    if (e.key === 'Enter') {
      const t = e.target;
      const openEl = t.closest && t.closest('[data-open-game]');
      if (openEl && t === openEl) { e.preventDefault(); navigate('#/game/' + openEl.dataset.openGame); return; }
      if (t.id === 'globalSearch') {
        e.preventDefault();
        const q = t.value.trim();
        state.store.query = q; state.store.genre = 'All'; state.store.sort = 'popular'; state.store.limit = 36;
        navigate('#/store');
        setTimeout(() => { const s = document.getElementById('storeSearch'); if (s) s.focus(); }, 30);
        t.blur();
      }
    }
  });

  document.addEventListener('error', e => {
    const t = e.target;
    if (t && t.tagName === 'IMG') t.classList.add('img-broken');
  }, true);

  document.getElementById('themeBtn').addEventListener('click', () => {
    const eff = effectiveTheme();
    updateSetting('theme', eff === 'dark' ? 'light' : 'dark');
  });
  document.getElementById('dlQuickBtn').addEventListener('click', () => navigate('#/downloads'));
  document.getElementById('userBtn').addEventListener('click', () => openAccountModal());
  if (mq.addEventListener) mq.addEventListener('change', () => { if (state.settings.theme === 'system') applyTheme(); });

  window.addEventListener('hashchange', () => {
    closeModal();
    state.route = parseHash();
    render(true);
  });

  /* ---------------- backend events ---------------- */
  async function subscribeEvents() {
    try {
      const ev = window.__TAURI__ && window.__TAURI__.event;
      if (!ev || !ev.listen) return;
      await ev.listen('download://progress', e => { handleDownloadProgress(e.payload).catch(() => {}); });
      await ev.listen('launch://failed', e => {
        const p = e.payload || {};
        toast(p.message || `${p.title || 'The game'} failed to start.`, 'alert', 6500);
      });
      await ev.listen('update://progress', e => {
        const p = e.payload || {};
        if (typeof state.updateProgressHandler === 'function') state.updateProgressHandler(p);
      });
    } catch (e) { /* events unavailable */ }
  }

  /* ---------------- boot ---------------- */
  async function boot() {
    const bootInfo = ARCHIE.boot || await invoke('get_bootstrap');
    state.version = bootInfo.version || '0.2.10';
    state.settings = Object.assign({}, DEFAULT_SETTINGS, bootInfo.settings || {});
    state.auth = { signedIn: !!bootInfo.signed_in, deviceName: bootInfo.device_name || '', expiresAt: bootInfo.expires_at || '' };
    loadLibraryPayload({
      anker: bootInfo.installed || [],
      steam: bootInfo.steam || [],
      custom: bootInfo.custom || [],
      hidden: bootInfo.hidden || [],
      library_root: bootInfo.library_root || '',
      library_ready: !!bootInfo.library_ready
    });
    hydrateStaticIcons();
    applyTheme();
    await subscribeEvents();
    await checkForUpdateOnBoot();
    if (!location.hash) history.replaceState(null, '', '#/home');
    state.route = parseHash();
    let payload = null;
    try { payload = await invoke('get_catalogue'); } catch (e) {}
    if (payload && Array.isArray(payload.games) && payload.games.length) {
      setCatalogueData(payload);
      render(true);
    } else {
      await initialSync();
    }
    startRunningPoll();
    window.addEventListener('focus', () => { syncLibraryIfChanged(); });
    try { await invoke('boot_finished'); } catch (e) {}
    autoDailyRescan();
    maybeShowFirstRunNotice();
  }
  boot().catch(err => {
    const overlay = document.getElementById('bootOverlay');
    if (overlay) overlay.remove();
    $view.innerHTML = `<div class="page"><div class="empty-state panel"><div class="empty-icon">${svg('alert')}</div><h3 class="empty-title">Archie Launcher couldn't start</h3><p class="empty-text">${esc(errMsg(err))}</p><div class="empty-actions"><button class="btn primary" data-action="retry-boot" onclick="location.reload()">Reload</button></div></div></div>`;
  }).finally(() => {
    const overlay = document.getElementById('bootOverlay');
    if (overlay) { overlay.classList.add('gone'); setTimeout(() => overlay.remove(), 260); }
  });
})();
