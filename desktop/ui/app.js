// Task Tracker desktop UI: the approved design (design/dashboard.html) on real data.
// Every value from the store is inserted with textContent (h() below); message and task text is
// other people's and must never become markup.

const KNOWN = {
  'Slack': '#B79CFF', 'Google Chat': '#4ADE80', 'Teams': '#7AA7FF', 'Discord': '#8B93FF',
  'Hplix': '#FFB067', 'Zalo': '#5FB0FF', 'WhatsApp': '#4ADE80', 'Telegram': '#7AC8FF'
};
const PALETTE = ['#B79CFF', '#4ADE80', '#7AA7FF', '#FFB067', '#8B93FF', '#F59EBB', '#7DD3C0'];
const COLUMNS = [
  ['new', 'New from AI', 'var(--orange)', 'needsYou'],
  ['todo', 'Todo', 'var(--text-3)', 'todo'],
  ['doing', 'In progress', 'var(--violet)', 'working'],
  ['done', 'Done', 'var(--green)', 'done']
];
const IGNORED = ['ignored', 'Ignored', 'var(--text-3)', 'ignored'];
const PRIO = { high: 'p1', medium: 'p2', low: 'p3' };
const prio = (p) => (Object.hasOwn(PRIO, p) ? PRIO[p] : 'p2');
// A status outside the board's columns (an old or hand-edited row) is shown as todo.
const colOf = (t) => (t.status === 'ignored' || COLUMNS.some(([k]) => k === t.status) ? t.status : 'todo');
const state = { tasks: [], ignored: [], showIgnored: false, app: null, selected: null, chosen: true, connect: null };
const byId = (id) => state.tasks.find((x) => x.id === id) || state.ignored.find((x) => x.id === id);

const h = (tag, attrs = {}, ...kids) => {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v == null || v === false) continue;
    if (k === 'class') n.className = v;
    else if (k === 'style') n.style.cssText = v;
    else if (k.startsWith('on')) n.addEventListener(k.slice(2), v);
    else n.setAttribute(k, v === true ? '' : v);
  }
  for (const c of kids.flat()) if (c != null && c !== false) n.append(c);
  return n;
};
// Icons are fixed markup written here, never data.
const svg = (markup, size = 13) => { const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); for (const [k, v] of Object.entries({ width: size, height: size, viewBox: '0 0 24 24', fill: 'none', stroke: 'currentColor', 'stroke-width': 2, 'stroke-linecap': 'round', 'aria-hidden': 'true' })) s.setAttribute(k, v); s.innerHTML = markup; return s; };
const dot = (color, glow) => h('span', { class: 'sdot', style: `background:${color};${glow ? `box-shadow:0 0 8px ${color}` : ''}` });
const colorOf = (name) => {
  const base = name.replace(/^Browser \((.*)\)$/, '$1');
  if (Object.hasOwn(KNOWN, base)) return KNOWN[base];
  let x = 0; for (const c of name) x = (x * 31 + c.codePointAt(0)) >>> 0;
  return PALETTE[x % PALETTE.length];
};
const sq = (name) => h('span', { class: 'sq', style: `color:${colorOf(name)}`, title: name }, [...name][0] || '?');
const col = (s) => [...COLUMNS, IGNORED].find((c) => c[0] === s) || COLUMNS[1];
const stateTag = (s) => { const c = col(s); return h('span', { class: 'state', style: `color:${c[2]}` }, dot(c[2], s !== 'todo'), c[3]); };
const appsOf = (t) => [...new Set([t.app_name, ...t.messages.map((m) => m.app_name)])];
const open = () => state.tasks.filter((t) => t.status !== 'done');
const shown = () => state.tasks.filter((t) => !state.app || appsOf(t).includes(state.app));
const allApps = () => [...new Set(state.tasks.flatMap(appsOf))].sort();
const slug = (name) => name.toLowerCase().replace(/\s+/g, '-');
const tid = (t) => `TT-${t.id}`;

function dueInfo(due) {
  if (!due) return null;
  const d = new Date(due + 'T00:00:00');
  if (Number.isNaN(d.getTime())) return null;
  const today = new Date(); today.setHours(0, 0, 0, 0);
  const days = Math.round((d - today) / 86400000);
  const text = days === 0 ? 'today' : days === 1 ? 'tomorrow' : d.toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
  return { text, soon: days <= 2 };
}
function when(unix) {
  if (!unix) return '';
  const d = new Date(unix * 1000), now = new Date();
  return d.toDateString() === now.toDateString()
    ? d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
    : d.toLocaleDateString(undefined, { month: 'short', day: 'numeric' }) + ' ' + d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
}

let toastTimer;
function toast(text, bad = false, action = null) {
  const t = document.getElementById('toast');
  t.textContent = text; t.className = 'toast' + (bad ? ' bad' : ''); t.hidden = false;
  if (action) t.append(' ', h('button', { type: 'button', class: 'toast-act', onclick: () => { t.hidden = true; action.run(); } }, action.label));
  clearTimeout(toastTimer); toastTimer = setTimeout(() => { t.hidden = true; }, bad ? 9000 : 5000);
}

function renderFilters() {
  document.getElementById('filters').replaceChildren(...allApps().map((name) =>
    h('button', { type: 'button', class: 'pill', 'aria-pressed': String(state.app === name), onclick: () => { state.app = state.app === name ? null : name; render(); } },
      dot(colorOf(name), true), slug(name))));
  document.getElementById('shown-count').replaceChildren(...[`${shown().filter((t) => t.status !== 'done').length} open`,
    state.ignored.length ? h('button', { type: 'button', class: 'pill ign-toggle', 'data-action': 'show-ignored', 'aria-pressed': String(state.showIgnored), title: 'Show the tasks you ignored', onclick: () => { state.showIgnored = !state.showIgnored; render(); } }, `ignored ${state.ignored.length}`) : null].filter(Boolean));
}

function card(t) {
  const due = dueInfo(t.due);
  const el = h('button', { type: 'button', class: 'card', draggable: 'true', 'data-task': String(t.id), 'aria-pressed': String(state.selected === t.id), onclick: () => { state.selected = t.id; render(); } },
    h('div', { class: 'r1' }, h('span', {}, tid(t)), h('span', { style: t.priority === 'high' ? 'color:var(--orange)' : '' }, prio(t.priority)), h('span', { class: 'st' }, stateTag(t.status))),
    h('div', { class: 't' }, t.title),
    h('div', { class: 'r3' },
      appsOf(t).map(sq),
      t.messages.length > 1 ? h('span', { class: 'chip' }, `${t.messages.length} msgs`) : null,
      due ? h('span', { class: 'chip' + (due.soon ? ' hot' : '') }, `due ${due.text}`) : null,
      h('span', { class: 'who' }, t.channel)));
  el.addEventListener('dragstart', (e) => e.dataTransfer.setData('text/plain', String(t.id)));
  return el;
}

async function setStatus(id, status) {
  try {
    await api('set_status', { id, status });
  } catch (e) { toast(`could not change the status: ${e}`, true); return; }
  try {
    await loadBoard();
  } catch (e) { toast(`status saved, but the board could not reload: ${e}`, true); }
}

// Hides the task (status `ignored`); the toast's Undo puts the previous status back.
async function ignore(t) {
  const before = t.status;
  try {
    await api('set_status', { id: t.id, status: 'ignored' });
  } catch (e) { toast(`could not ignore the task: ${e}`, true); return; }
  try {
    await loadBoard();
  } catch (e) { toast(`task hidden, but the board could not reload: ${e}`, true); return; }
  toast(`hidden: ${t.title}`, false, { label: 'Undo', run: () => setStatus(t.id, before) });
}

function renderBoard() {
  const cols = state.showIgnored ? [...COLUMNS, IGNORED] : COLUMNS;
  document.getElementById('board').classList.toggle('five', cols.length === 5);
  document.getElementById('board').replaceChildren(...cols.map(([key, name, color]) => {
    const list = (key === 'ignored' ? state.ignored : shown()).filter((t) => colOf(t) === key && (!state.app || appsOf(t).includes(state.app)));
    const c = h('section', { class: 'col', 'aria-label': name, 'data-col': key },
      h('div', { class: 'col-head' }, dot(color, key !== 'todo'), h('h2', {}, name), h('span', { class: 'n' }, String(list.length))),
      list.length ? list.map(card) : h('div', { class: 'empty' }, 'nothing here'));
    c.addEventListener('dragover', (e) => { e.preventDefault(); c.classList.add('drop'); });
    c.addEventListener('dragleave', () => c.classList.remove('drop'));
    c.addEventListener('drop', (e) => {
      e.preventDefault(); c.classList.remove('drop');
      const id = Number(e.dataTransfer.getData('text/plain'));
      const t = byId(id);
      if (t && t.status !== key) setStatus(id, key);
    });
    return c;
  }));
}

function renderDetail() {
  const pane = document.getElementById('detail');
  const t = byId(state.selected);
  if (!t) {
    pane.replaceChildren(h('div', { class: 'd-top' }, h('span', {}, 'Detail')),
      h('div', { class: 'd-empty' }, state.tasks.length ? 'select a task' : 'no tasks yet — Collect now, then Analyze'));
    return;
  }
  const due = dueInfo(t.due);
  const chans = new Set(t.messages.map((m) => m.app_name + '\u0000' + m.subtitle + '\u0000' + m.title)).size;
  pane.replaceChildren(
    h('div', { class: 'd-top' }, h('span', { class: 'mono' }, tid(t)), h('span', {}, '/'), h('span', { style: 'color:var(--text)' }, 'Detail'),
      t.status === 'ignored'
        ? h('button', { type: 'button', class: 'pill ignore', 'data-action': 'restore', title: 'Put this task back on the board', onclick: () => setStatus(t.id, 'new') }, 'restore')
        : h('button', { type: 'button', class: 'pill ignore', 'data-action': 'ignore', title: 'Not for me: hide this task', onclick: () => ignore(t) }, 'ignore')),
    h('div', { class: 'd-scroll' },
      h('h2', { class: 'd-title' }, t.title),
      h('dl', { class: 'props' },
        h('dt', {}, 'status'), h('dd', {}, COLUMNS.map(([k, n]) => h('button', { type: 'button', class: 'pill', 'data-status': k, 'aria-pressed': String(colOf(t) === k), onclick: () => { if (t.status !== k) setStatus(t.id, k); } }, n.toLowerCase()))),
        h('dt', {}, 'priority'), h('dd', { class: 'mono', style: t.priority === 'high' ? 'color:var(--orange)' : '' }, `${prio(t.priority)} · ${t.priority}`),
        h('dt', {}, 'channel'), h('dd', {}, `${t.app_name} · ${t.channel}`),
        h('dt', {}, 'due'), h('dd', { class: 'mono', style: due && due.soon ? 'color:var(--orange)' : 'color:var(--text-3)' }, due ? `${due.text} · ${t.due}` : 'none')),
      h('div', { class: 'ai' },
        h('div', { class: 'h' }, svg('<path d="M12 3v18M3 12h18M5.6 5.6l12.8 12.8M18.4 5.6L5.6 18.4"/>', 12), 'AI extracted'),
        t.detail ? h('div', { class: 'ai-text', style: 'color:var(--text-2);line-height:1.55' }, t.detail) : null,
        h('code', {}, `from ${t.messages.length} message${t.messages.length === 1 ? '' : 's'} · ${chans} conversation${chans === 1 ? '' : 's'}`)),
      h('div', { class: 'worked' }, h('span', {}, 'Messages'), h('span', { class: 'line' })),
      t.messages.length ? t.messages.map((m) => h('div', { class: 'msg' },
        h('div', { class: 'meta' }, sq(m.app_name), h('b', {}, m.title), h('span', {}, m.subtitle ? `${m.app_name} · ${m.subtitle}` : m.app_name), h('span', { class: 'time' }, when(m.delivered_at))),
        h('div', { class: 'bubble' }, m.body))) : h('div', { class: 'd-empty' }, 'source messages not found')),
    h('div', { class: 'composer' },
      h('div', { class: 'row' }, h('span', { class: 'mono' }, 'reply in the app — never sent from here'))));
}

function renderTree() {
  const apps = allApps().filter((name) => open().some((t) => appsOf(t).includes(name)));
  document.getElementById('open-count').textContent = String(open().length);
  document.getElementById('app-count').textContent = String(apps.length);
  document.getElementById('tree').replaceChildren(...apps.flatMap((name) => {
    const tasks = open().filter((t) => appsOf(t).includes(name));
    const threads = new Map();
    for (const t of tasks) if (t.app_name === name && !threads.has(t.channel)) threads.set(t.channel, t);
    return [
      h('button', { type: 'button', class: 'proj', 'aria-pressed': String(state.app === name), onclick: () => { state.app = state.app === name ? null : name; showView('board'); render(); } },
        sq(name), slug(name), h('span', { class: 'mono', style: 'margin-left:auto;color:var(--text-3)' }, String(tasks.length))),
      ...[...threads.entries()].map(([ch, t]) => h('button', { type: 'button', class: 'thread', onclick: () => { state.selected = t.id; showView('board'); render(); } },
        dot(col(t.status)[2], t.status === 'new'), h('span', {}, ch), h('span', { class: 'c' + (t.status === 'new' ? ' o' : '') }, t.status === 'new' ? 'new' : `+${t.messages.length}`)))
    ];
  }));
  const done = state.tasks.length - open().length;
  document.getElementById('side-foot').replaceChildren(
    h('b', {}, dot(state.chosen ? 'var(--green)' : 'var(--orange)', true), state.chosen ? 'Apps connected' : 'No apps chosen yet'),
    h('span', {}, `${open().length} open · ${done} done`),
    h('span', {}, 'Collect now, then Analyze'));
}

function render() { renderFilters(); renderBoard(); renderDetail(); renderTree(); }

async function loadBoard() {
  const b = await api('load_board');
  state.tasks = b.tasks; state.ignored = b.ignored || []; state.chosen = b.chosen;
  if (!state.ignored.length) state.showIgnored = false;
  if (!state.tasks.some((t) => t.id === state.selected) && !(state.showIgnored && state.ignored.some((t) => t.id === state.selected))) state.selected = (open()[0] || state.tasks[0] || {}).id ?? null;
  render();
  return b;
}

function showView(v) {
  document.querySelectorAll('[data-view]').forEach((b) => { if (b.dataset.view === v) b.setAttribute('aria-current', 'page'); else b.removeAttribute('aria-current'); });
  for (const id of ['board', 'sources']) document.getElementById('view-' + id).hidden = id !== v;
  if (v === 'sources') loadSources();
}

async function loadSources() {
  let s;
  try { s = await api('load_sources'); } catch (e) { toast(`could not load sources: ${e}`, true); return; }
  document.getElementById('src-status').replaceChildren(h('div', { class: 'opt' + (s.error ? '' : ' sel') },
    dot(s.error ? 'var(--red)' : 'var(--green)', true),
    h('div', { class: 't' }, h('b', {}, 'macOS notifications'), h('span', {}, s.error ? 'cannot read — see below' : 'Full Disk Access · read-only')),
    h('span', { class: 'end mono', style: 'color:var(--text-2)', title: 'messages stored' }, String(s.stored))));
  document.getElementById('src-warn').replaceChildren(...(s.error ? [h('div', { class: 'warn' }, s.error)] : []));
  document.getElementById('apps-table').replaceChildren(...(s.apps.length ? s.apps.map((a) =>
    h('tr', {}, h('th', { scope: 'row' }, h('span', { style: 'display:inline-flex;align-items:center;gap:8px' }, sq(a.app_name), a.app_name)),
      h('td', { class: 'mono' }, String(a.messages)), h('td', { class: 'mono' }, String(a.threads)), h('td', { class: 'mono' }, String(a.open_tasks)),
      h('td', {}, h('span', { class: 'switch' + (a.read ? '' : ' off'), role: 'img', 'aria-label': a.read ? 'Read: on' : 'Read: off' }))))
    : [h('tr', {}, h('td', { colspan: '5', style: 'color:var(--text-3)' }, 'nothing collected yet'))]));
}

// ---- Connect your apps ----
const onb = document.getElementById('onb');
async function openConnect(firstOpen) {
  let c;
  try { c = await api('load_connect'); } catch (e) { toast(`could not list apps: ${e}`, true); return; }
  state.connect = c;
  document.getElementById('onb-step').textContent = firstOpen ? 'step 1 of 1 · first open' : 'apps you read';
  document.getElementById('onb-go').textContent = firstOpen ? 'Start watching' : 'Save';
  document.getElementById('onb-error').replaceChildren(...(c.error ? [h('div', { class: 'warn' }, c.error)] : []));
  const row = (a) => h('label', { class: 'app-row' },
    h('input', { type: 'checkbox', checked: a.on, 'data-app': a.app_id, onchange: countOnb }), h('span', { class: 'tog', 'aria-hidden': 'true' }),
    h('div', { class: 't' }, h('b', {}, a.name), h('span', {}, a.app_id)),
    h('span', { class: 'cnt' }, a.notifications ? `${a.notifications} notification${a.notifications === 1 ? '' : 's'}` : 'no notifications yet'));
  const none = (text) => h('div', { class: 'app-row', style: 'cursor:default;color:var(--text-3)' }, text);
  const chat = c.apps.filter((a) => a.chat), other = c.apps.filter((a) => !a.chat);
  document.getElementById('onb-chat').replaceChildren(...(chat.length ? chat.map(row) : [none(c.error ? 'cannot list apps' : 'no chat app has notified yet')]));
  document.getElementById('onb-other').replaceChildren(...(other.length ? other.map(row) : [none('none')]));
  document.getElementById('onb-names').value = c.names.join(', ');
  countOnb();
  onb.hidden = false;
  document.getElementById('onb-go').focus();
}
function countOnb() {
  const total = document.querySelectorAll('#onb [data-app]').length;
  const n = document.querySelectorAll('#onb [data-app]:checked').length;
  document.getElementById('onb-count').textContent = `${n} of ${total} apps on`;
}
const closeOnb = () => { onb.hidden = true; document.getElementById('collect').focus(); };
document.getElementById('onb-go').addEventListener('click', async () => {
  const apps = [...document.querySelectorAll('#onb [data-app]:checked')].map((i) => i.dataset.app);
  const names = document.getElementById('onb-names').value.split(',').map((s) => s.trim()).filter(Boolean);
  try {
    await api('save_connect', { apps, names });
    closeOnb();
    toast(`reading ${apps.length} app${apps.length === 1 ? '' : 's'}`);
    await loadBoard();
  } catch (e) {
    document.getElementById('onb-error').replaceChildren(h('div', { class: 'onb-err' }, String(e)));
  }
});
document.getElementById('onb-later').addEventListener('click', closeOnb);
document.getElementById('open-onb').addEventListener('click', () => openConnect(false));
document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !onb.hidden) closeOnb(); });

// ---- Collect / Analyze ----
async function busy(button, label, work) {
  const span = button.querySelector('span'), before = span.textContent;
  button.disabled = true; span.textContent = label;
  try { await work(); } finally { button.disabled = false; span.textContent = before; }
}
document.getElementById('collect').addEventListener('click', (e) => busy(e.currentTarget, 'Collecting…', async () => {
  try {
    const r = await api('collect');
    toast(`collected ${r.added} new of ${r.seen} notifications, ${r.duplicates} duplicates kept once`);
    await loadBoard();
    if (!document.getElementById('view-sources').hidden) loadSources();
  } catch (err) { toast(`collect failed: ${err}`, true); }
}));
document.getElementById('analyze').addEventListener('click', (e) => busy(e.currentTarget, 'Analyzing…', async () => {
  try {
    const r = await api('analyze');
    if (r.stopped) toast(`claude is unavailable, nothing counted: ${r.stopped}`, true);
    else toast(`analyzed: ${r.calls} calls, ${r.added} new tasks, ${r.updated} updated${r.failed ? `, ${r.failed} unusable replies` : ''}`);
    await loadBoard();
  } catch (err) { toast(`analyze failed: ${err}`, true); }
}));

document.querySelectorAll('[data-view]').forEach((b) => b.addEventListener('click', () => showView(b.dataset.view)));

(() => { const chars = ' .·:+=*#%@'; let out = ''; for (let r = 0; r < 60; r++) { let line = ''; for (let c = 0; c < 140; c++) { const v = Math.sin(c * 0.09 + r * 0.21) + Math.cos(r * 0.13 - c * 0.04); line += chars[Math.max(0, Math.min(chars.length - 1, Math.floor((v + 2) * 1.6) - 2))]; } out += line + '\n'; } document.getElementById('ascii').textContent = out; })();

(async () => {
  try {
    const b = await loadBoard();
    if (!b.chosen) await openConnect(true);
  } catch (e) { toast(`could not open the task store: ${e}`, true); render(); }
})();
