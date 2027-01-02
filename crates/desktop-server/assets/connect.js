// The Connect panel: one row per provider from GET /api/connections, with a green
// "Connected" badge or a single action (an API key field + Save, browser sign-in, or CLI setup).
// Base URLs, auto-approval toggle and pinned conventions sit behind "Advanced".
// Every server string is set as textContent, never as HTML.
import * as api from '/assets/api.js';

const BASE_URL_PROVIDERS = [
  ['ollama', 'Ollama (models on this computer)', 'http://127.0.0.1:11434/v1'],
  ['openai', 'OpenAI API', 'https://api.openai.com'],
  ['anthropic', 'Anthropic API', 'https://api.anthropic.com'],
  ['gemini', 'Google Gemini API', 'https://generativelanguage.googleapis.com'],
];
let dialogEl = null, statusEl = null, listEl = null, baseUrlsEl = null;
let callbacks = {}, lastFocus = null, connections = [], signinPoll = null, activeTab = 'providers';
let settingsBaseUrls = {}, enginesState = null, mcpRows = [], mcpBusy = false, mcpFeedback = '', mcpIsError = false, mcpLoaded = false;
let ocrPanel = null, ocrModulePromise = null, ocrLoadModule = () => import('/assets/ocr_settings.js'), ocrFetchImpl = null;

function make(tag, cls, text) {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}
function ocrApiFetch(path, init = {}) {
  const fetchFn = ocrFetchImpl || globalThis.fetch;
  const headers = { ...(init.headers || {}) };
  const token = typeof api.getCsrfToken === 'function' ? String(api.getCsrfToken() || '').trim() : '';
  if (token) headers['X-ReSearch-Token'] = token;
  return fetchFn(path, { ...init, credentials: 'same-origin', headers });
}
async function authedJson(method, path, body) {
  const init = { method };
  if (body !== undefined) { init.headers = { 'Content-Type': 'application/json' }; init.body = JSON.stringify(body); }
  const resp = await ocrApiFetch(path, init);
  const text = await resp.text();
  let data = null;
  if (text) { try { data = JSON.parse(text); } catch { data = { raw: text }; } }
  if (!resp.ok) throw Object.assign(new Error((data && (data.error || data.message)) || `HTTP ${resp.status}`), { status: resp.status });
  return data;
}
async function loadOcrModule() {
  if (!ocrModulePromise) ocrModulePromise = Promise.resolve().then(() => ocrLoadModule());
  try { return await ocrModulePromise; } catch (err) { ocrModulePromise = null; throw err; }
}

async function refreshOcrSettings(showFeedback = false) {
  if (!ocrPanel) return;
  const mod = await loadOcrModule(); ocrPanel.setBusy(true);
  try {
    ocrPanel.update(await mod.loadOcrSettings(ocrApiFetch));
    if (showFeedback) ocrPanel.setFeedback('OCR status refreshed.', false);
  } catch (err) {
    if (showFeedback) ocrPanel.setFeedback(`Could not refresh OCR status: ${err.message}`, true);
  } finally { ocrPanel.setBusy(false); }
}
async function saveOcrPanel(values) {
  if (!ocrPanel) return;
  const mod = await loadOcrModule(); ocrPanel.setBusy(true); ocrPanel.setFeedback('Saving OCR settings...', false);
  try {
    ocrPanel.update(await mod.saveOcrSettings(ocrApiFetch, values));
    ocrPanel.setFeedback('OCR settings saved.', false);
  } catch (err) { ocrPanel.setFeedback(`Could not save OCR settings: ${err.message}`, true); }
  finally { ocrPanel.setBusy(false); }
}
async function mountOcrSettings() {
  const host = document.getElementById('ocr-settings-host');
  if (!host) return null;
  const mod = await loadOcrModule();
  if (!ocrPanel) {
    ocrPanel = mod.createOcrSettingsPanel({ onRefresh: () => refreshOcrSettings(true), onSave: (v) => saveOcrPanel(v) });
    host.replaceChildren(ocrPanel.element);
  }
  await refreshOcrSettings(false);
  return ocrPanel;
}

export function initConnect(opts = {}) {
  callbacks = opts;
  ocrPanel = null;
  ocrModulePromise = null;
  ocrLoadModule = typeof opts.loadOcrModule === 'function'
    ? opts.loadOcrModule
    : () => import('/assets/ocr_settings.js');
  ocrFetchImpl = typeof opts.fetchImpl === 'function' ? opts.fetchImpl : null;
  dialogEl = document.getElementById('settings-dialog');
  statusEl = document.getElementById('settings-status');
  listEl = document.getElementById('connect-list');
  baseUrlsEl = document.getElementById('advanced-base-urls');
  const openBtn = document.getElementById('settings-btn');
  const closeBtn = document.getElementById('settings-close-btn');
  const form = document.getElementById('settings-form');
  const refreshModelsBtn = document.getElementById('refresh-models-btn');
  if (openBtn) openBtn.addEventListener('click', () => openConnect('providers'));
  document.getElementById('rail-guide-btn')?.addEventListener('click', () => openConnect('guide'));
  if (closeBtn) closeBtn.addEventListener('click', closeConnect);
  const tabs = Array.from(document.querySelectorAll('[data-settings-tab]'));
  for (const btn of tabs) {
    btn.addEventListener('click', () => switchSettingsTab(btn.getAttribute('data-settings-tab')));
  }
  wireTabKeys(tabs);
  if (refreshModelsBtn) {
    refreshModelsBtn.addEventListener('click', async () => {
      refreshModelsBtn.disabled = true;
      try {
        if (typeof callbacks.onRefreshModels === 'function') await callbacks.onRefreshModels();
        notify('Model lists refreshed from connected providers.');
      } finally {
        refreshModelsBtn.disabled = false;
      }
    });
  }
  if (dialogEl) {
    dialogEl.addEventListener('close', () => {
      if (dialogEl.open) return;
      const summary = lastFocus?.closest('#research-options')?.querySelector('summary');
      for (const node of [lastFocus, summary, openBtn, document.getElementById('composer-input')]) {
        if (!node) continue;
        node.focus();
        if (document.activeElement === node) break;
      }
      lastFocus = null;
    });
    dialogEl.addEventListener('click', (ev) => {
      if (ev.target === dialogEl) closeConnect();
    });
  }
  if (form) form.addEventListener('submit', saveAdvanced);
  const autoEl = document.getElementById('set-auto-approve-tools');
  if (autoEl) {
    autoEl.addEventListener('change', async () => {
      const checked = autoEl.checked;
      autoEl.disabled = true;
      try {
        await api.updateProviderSettings({ auto_approve_tools: checked });
        notify(
          checked
            ? 'Auto-approve enabled for SymPy, workspace writes & literature lookups.'
            : 'Manual approval required for SymPy, workspace writes & literature lookups.'
        );
      } catch (err) {
        autoEl.checked = !checked;
        notify(`Could not update tool approval setting: ${err.message}`);
      } finally {
        autoEl.disabled = false;
      }
    });
  }
}

export function switchSettingsTab(tab = 'providers') {
  activeTab = tab;
  for (const btn of document.querySelectorAll('[data-settings-tab]')) {
    const match = btn.getAttribute('data-settings-tab') === tab;
    btn.classList.toggle('is-active', match);
    btn.setAttribute('aria-selected', match ? 'true' : 'false');
    btn.tabIndex = match ? 0 : -1;
  }
  for (const panel of document.querySelectorAll('[data-settings-panel]')) {
    panel.classList.toggle('is-active', panel.getAttribute('data-settings-panel') === tab);
  }
  if (tab === 'advanced') { void mountOcrSettings().catch(() => {}); void loadEnginesMcp(); }
  if (typeof callbacks.onTabOpened === 'function') callbacks.onTabOpened(tab);
  globalThis.__reSearchUsageTracker?.onSettingsTab?.(tab);
  globalThis.__reSearchModelSettings?.onSettingsTab?.(tab);
}

export function wireTabKeys(tabs) {
  tabs.forEach((tab, index) => {
    tab.addEventListener('keydown', (ev) => {
      let next;
      switch (ev.key) {
        case 'ArrowLeft': next = (index + tabs.length - 1) % tabs.length; break;
        case 'ArrowRight': next = (index + 1) % tabs.length; break;
        case 'Home': next = 0; break;
        case 'End': next = tabs.length - 1; break;
        default: return;
      }
      ev.preventDefault();
      tabs[next].click();
      tabs[next].focus();
    });
  });
}

export async function openConnect(tab = 'providers') {
  if (!dialogEl) return;
  const menu = document?.getElementById?.('topbar-session-menu');
  if (menu) { menu.open = false; document?.getElementById?.('topbar-session-menu-btn')?.setAttribute?.('aria-expanded', 'false'); }
  if (!dialogEl.open) {
    lastFocus = document.activeElement;
    if (statusEl) statusEl.textContent = '';
    dialogEl.showModal();
  }
  switchSettingsTab(tab || activeTab || 'providers');
  const closeBtn = document.getElementById('settings-close-btn');
  if (closeBtn) closeBtn.focus();
  await Promise.all([refreshConnections(true), loadAdvanced()]);
}

function closeConnect() {
  dialogEl?.close();
}

async function refreshConnections(refresh) {
  if (!listEl) return;
  if (connections.length === 0) listEl.replaceChildren(make('div', 'connect-status', 'Checking...'));
  try {
    const data = await api.getConnections(refresh);
    connections = Array.isArray(data && data.connections) ? data.connections : [];
  } catch (err) {
    listEl.replaceChildren(make('div', 'connect-status', `Could not check connections: ${err.message}`));
    return;
  }
  listEl.replaceChildren(...connections.map(renderRow));
  renderBaseUrls();
}

function renderRow(c) {
  const row = make('section', 'connect-row');
  row.setAttribute('aria-label', String(c.label || c.id));
  const head = make('div', 'connect-row-head');
  head.append(make('span', 'connect-label', c.label || c.id));
  head.append(make('span', c.connected ? 'badge ok' : 'badge', c.connected ? 'Connected' : 'Not connected'));
  row.append(head);
  if (c.status) row.append(make('div', 'connect-status', c.status));
  if (!c.connected && c.how_to) row.append(make('div', 'connect-howto', c.how_to));

  if (c.action) return renderActionRow(c, row);
  const needsKey = c.accepts_key && c.key_required !== false;
  if (needsKey && !c.connected) row.append(keyForm(c));
  const actions = make('div', 'connect-actions');
  if (!needsKey && !c.connected) {
    // Nothing to type: the person starts the program (or installs it) and checks again.
    const again = make('button', 'pill-btn sm', 'Check again');
    again.type = 'button';
    again.addEventListener('click', async () => {
      await refreshConnections(true);
      changed();
    });
    actions.append(again);
  }
  if (c.has_saved_key) {
    const remove = make('button', 'pill-btn sm', 'Remove saved key');
    remove.type = 'button';
    remove.addEventListener('click', () => removeKey(c));
    actions.append(remove);
  }
  if (actions.childElementCount > 0) row.append(actions);
  return row;
}

// A provider connected by signing in (data-driven: `action` is "signin" or "signout").
function renderActionRow(c, row) {
  if ((c.connected || c.can_signout) && c.account) row.append(make('div', 'connect-status', `Account: ${c.account}`));
  if (c.connected && c.usage_url) row.append(make('div', 'connect-howto', `Manage usage: ${c.usage_url}`));
  const box = make('div', 'connect-signin');
  const actions = make('div', 'connect-actions');
  let signinBtn = null;
  if (c.action === 'signin' && c.action_supported !== false) {
    signinBtn = make('button', 'pill-btn sm primary', c.action_label || 'Sign in');
    signinBtn.type = 'button';
    signinBtn.addEventListener('click', () => startSignin(c, box, signinBtn));
    actions.append(signinBtn);
  }
  if (c.action === 'signout' || (c.action === 'signin' && c.can_signout)) {
    const outBtn = make('button', 'pill-btn sm', c.action === 'signout' ? (c.action_label || 'Sign out') : 'Sign out');
    outBtn.type = 'button';
    outBtn.addEventListener('click', () => signOut(c));
    actions.append(outBtn);
  }
  if (actions.childElementCount > 0) row.append(actions);
  row.append(box);
  if (c.login && c.login.state === 'pending' && c.pending_authorize_url) {
    if (signinBtn) signinBtn.disabled = true;
    renderPendingSignin(c, box, String(c.pending_authorize_url), c.login.message || 'Waiting for the browser sign-in.', 300);
  }
  return row;
}

function renderPendingSignin(c, box, url, message, seconds) {
  const status = make('div', 'connect-status', message || 'Waiting for the browser sign-in.');
  const label = make('label', 'connect-howto', 'Sign-in link (open it in your browser):');
  const field = make('input', 'text-input');
  Object.assign(field, { type: 'text', readOnly: true, spellcheck: false, value: url, id: `signin-url-${String(c.id).replace(/[^a-z0-9_-]/gi, '')}` });
  label.htmlFor = field.id;
  const open = make('button', 'pill-btn sm primary', 'Open in browser');
  open.type = 'button';
  open.addEventListener('click', async () => {
    try { await api.connectionAction(c.id, 'open'); }
    catch (err) { notify(`Could not open the browser: ${err.message}. Use Copy link.`); }
  });
  const copy = make('button', 'pill-btn sm', 'Copy link');
  copy.type = 'button';
  copy.addEventListener('click', async () => {
    try { await navigator.clipboard.writeText(url); notify('Sign-in link copied.'); }
    catch { field.focus(); field.select(); notify('Select the link and copy it.'); }
  });
  const buttons = make('div', 'connect-actions');
  buttons.append(open, copy);
  box.replaceChildren(label, field, buttons, status);
  pollSignin(c, status, Number(seconds) || 300);
}

async function startSignin(c, box, btn) {
  btn.disabled = true;
  let start;
  try {
    start = await api.connectionAction(c.id, 'login');
  } catch (err) {
    btn.disabled = false;
    notify(`Could not start the sign-in: ${err.message}`);
    return;
  }
  renderPendingSignin(c, box, String((start && start.authorize_url) || ''), start && start.message, start && start.expires_in_s);
}

function pollSignin(c, statusEl, seconds) {
  if (signinPoll) clearInterval(signinPoll);
  const deadline = Date.now() + (seconds + 5) * 1000;
  signinPoll = setInterval(async () => {
    let s = null;
    try {
      s = await api.connectionAction(c.id, 'login', 'GET');
    } catch {
      return;
    }
    if (s && s.message) statusEl.textContent = String(s.message);
    if ((s && s.state !== 'pending') || Date.now() > deadline) {
      clearInterval(signinPoll);
      signinPoll = null;
      if (s && s.state === 'succeeded' && s.connected) {
        notify("You're using your ChatGPT plan. Eligible requests in re:Search use your ChatGPT plan; manage usage in ChatGPT settings.");
      }
      await refreshConnections(false);
      changed();
    }
  }, 2000);
}

async function signOut(c) {
  if (!window.confirm(`Sign out of ${c.label || c.id} on this computer?`)) return;
  try {
    const out = await api.connectionAction(c.id, 'logout');
    notify((out && out.message) || 'Signed out.');
  } catch (err) {
    notify(`Could not sign out: ${err.message}`);
  }
  await refreshConnections(false);
  changed();
}

function keyForm(c) {
  const form = make('form', 'connect-key-form');
  form.autocomplete = 'off';
  const inputId = `connect-key-${String(c.id).replace(/[^a-z0-9_-]/gi, '')}`;
  const label = make('label', 'sr-only', `${c.label || c.id} API key`);
  label.htmlFor = inputId;
  const input = make('input', 'text-input');
  input.id = inputId;
  input.type = 'password';
  input.autocomplete = 'off';
  input.spellcheck = false;
  input.placeholder = 'Paste API key';
  const save = make('button', 'pill-btn sm primary', 'Save');
  save.type = 'submit';
  form.append(label, input, save);
  form.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    const key = input.value.trim();
    if (!key) {
      input.focus();
      return;
    }
    save.disabled = true;
    try {
      await api.updateProviderSettings({ keys: { [c.id]: key } });
      input.value = '';
      notify(`${c.label || c.id}: key saved.`);
      await refreshConnections(false);
      changed();
    } catch (err) {
      notify(`Could not save the key: ${err.message}`);
    } finally {
      input.value = '';
      save.disabled = false;
    }
  });
  return form;
}

async function removeKey(c) {
  if (!window.confirm(`Remove the saved ${c.label || c.id} key from this computer?`)) return;
  try {
    await api.updateProviderSettings({ keys: { [c.id]: null } });
    notify(`${c.label || c.id}: saved key removed.`);
    await refreshConnections(false);
    changed();
  } catch (err) {
    notify(`Could not remove the key: ${err.message}`);
  }
}

// Advanced: always render custom base-URL fields for Ollama, OpenAI, Anthropic, and Gemini.
function renderBaseUrls() {
  if (!baseUrlsEl) return;
  const rows = BASE_URL_PROVIDERS.map(([pid, fallbackLabel, fallbackDef]) => {
    const c = connections.find((x) => x.id === pid);
    const bu = settingsBaseUrls?.[pid] || {};
    const row = make('div', 'form-row');
    const id = `base-url-${pid}`;
    const label = make('label', '', `${(c && c.label) || fallbackLabel} address`);
    label.htmlFor = id;
    const input = make('input', 'text-input');
    input.id = id; input.type = 'text'; input.spellcheck = false;
    input.dataset.provider = pid;
    input.placeholder = String(bu.default || c?.default_base_url || fallbackDef);
    const src = bu.source || c?.base_url_source || 'default';
    const fromLaunch = src === 'launch';
    input.value = fromLaunch ? String(bu.effective || c?.base_url || '') : (src === 'saved' ? String(bu.override || bu.effective || c?.base_url || '') : '');
    input.dataset.initial = input.value; input.disabled = fromLaunch;
    if (fromLaunch) input.title = 'Set when re:Search was started (--api-base)';
    row.append(label, input);
    return row;
  });
  baseUrlsEl.replaceChildren(...rows);
}

function makeMcpInput(placeholder, value, ariaLabel, cls, onInput) {
  const inp = make('input', `text-input${cls ? ` ${cls}` : ''}`);
  inp.type = 'text'; inp.spellcheck = false; inp.placeholder = placeholder; inp.value = value;
  inp.setAttribute('aria-label', ariaLabel);
  inp.addEventListener('input', () => onInput(inp.value));
  return inp;
}

function splitCsv(raw) { return String(raw || '').split(',').map((s) => s.trim()).filter(Boolean); }
export function formatMcpArgs(args) {
  return (Array.isArray(args) ? args : []).map((a) => {
    const s = String(a ?? '');
    return (!s || /[\s,"'\\]/.test(s)) ? JSON.stringify(s) : s;
  }).join(', ');
}
export function parseMcpArgs(raw) {
  if (Array.isArray(raw)) return raw.map((a) => String(a ?? '')).filter(Boolean);
  const s = String(raw || '').trim();
  if (!s) return [];
  if (s.startsWith('[')) { try { const arr = JSON.parse(s); if (Array.isArray(arr)) return arr.map((a) => String(a ?? '')); } catch { /* fall through */ } }
  const out = []; let cur = '', q = '', hasTok = false;
  const push = () => { if (hasTok || cur) out.push(cur); cur = ''; hasTok = false; };
  for (let i = 0; i < s.length; i += 1) {
    const ch = s[i];
    if (q) {
      if (q === '"' && ch === '\\' && i + 1 < s.length) { cur += s[i + 1]; i += 1; }
      else if (ch === q) q = '';
      else cur += ch;
    } else if (ch === '"' || ch === "'") { q = ch; hasTok = true; }
    else if (/\s/.test(ch)) { if (hasTok || cur) push(); }
    else if (ch === ',' && (/\s/.test(s[i + 1] || '') || !cur.includes('='))) { if (hasTok || cur) push(); }
    else { cur += ch; hasTok = true; }
  }
  push(); return out;
}

function renderEngineItem(name, available, meta) {
  const item = make('div', 'engine-item'), head = make('div', 'engine-item-head');
  head.append(make('strong', '', name), make('span', available ? 'badge ok' : 'badge', available ? 'Available' : 'Missing'));
  item.append(head); if (meta) item.append(make('div', 'engine-item-meta', meta)); return item;
}

function renderEnginesMcp() {
  const host = document.getElementById('engines-mcp-settings-host');
  if (!host) return;
  const panel = make('section', 'engines-mcp-panel'), head = make('div', 'engines-mcp-actions');
  head.append(make('h3', '', 'Scientific Compute & External MCP'));
  const refreshBtn = make('button', 'pill-btn sm', 'Refresh');
  refreshBtn.type = 'button'; refreshBtn.disabled = mcpBusy;
  refreshBtn.addEventListener('click', () => void loadEnginesMcp(true));
  head.append(refreshBtn);
  panel.append(head, make('p', 'engines-mcp-desc', 'Detected CAS engines, Lean 4, LaTeX, and outbound stdio or Streamable HTTP MCP servers (mcp_servers.json).'));
  const grid = make('div', 'engines-grid');
  for (const e of (Array.isArray(enginesState?.engines) ? enginesState.engines : [])) grid.append(renderEngineItem(e.name || e.id || e.binary, Boolean(e.available), e.version || e.path || ''));
  if (enginesState?.lean) grid.append(renderEngineItem('Lean 4', Boolean(enginesState.lean.available), enginesState.lean.version || enginesState.lean.path || ''));
  if (enginesState?.latex) grid.append(renderEngineItem('LaTeX', Boolean(enginesState.latex.available), (enginesState.latex.compilers || []).filter((c) => c.available).map((c) => c.binary).join(', ')));
  if (!enginesState) grid.append(make('div', 'engines-mcp-desc', 'Checking installed engines...'));
  panel.append(grid);
  const mcpList = make('div', 'mcp-server-list');
  mcpRows.forEach((srv, idx) => {
    const row = make('div', 'mcp-server-row');
    row.append(makeMcpInput('Server ID (e.g. sym-py)', srv.id, 'MCP server ID', '', (v) => { srv.id = v; }), makeMcpInput('Command (e.g. python3)', srv.command, 'MCP command', '', (v) => { srv.command = v; }));
    const rm = make('button', 'pill-btn sm', 'Remove'); rm.type = 'button'; rm.disabled = mcpBusy;
    rm.addEventListener('click', () => { mcpRows.splice(idx, 1); renderEnginesMcp(); });
    row.append(rm, makeMcpInput('Streamable HTTP URL (optional, overrides command)', srv.url || '', 'MCP URL', 'mcp-wide', (v) => { srv.url = v; }), makeMcpInput('Args (quote values with commas, e.g. -u, "--filter=a,b")', srv.args, 'MCP args', 'mcp-wide', (v) => { srv.args = v; }), makeMcpInput('Env allowlist (comma-separated, no API keys)', srv.env_allowlist, 'MCP env allowlist', 'mcp-wide', (v) => { srv.env_allowlist = v; }));
    mcpList.append(row);
  });
  if (mcpRows.length === 0 && mcpLoaded) mcpList.append(make('div', 'engines-mcp-desc', 'No external MCP servers configured.'));
  panel.append(mcpList);
  const actions = make('div', 'engines-mcp-actions');
  const addBtn = make('button', 'pill-btn sm', 'Add MCP server'); addBtn.type = 'button'; addBtn.disabled = mcpBusy;
  addBtn.addEventListener('click', () => { mcpRows.push({ id: '', command: '', url: '', args: '', env_allowlist: '' }); renderEnginesMcp(); });
  const saveBtn = make('button', 'pill-btn sm primary', 'Save MCP servers'); saveBtn.type = 'button'; saveBtn.disabled = mcpBusy;
  saveBtn.addEventListener('click', () => void saveMcpServers());
  actions.append(addBtn, saveBtn); panel.append(actions);
  if (mcpFeedback) {
    const fb = make('p', 'engines-mcp-feedback', mcpFeedback);
    fb.setAttribute('role', mcpIsError ? 'alert' : 'status'); fb.setAttribute('data-error', mcpIsError ? 'true' : 'false'); panel.append(fb);
  }
  host.replaceChildren(panel);
}

const mapMcpRows = (list) => list.map((s) => ({
  id: String(s.id || ''), command: String(s.command || ''), url: String(s.url || ''),
  args: formatMcpArgs(s.args), env_allowlist: Array.isArray(s.env_allowlist) ? s.env_allowlist.join(', ') : '',
}));

async function loadEnginesMcp(force = false) {
  const host = document.getElementById('engines-mcp-settings-host');
  if (!host || (mcpBusy && !force)) return;
  mcpBusy = true; renderEnginesMcp();
  try {
    const [engRes, mcpRes] = await Promise.allSettled([authedJson('GET', '/api/settings/engines'), authedJson('GET', '/api/settings/mcp')]);
    if (engRes.status === 'fulfilled' && engRes.value) enginesState = engRes.value;
    if (mcpRes.status === 'fulfilled' && Array.isArray(mcpRes.value?.servers)) { mcpRows = mapMcpRows(mcpRes.value.servers); mcpLoaded = true; }
    const err = engRes.status === 'rejected' ? engRes.reason : (mcpRes.status === 'rejected' ? mcpRes.reason : null);
    if (err) { mcpFeedback = `Could not load engine/MCP status: ${err.message}`; mcpIsError = true; }
    else if (force) { mcpFeedback = 'Engine and MCP status refreshed.'; mcpIsError = false; }
  } finally { mcpBusy = false; renderEnginesMcp(); }
}

async function saveMcpServers() {
  mcpBusy = true; mcpFeedback = 'Saving MCP servers...'; mcpIsError = false; renderEnginesMcp();
  const servers = mcpRows.map((r) => ({ id: r.id.trim(), command: r.command.trim(), args: parseMcpArgs(r.args), env_allowlist: splitCsv(r.env_allowlist), ...(r.url?.trim() ? { url: r.url.trim() } : {}) }));
  try {
    const res = await authedJson('POST', '/api/settings/mcp', { servers });
    mcpRows = mapMcpRows(Array.isArray(res?.servers) ? res.servers : servers);
    mcpLoaded = true; mcpFeedback = 'MCP servers saved.'; mcpIsError = false;
  } catch (err) {
    mcpFeedback = `Could not save MCP servers: ${err.message}`; mcpIsError = true;
  } finally { mcpBusy = false; renderEnginesMcp(); }
}

async function loadAdvanced() {
  try {
    const s = await api.getProviderSettings();
    settingsBaseUrls = (s && typeof s.base_urls === 'object' && s.base_urls) || {};
    const conv = document.getElementById('set-conventions');
    if (conv) conv.value = s && s.pinned_conventions != null ? String(s.pinned_conventions) : '';
    const autoEl = document.getElementById('set-auto-approve-tools');
    if (autoEl) autoEl.checked = s ? s.auto_approve_tools !== false : true;
  } catch { /* Keep the fields as they are. */ }
  renderBaseUrls();
  await Promise.all([mountOcrSettings().catch(() => {}), loadEnginesMcp().catch(() => {})]);
}

async function saveAdvanced(ev) {
  ev.preventDefault();
  const autoEl = document.getElementById('set-auto-approve-tools');
  const payload = { pinned_conventions: document.getElementById('set-conventions').value, auto_approve_tools: autoEl ? autoEl.checked : true };
  const bases = {};
  for (const input of baseUrlsEl ? baseUrlsEl.querySelectorAll('input[data-provider]') : []) {
    if (input.disabled || input.value.trim() === input.dataset.initial) continue;
    bases[input.dataset.provider] = input.value.trim() || null;
  }
  if (Object.keys(bases).length > 0) payload.base_urls = bases;
  try {
    const res = await api.updateProviderSettings(payload);
    if (res && typeof res.base_urls === 'object' && res.base_urls) settingsBaseUrls = res.base_urls;
    notify('Advanced settings saved.');
    await refreshConnections(true);
    changed();
  } catch (err) { notify(`Could not save: ${err.message}`); }
}

function changed() { if (typeof callbacks.onChanged === 'function') callbacks.onChanged(); }
function notify(msg) {
  if (dialogEl?.open && statusEl) statusEl.textContent = msg;
  else if (typeof callbacks.onNotify === 'function') callbacks.onNotify(msg);
}
