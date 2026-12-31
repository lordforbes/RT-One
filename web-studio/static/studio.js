'use strict';
// RT One Web Studio. Talks to RT One's own web API through server.py, on the same address as this page.
// The live link (sound and control) reuses RT One's live-worker.js, with small additions, and worklets.js.

const $ = (id) => document.getElementById(id);
const SESSION = 'rtone_studio_session';
const SOUND = 'rtone_studio_sound';
const END = 1e9; // RT One brings this back to the end of its queue
const MAX_ROWS = 200;

const state = {
  auth: '', user: '', me: null, snap: null, at: 0, timers: [], base: { songs: [], jingles: [] },
  chat: { last: 0, unread: 0, first: true }, drawn: {}, tabs: { view: 'air', left: 'queue', right: 'station' }, cat: null, baseNo: null, status: null,
};
/** Called with the new catalogue each time RT One's library, playlists or schedule change. */
const onCatalogue = [];
/** Called when a screen is shown. */
const onView = {};

// ------------------------------------------------------------------ helpers

function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k.startsWith('on')) node.addEventListener(k.slice(2), v);
    else if (k in node) node[k] = v;
    else node.setAttribute(k, v);
  }
  node.append(...children.filter((c) => c != null && c !== false));
  return node;
}
const text = (id, t) => { if ($(id).textContent !== String(t)) $(id).textContent = t; };
const show = (id, on) => { $(id).hidden = !on; };
const total = (list) => list.reduce((a, b) => a + b, 0);
const press = (node, on) => node.setAttribute('aria-pressed', Boolean(on));
const plain = (s) => String(s ?? '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();
const stored = (key) => { try { return JSON.parse(localStorage.getItem(key)) || {}; } catch { return {}; } };

function clock(sec) {
  const s = Math.max(0, Math.floor(Number.isFinite(sec) ? sec : 0));
  const pad = (n) => String(n).padStart(2, '0');
  return (s >= 3600 ? `${Math.floor(s / 3600)}:` : '') + `${pad(Math.floor((s % 3600) / 60))}:${pad(s % 60)}`;
}

let toastTimer = 0;
function toast(msg, bad = false) {
  text('toast', msg);
  $('toast').className = bad ? 'bad' : '';
  show('toast', true);
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => show('toast', false), bad ? 6000 : 2500);
}

function ask(question, yes) {
  text('ask-text', question);
  text('ask-yes', yes);
  $('ask').returnValue = 'no';
  $('ask').showModal();
  return new Promise((done) => $('ask').addEventListener('close', () => done($('ask').returnValue === 'yes'), { once: true }));
}

async function call(path, options = {}) {
  let res;
  try {
    res = await fetch(path, { redirect: 'manual', ...options, headers: { Authorization: state.auth, ...options.headers } });
  } catch {
    throw Object.assign(new Error("Can't reach the studio server. Check your network."), { offline: true });
  }
  // Behind Cloudflare Access, an ended sign-in answers with a redirect to its own page. RT One never redirects.
  if (res.type === 'opaqueredirect') throw Object.assign(new Error('Your Cloudflare sign-in has ended. Reload the page to sign in again.'), { offline: true });
  if (res.ok) return res;
  const data = await res.json().catch(() => null);
  const msg = res.status === 413 && !data ? 'This file is too large to send from outside. The limit there is 100 MB: use the station network, or a smaller file.' : res.status === 401 ? 'The name or password was not accepted.' : data?.error || `RT One answered with error ${res.status}.`;
  throw Object.assign(new Error(english(msg)), { status: res.status, offline: res.status === 502 });
}
const get = (path) => call(path).then((r) => r.json());
const post = (path, body) => call(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }).then((r) => r.json());

// ------------------------------------------------------------------ signing in

function signedOut(msg = '') {
  state.timers.forEach(clearInterval);
  state.timers = [];
  state.me = null;
  dropLink();
  closeMic();
  stopPreview();
  show('studio', false);
  show('login', true);
  text('login-error', msg);
  show('login-error', Boolean(msg));
}

async function enter() {
  state.me = await get('/api/me');
  // RT One swaps the password for a session. Only a session is ever kept in the browser.
  const { session } = await get('/api/session').catch((e) => { if (e.offline) throw e; return {}; });
  if (session) {
    state.auth = session;
    localStorage.setItem(SESSION, JSON.stringify({ auth: session, user: state.user }));
  }
  Object.assign(state, { snap: null, drawn: {}, chat: { last: 0, unread: 0, first: true } });
  $('chat').replaceChildren();
  text('who', state.me.username || state.user);
  show('login', false);
  show('studio', true);
  state.timers.forEach(clearInterval);
  state.timers = [setInterval(poll, 1000), setInterval(drawTimes, 200), setInterval(pollChat, 3000), setInterval(refreshMe, 15000), setInterval(pollStatus, 3000)];
  state.baseNo = null;
  tab('view', state.tabs.view);
  tab('left', state.tabs.left);
  tab('right', state.tabs.right);
  drawLink();
  poll();
  pollChat();
  await loadLibrary();
  pollStatus();
}

$('login-form').addEventListener('submit', async (ev) => {
  ev.preventDefault();
  $('login-btn').disabled = true;
  show('login-error', false);
  state.user = $('user').value.trim();
  state.auth = `User ${encodeURIComponent(state.user)}:${encodeURIComponent($('pass').value)}`;
  try {
    await enter();
    $('pass').value = '';
  } catch (e) {
    state.auth = '';
    text('login-error', e.message);
    show('login-error', true);
  } finally {
    $('login-btn').disabled = false;
  }
});

$('logout').addEventListener('click', async () => {
  if (link.talking && !(await ask('Your microphone is on air. Sign out anyway?', 'Sign out'))) return;
  if (!(await leavePlaylist())) return;
  localStorage.removeItem(SESSION);
  state.auth = '';
  signedOut();
});

/** Permissions can change in RT One while this page is open. */
async function refreshMe() {
  if (document.hidden || !state.me) return;
  const me = await get('/api/me').catch(() => null);
  if (!me || !state.me || JSON.stringify(me) === JSON.stringify(state.me)) return;
  state.me = me;
  state.drawn = {};
  drawLibrary();
  drawAir();
  drawLink();
}

// ------------------------------------------------------------------ tabs

function tab(side, name) {
  state.tabs[side] = name;
  for (const b of document.querySelectorAll(`[data-tabs=${side}] [data-tab]`)) {
    b.tabIndex = b.dataset.tab === name ? 0 : -1;
    b.setAttribute('aria-selected', b.dataset.tab === name);
    document.querySelector(`[data-panel=${b.dataset.tab}]`).hidden = b.dataset.tab !== name;
  }
  onView[name]?.();
  if (name === 'mic') listMics();
  if (name === 'chat') {
    state.chat.unread = 0;
    drawUnread();
    $('chat').scrollTop = $('chat').scrollHeight;
  }
}
for (const bar of document.querySelectorAll('[data-tabs]')) {
  bar.addEventListener('click', (ev) => {
    const b = ev.target.closest('[data-tab]');
    if (b) tab(bar.dataset.tabs, b.dataset.tab);
  });
  bar.addEventListener('keydown', (ev) => {
    if (ev.key !== 'ArrowRight' && ev.key !== 'ArrowLeft') return;
    const all = [...bar.querySelectorAll('[data-tab]:not([hidden])')];
    const i = all.indexOf(document.activeElement);
    if (i < 0) return;
    const to = all[(i + (ev.key === 'ArrowRight' ? 1 : -1) + all.length) % all.length];
    to.focus();
    tab(bar.dataset.tabs, to.dataset.tab);
  });
}

// ------------------------------------------------------------------ on air

const LIVE_KEYS = ['current', 'current_pos', 'current_len', 'current_intro_left', 'current_outro_left', 'paused', 'live_talk', 'automatic',
  'block', 'skip_intro', 'loop_intro', 'ignore_mix_end', 'refrain', 'repeat'];

let polling = false;
async function poll() {
  if (polling || document.hidden || !state.me) return;
  polling = true;
  try {
    const snap = await get('/api/air');
    if (!state.me) return;
    if (link.open && state.snap) {
      // The live link sends these more often, so its values win.
      for (const k of LIVE_KEYS) if (k in state.snap) snap[k] = state.snap[k];
    } else state.at = performance.now();
    state.snap = snap;
    show('offline', false);
    drawAir();
  } catch (e) {
    if (e.status === 401) return signedOut('Your session has ended. Sign in again.');
    text('offline', e.status === 404 ? 'This version of RT One is too old for the web studio.' : e.message);
    show('offline', true);
  } finally {
    polling = false;
  }
}

/** Redraws a list only when its content changed, so that buttons don't move under the pointer. */
function once(name, value, draw) {
  const key = JSON.stringify(value);
  if (state.drawn[name] === key) return;
  state.drawn[name] = key;
  draw();
}

const nameOf = (it) => el('div', { className: 'name' }, el('span', { textContent: it.title || 'Untitled' }), it.artist || it.style ? el('span', { className: 'dim small' }, it.artist || '', it.style ? el('b', { className: 'style', textContent: `${it.artist ? '  ' : ''}${named(it.style)}` }) : null) : null);
const empty = (msg) => el('li', { className: 'empty', textContent: msg });

function drawAir() {
  const s = state.snap;
  if (!s) return;
  text('station', s.station || 'RT One');
  const [label, cls] = s.live_talk ? ['Live', 'red'] : s.paused ? ['Paused', 'amber'] : [s.automatic ? 'Automation' : 'Manual', ''];
  text('mode', label);
  $('mode').className = `tag ${cls}`;
  const other = s.live_user && !link.open ? s.live_user : '';
  text('live-who', other ? `${other} has control` : '');
  show('live-who', Boolean(other));

  text('now-artist', s.current?.artist || '');
  text('now-title', s.current ? s.current.title || 'Untitled' : 'Nothing on air');
  text('playlist', s.current_playlist || '–');
  text('next-playlist', s.next_playlist || '–');
  text('next-ad', s.next_ad || '–');
  text('next-event', s.next_event || '–');
  paint($('deck'), toneOf(s.current));
  $('deck').classList.toggle('playing', Boolean(s.current) && !s.paused);
  drawTimes();

  const queue = s.queue || [];
  const total = s.queue_len ?? queue.length;
  const can = Boolean(state.me?.live) && !s.block;
  text('queue-count', total);
  text('queue-note', !state.me?.live ? 'Your account can only view the queue. In RT One, allow it to go live to change this.' : s.block ? 'The queue is locked.' : '');
  show('queue-note', !can);
  const sortable = can && link.open;
  if (queueDrag.from < 0) once('queue', [queue.map((i) => [i.uid, i.title, i.artist, Math.round(i.duration), Math.round(i.intro || 0), i.time_label, toneOf(i)]), total, can, sortable], () => {
    const rows = queue.map((it, i) => sortQueue(sortable, i, paint(el('li', {},
      el('span', { className: 'at num', textContent: (it.time_label || '').slice(0, 5) }),
      LABELS[it.kind] ? el('span', { className: 'tag small tone', textContent: LABELS[it.kind] }) : null,
      nameOf(it),
      el('span', { className: 'length num' }, el('span', { className: 'dim', textContent: it.duration > 0 ? clock(it.duration) : '' }),
        it.intro >= 1 && ['Song', 'Jingle', 'File'].includes(it.kind) ? el('span', { className: 'cue small', textContent: `Intro ${Math.round(it.intro)}s` }) : null),
      can ? el('span', { className: 'act' },
        sortable && i ? el('button', { textContent: '↑', 'aria-label': `Move ${it.title} up`, onclick: () => moveInQueue(i, i - 1) }) : null,
        sortable && i < Math.min(queue.length, link.rows.length) - 1 ? el('button', { textContent: '↓', 'aria-label': `Move ${it.title} down`, onclick: () => moveInQueue(i, i + 1) }) : null,
        i ? el('button', { className: 'go', textContent: 'Play next', onclick: () => queueDo({ action: 'move_top', uid: it.uid }, 'Moved to play next') }) : null,
        removeButton(it)) : null), toneOf(it))));
    if (total > queue.length) rows.push(empty(`and ${total - queue.length} more in RT One`));
    $('queue').replaceChildren(...(rows.length ? rows : [empty('The queue is empty. Add songs from the library.')]));
  });

  const past = s.history || [];
  once('played', past.map((i) => [i.time_label, i.title, toneOf(i)]), () => {
    $('played').replaceChildren(...(past.length ? past.map((it) => paint(el('li', {}, el('span', { className: 'at num', textContent: (it.time_label || '').slice(0, 5) }), nameOf(it)), toneOf(it))) : [empty('Nothing has aired yet.')]));
  });
  drawControls();
}

function drawTimes() {
  text('clock', new Date().toLocaleTimeString('en-GB'));
  const s = state.snap;
  if (!s) return;
  const gone = s.paused || !s.current ? 0 : (performance.now() - state.at) / 1000;
  const len = Math.max(0, s.current_len || 0);
  const pos = Math.min(len, Math.max(0, (s.current_pos || 0) + gone));
  const left = Math.max(0, len - pos);
  const intro = (s.current_intro_left || 0) - gone;
  const outro = (s.current_outro_left || 0) - gone;
  text('left', s.current && len ? clock(left) : '--:--');
  $('left').classList.toggle('soon', Boolean(s.current) && len > 0 && left < 15);
  text('elapsed', clock(pos));
  text('total', clock(len));
  text('cue', s.current && intro > 0.2 ? `Intro ${Math.ceil(intro)}s` : s.current && outro > 0.2 && outro < 30 ? `Outro in ${Math.ceil(outro)}s` : '');
  $('progress').style.width = len ? `${(pos / len) * 100}%` : '0';
  if (link.talking) text('talk', `On air ${clock((performance.now() - link.since) / 1000)}. Click to stop`);
}

const queueDrag = { from: -1 };
/** RT One sends the first rows of the queue over the live link; those can be put in any order. */
function sortQueue(on, i, row) {
  if (!on || i >= link.rows.length) return row;
  row.draggable = true;
  row.addEventListener('dragstart', (ev) => { queueDrag.from = i; ev.dataTransfer.effectAllowed = 'move'; ev.dataTransfer.setData('text/plain', ''); });
  row.addEventListener('dragover', (ev) => { if (queueDrag.from >= 0) { ev.preventDefault(); row.classList.add(i > queueDrag.from ? 'below' : 'above'); } });
  row.addEventListener('dragleave', () => row.classList.remove('above', 'below'));
  row.addEventListener('dragend', () => { queueDrag.from = -1; });
  row.addEventListener('drop', (ev) => { ev.preventDefault(); const from = queueDrag.from; queueDrag.from = -1; row.classList.remove('above', 'below'); if (from >= 0) moveInQueue(from, i); });
  return row;
}
/** RT One compares with the rows this started from, so an item that has gone on air meanwhile doesn't come back. */
function moveInQueue(from, to) {
  const shown = (state.snap?.queue || []).map((q) => q.uid);
  const base = link.rows.filter((u) => shown.includes(u));
  const [uid, target] = [shown[from], shown[to]];
  if (from === to || !link.open || !base.includes(uid) || !base.includes(target)) return;
  const order = base.filter((u) => u !== uid);
  order.splice(order.indexOf(target) + (from < to ? 1 : 0), 0, uid);
  worker.postMessage({ edit: { seq: ++link.seq, base, rows: order.map((u) => ({ uid: u })) } });
  setTimeout(poll, 300);
}

async function queueDo(body, done) {
  try {
    await post('/api/queue/action', body);
    toast(done);
    setTimeout(poll, 250);
  } catch (e) {
    toast(e.message, true);
  }
}

/** The first click asks, the second one removes. */
/** The second click counts even if the queue was redrawn after the first. */
const sure = { uid: null, until: 0 };
function removeButton(it) {
  const b = el('button', { textContent: 'Remove', 'aria-label': `Remove ${it.title}` });
  const asking = () => sure.uid === it.uid && performance.now() < sure.until;
  const face = () => { b.textContent = asking() ? 'Sure?' : 'Remove'; b.classList.toggle('danger', asking()); b.setAttribute('aria-label', `${asking() ? 'Sure? ' : ''}Remove ${it.title}`); if (asking()) setTimeout(face, sure.until - performance.now() + 20); };
  b.addEventListener('click', () => {
    if (asking()) { sure.uid = null; face(); return queueDo({ action: 'remove', uid: it.uid }, 'Removed from the queue'); }
    Object.assign(sure, { uid: it.uid, until: performance.now() + 3000 });
    face();
  });
  face();
  return b;
}

// ------------------------------------------------------------------ library

const KINDS = { scheduled: 'Scheduled', template: 'Template', archived: 'Archived', trashed: 'Bin' };
const hms = (sec) => [sec / 3600, (sec % 3600) / 60, sec % 60].map((n) => String(Math.floor(n)).padStart(2, '0')).join(':');

/** RT One's overall state, which also says when the catalogue has changed. */
let checking = false;
async function pollStatus() {
  if (checking || document.hidden || !state.me) return;
  checking = true;
  try {
    const s = await get('/api/status');
    if (!state.me) return;
    state.status = s;
    text('encoders', `${s.encoders_active} of ${s.encoders_total} encoders`);
    show('encoders', s.encoders_total > 0);
    $('encoders').className = `tag ${s.encoders_bad ? 'red' : s.encoders_active ? 'green' : ''}`;
    show('logger', s.logger_active);
    text('alerts', (s.alerts || []).map(english).join('. '));
    drawStation();
    show('alerts', Boolean(s.alerts?.length));
    // Its own first number is 0 while RT One prepares the catalogue.
    if (s.base_no && s.base_no !== state.baseNo) {
      const first = state.baseNo === null;
      state.baseNo = s.base_no;
      if (!first) await loadLibrary();
    }
  } catch { /* the on-air poll already shows that RT One is away */ } finally {
    checking = false;
  }
}

/** Action sets named "Studio: something on" and "... off" (07-actions.sh) become switches; the others stay buttons. */
const runSet = async (x) => { try { await post('/api/actions/run', { id: x.id }); toast(`${x.name.replace(/^Studio: /, '')}: done`); setTimeout(() => { poll(); pollStatus(); }, 1500); } catch (e) { toast(e.message, true); } };
const OFF_ASK = { Encoders: 'Stop every encoder? Listeners will be cut off.', Commercials: 'Stop playing commercials?', 'Scheduled playlists': 'Stop scheduled playlists from starting?', Events: 'Stop events from running?' };

function drawActions() {
  const sets = (state.cat?.act?.sets || []).map((x) => (Array.isArray(x) ? { id: x[0], name: x[1] } : x));
  const pairs = new Map();
  const others = [];
  for (const x of sets) {
    const m = x.name.match(/^Studio: (.+) (on|off)$/);
    if (!m) { others.push(x); continue; }
    pairs.set(m[1], { ...pairs.get(m[1]), [m[2]]: x });
  }
  const may = Boolean(state.me?.live);
  text('switch-note', pairs.size ? (may ? 'These act at once.' : 'Your account can only watch.') : 'Not set up yet. On the server, run 07-actions.sh.');
  $('switches').replaceChildren(...[...pairs].map(([name, p]) => el('div', { className: 'switch' }, el('span', { textContent: name }),
    p.on ? el('button', { textContent: 'On', 'aria-label': `${name} on`, disabled: !may, onclick: () => runSet(p.on) }) : null,
    p.off ? el('button', { textContent: 'Off', 'aria-label': `${name} off`, disabled: !may, onclick: async () => { if (await ask(OFF_ASK[name] || `Switch ${name.toLowerCase()} off?`, 'Switch off')) runSet(p.off); } }) : null)));
  show('actions-box', others.length > 0);
  $('actions').replaceChildren(...others.map((x) => el('button', { textContent: x.name, disabled: !may, onclick: () => runSet(x) })));
}

function drawStation() {
  const [a, s, cat] = [state.snap, state.status, state.cat];
  if (!a || !s || !cat) return;
  const facts = [['Encoders', s.encoders_bad ? 'One can’t connect' : s.encoders_active ? `${s.encoders_active} of ${s.encoders_total} streaming` : 'None streaming'], ['Logger', s.logger_active ? 'Recording' : 'Off'],
    ['Library', `${cat.songs?.length || 0} songs, ${cat.jingles?.length || 0} ${cat.jingles?.length === 1 ? 'jingle' : 'jingles'}`], ['Playlists', `${cat.playlists?.filter((p) => p.kind === 'scheduled').length || 0} scheduled`],
    ['In the queue', `${a.queue_len ?? a.queue?.length ?? 0} items, ${clock(total((a.queue || []).map((q) => q.duration || 0)))}`]];
  once('facts', facts, () => $('facts').replaceChildren(...facts.flatMap(([k, v]) => [el('dt', { textContent: k }), el('dd', { textContent: v })])));
}

/** Sends a playback command over the live link. RT One's reply, if it refuses, arrives as a message. */
function control(what, more = {}, done = '') {
  if (!link.open) return toast('Take control on the On air screen first.', true);
  worker.postMessage({ control: { what, on: true, ...more } });
  if (done) toast(done);
  setTimeout(poll, 400);
}

async function loadLibrary() {
  $('reload').disabled = true;
  try {
    const cat = await get('/api/catalog');
    state.cat = cat;
    learnTones(cat);
    state.base.songs = (cat.songs || []).map((s) => ({
      style: s.genre, tone: styleTone(s.genre), audio: `${s.id}`, title: s.title, artist: [s.artist, s.year > 0 ? s.year : ''].filter(Boolean).join(', '), duration: s.duration, enabled: s.enabled !== false,
      groups: [s.genre, s.style, s.genre3].map((g) => (g || '').trim()).filter(Boolean),
      find: plain([s.artist, s.title, s.album, s.genre, s.style, s.genre3].join(' ')),
      item: { kind: 'Song', song_id: s.id, title: s.artist ? `${s.artist} - ${s.title}` : s.title }, marks: s.marks,
    }));
    state.base.jingles = (cat.jingles || []).map((j) => ({
      tone: 'jingle', audio: `j${j.id}`, title: j.title, artist: [j.family, j.group].filter(Boolean).join(', '), duration: j.duration, enabled: j.enabled !== false,
      groups: [(j.group || '').trim()].filter(Boolean),
      find: plain([j.title, j.family, j.group].join(' ')),
      item: { kind: 'Jingle', title: j.title, path: j.path, marks: j.marks, fade_out: j.fade_out, volume: j.volume, note: j.group, lufs: j.lufs, peak: j.peak },
    }));
    state.base.lists = (cat.playlists || []).filter((p) => p.kind !== 'trashed').map((p) => ({
      tone: 'list', list: p.id, title: p.title || 'Untitled', artist: `${KINDS[p.kind] || p.kind}, ${p.item_count} items`, duration: p.duration, enabled: true, groups: [KINDS[p.kind] || p.kind], find: plain(p.title),
    }));
    state.base.breaks = (cat.sequences || []).map((q) => ({
      tone: 'ads', title: `${hms(q.time)}  ${q.title}`, artist: `${q.spots} ${q.spots === 1 ? 'spot' : 'spots'}`, duration: q.duration, enabled: q.enabled, groups: [], find: plain(`${hms(q.time)} ${q.title} ${q.comment}`),
      append: true, item: { kind: 'SequenceMarker', sequence_id: q.id, title: q.title },
    }));
    drawGroups();
    drawLibrary();
    drawActions();
    for (const f of onCatalogue) f(cat);
  } catch (e) {
    text('lib-count', `The library could not be loaded. ${e.message}`);
  } finally {
    $('reload').disabled = false;
  }
}

function drawGroups() {
  const names = new Map();
  for (const g of state.base[$('kind').value].flatMap((s) => s.groups)) if (!names.has(plain(g))) names.set(plain(g), g);
  const all = [...names].sort((a, b) => a[1].localeCompare(b[1]));
  show('group', all.length > 1);
  $('group').replaceChildren(el('option', { value: '', textContent: { songs: 'All styles', jingles: 'All groups', lists: 'All kinds', breaks: 'All' }[$('kind').value] }), ...all.map(([k, n]) => el('option', { value: k, textContent: named(n) })));
}

function drawLibrary() {
  const words = plain($('search').value).split(/\s+/).filter(Boolean);
  const group = $('group').value;
  const kind = $('kind').value;
  const list = state.base[kind].filter((s) => (!group || s.groups.some((g) => plain(g) === group)) && words.every((w) => s.find.includes(w)));
  const noun = { songs: ['song', 'songs'], jingles: ['jingle', 'jingles'], lists: ['playlist', 'playlists'], breaks: ['commercial break', 'commercial breaks'] }[kind];
  text('lib-count', `${list.length} ${noun[list.length === 1 ? 0 : 1]}${list.length > MAX_ROWS ? `, showing the first ${MAX_ROWS}. Search to narrow it down` : ''}`);
  const can = Boolean(state.me?.live);
  $('library').replaceChildren(...(list.length ? list.slice(0, MAX_ROWS).map((s) => {
    const row = el('li', {},
      s.audio ? previewButton(s) : null,
      nameOf(s),
      el('span', { className: 'dim num', textContent: s.duration > 0 ? clock(s.duration) : '' }),
      !can ? null : s.list ? el('span', { className: 'act' },
        el('button', { className: 'go', textContent: 'Play next', onclick: () => control('load_top', { id: s.list }, `${s.title}: loaded to play next`) }),
        el('button', { textContent: 'Add to end', onclick: () => control('load', { id: s.list }, `${s.title}: added to the end`) }),
        el('button', { textContent: 'Replace queue', onclick: () => replaceQueue(s) })) : s.append ? el('span', { className: 'act' },
        // Only the live link fills a break with its spots.
        el('button', { textContent: 'Add to end', onclick: () => control('append', { items: [s.item] }, 'Commercials added to the end') })) : el('span', { className: 'act' },
        el('button', { className: 'go', textContent: 'Play next', onclick: () => queueDo({ action: 'insert', at: 0, items: [s.item] }, 'Added to play next') }),
        el('button', { textContent: 'Add to end', onclick: () => queueDo({ action: 'insert', at: END, items: [s.item] }, 'Added to the end') })));
    paint(row, s.tone);
    if (!s.enabled) { row.classList.add('off'); row.title = 'Disabled in RT One'; }
    return row;
  }) : [empty(state.base[kind].length ? 'Nothing matches. Try fewer words.' : `RT One has no ${noun[1]} yet.`)]));
}
const previewButton = (s) => el('button', { textContent: preview.id === s.audio ? 'Stop' : 'Preview', 'data-audio': s.audio, 'aria-label': `Preview ${s.title}`, onclick: () => togglePreview(s.audio) });
async function replaceQueue(p) {
  if (await ask(`Replace the whole queue with ${p.title}? The current item keeps playing.`, 'Replace')) control('replace', { id: p.list ?? p.id }, `${p.title}: queue replaced`);
}

let typing = 0;
$('search').addEventListener('input', () => { clearTimeout(typing); typing = setTimeout(drawLibrary, 120); });
$('group').addEventListener('change', drawLibrary);
$('kind').addEventListener('change', () => { drawGroups(); drawLibrary(); });
$('reload').addEventListener('click', loadLibrary);

// Previews play in this browser only, never on air.
const player = new Audio();
const preview = { id: '', url: '' };
player.addEventListener('ended', () => preview.url && stopPreview());
function markPreview() {
  for (const b of document.querySelectorAll('[data-audio]')) b.textContent = b.dataset.audio === preview.id ? 'Stop' : 'Preview';
}
function stopPreview() {
  player.pause();
  if (preview.url) URL.revokeObjectURL(preview.url);
  Object.assign(preview, { id: '', url: '' });
  markPreview();
}
async function togglePreview(id) {
  const same = preview.id === id;
  stopPreview();
  if (same) return;
  if (link.talking) return toast('Your microphone is on air. Stop talking before you preview.', true);
  preview.id = id;
  markPreview();
  try {
    const blob = await (await call(`/api/audio/${id}`)).blob();
    if (preview.id !== id) return;
    preview.url = URL.createObjectURL(blob);
    player.src = preview.url;
    await player.play();
  } catch (e) {
    if (preview.id !== id) return;
    stopPreview();
    toast(e.status ? e.message : "This browser can't play that file.", true);
  }
}

// ------------------------------------------------------------------ live link: control, sound, microphone

const link = { wanted: false, open: false, talking: false, since: 0, latency: 0, note: null, wait: 0, retry: 0, light: false, lock: null, rows: [], seq: 0 };
const sound = { ctx: null, volume: null, monitor: null, low: null, gain: null, micNode: null, stream: null, source: null, opening: null, peak: 0, shown: -60, listening: false };
const settings = { device: '', gain: 0, phones: true, noise: false, volume: 80, ...stored(SOUND) };
const keep = () => localStorage.setItem(SOUND, JSON.stringify(settings));

let worker = null;
function theWorker() {
  if (!worker) {
    worker = new Worker('/live-worker.js');
    worker.onmessage = fromWorker;
    worker.postMessage({ backMuted: true });
  }
  return worker;
}

const dial = () => theWorker().postMessage({ open: { url: `wss://${location.host}/api/live/web`, auth: state.auth } });

async function keepAwake() {
  if (!link.wanted || document.hidden) return;
  link.lock = await navigator.wakeLock?.request('screen').catch(() => null);
}

function takeLink() {
  link.wanted = true;
  liveNote('');
  dial();
  keepAwake();
  drawLink();
}

function dropLink() {
  if (link.talking) setTalk(false);
  clearTimeout(link.retry);
  Object.assign(link, { wanted: false, open: false, latency: 0, wait: 0 });
  worker?.postMessage({ close: true });
  link.lock?.release().catch(() => {});
  link.lock = null;
  sound.listening = false;
  mixSound();
  drawLink();
}

function liveNote(msg) {
  text('live-note', msg);
  show('live-note', Boolean(msg));
}

function fromWorker({ data: m }) {
  if (m.open) {
    Object.assign(link, { open: true, note: null, wait: 0, light: false, seq: 0, rows: [] });
    liveNote('');
    mixSound();
  }
  if (m.refused) {
    dropLink();
    closeMic();
    if (m.refused === 401) return signedOut('Your session has ended. Sign in again.');
    toast(english(m.error || 'RT One refused control.'), true);
    liveNote(english(m.error || 'RT One refused control.'));
  }
  if (m.closed && link.wanted) {
    const was = link.talking;
    Object.assign(link, { open: false, talking: false, latency: 0 });
    mixSound();
    liveNote(was ? 'Connection lost: your microphone is no longer on air. Trying again.' : 'Connection lost. Trying again.');
    if (was) toast('Connection lost: your microphone is no longer on air.', true);
    link.wait = Math.min((link.wait || 750) * 2, 20000);
    clearTimeout(link.retry);
    link.retry = setTimeout(() => link.wanted && dial(), link.wait);
  }
  if (m.status && link.open) {
    const s = state.snap || {};
    state.snap = { ...s, ...m.status, queue: s.queue || [], history: s.history || [], queue_len: s.queue_len };
    state.at = performance.now();
    drawAir();
    return;
  }
  if (m.queue) {
    if (link.note !== null && m.noteNo !== link.note && m.note) toast(english(m.note), true);
    link.note = m.noteNo;
    link.rows = m.items.map((i) => i.uid);
    state.drawn.queue = '';
    poll();
  }
  if ('latency' in m) link.latency = m.latency;
  if (m.light) link.light = true;
  drawLink();
}

/** Playback buttons follow what RT One reports, not what was clicked. */
const TOGGLES = { pause: 'paused', auto: 'automatic' };
function drawControls() {
  const s = state.snap;
  for (const b of document.querySelectorAll('#transport button, #options button, #clear')) b.disabled = !link.open;
  for (const b of document.querySelectorAll('[data-toggle]')) press(b, s?.[TOGGLES[b.dataset.toggle] || b.dataset.toggle]);
}

function drawLink() {
  const may = Boolean(state.me?.live);
  drawControls();
  $('link').disabled = !may;
  text('link', link.wanted ? 'Release control' : 'Take control');
  $('link').className = link.wanted ? '' : 'primary';
  text('link-note', !may ? 'Your account can only watch. In RT One, allow it to go live to control the station.'
    : link.open ? 'You have control. Drag the queue into any order. The microphone is separate, under Sound and mic.'
    : link.wanted ? 'Connecting to RT One.' : 'Take control to use the playback buttons, listen or go live.');
  $('listen').disabled = !link.open;
  text('listen', sound.listening ? 'Stop listening' : 'Listen');
  press($('listen'), sound.listening);
  text('mic', sound.stream ? 'Close microphone' : 'Open microphone');
  $('mic').disabled = !may || link.talking;
  $('talk').disabled = !link.open || !sound.stream;
  $('talk-next').disabled = !link.talking;
  press($('talk'), link.talking);
  if (!link.talking) text('talk', !link.open ? 'Take control to talk' : !sound.stream ? 'Open the microphone to talk' : 'Talk on air');
  document.body.classList.toggle('talking', link.talking);
  text('latency', link.open && link.latency ? `Delay ${Math.round(link.latency)} ms${link.light ? ', slow connection: reduced voice quality' : ''}` : '');
}

$('link').addEventListener('click', async () => {
  if (!link.wanted) return takeLink();
  if (link.talking && !(await ask('Your microphone is on air. Release control?', 'Release'))) return;
  dropLink();
  closeMic();
});

for (const b of document.querySelectorAll('[data-toggle]')) {
  b.addEventListener('click', async () => {
    const what = b.dataset.toggle;
    const on = !state.snap?.[TOGGLES[what] || what];
    if (on && b.dataset.ask && !(await ask(b.dataset.ask, b.textContent))) return;
    if (link.open) worker.postMessage({ control: { what, on } });
  });
}
let nextBusy = false;
document.querySelector('[data-do=next]').addEventListener('click', () => {
  if (nextBusy || !link.open) return;
  nextBusy = true; // a double click must not skip two songs
  setTimeout(() => { nextBusy = false; }, 1000);
  worker.postMessage({ next: true });
});
document.querySelector('[data-do=stop]').addEventListener('click', async (ev) => {
  if (await ask(ev.target.dataset.ask, 'Stop') && link.open) worker.postMessage({ control: { what: 'stop', on: true } });
});
$('clear').addEventListener('click', async () => {
  if (await ask('Remove everything from the queue?', 'Clear queue') && link.open) worker.postMessage({ control: { what: 'clear', on: true } });
});

// The audio graph is built once: monitor -> speakers, and microphone -> live link.
function openSound() {
  sound.opening ||= (async () => {
    if (sound.ctx) return sound.ctx.resume();
    const ctx = new AudioContext({ latencyHint: 'interactive', sampleRate: 48000 });
    ctx.resume();
    await ctx.audioWorklet.addModule('/worklets.js');
    const monitor = new AudioWorkletNode(ctx, 'monitor-in', { numberOfInputs: 0, outputChannelCount: [2] });
    const volume = new GainNode(ctx, { gain: 0 });
    monitor.connect(volume).connect(ctx.destination);
    const low = new BiquadFilterNode(ctx, { type: 'highpass', frequency: 90, Q: 0.7 });
    const gain = new GainNode(ctx);
    const micNode = new AudioWorkletNode(ctx, 'mic-out', { numberOfOutputs: 1, outputChannelCount: [1] });
    low.connect(gain).connect(micNode).connect(ctx.destination); // silent, but keeps the microphone running
    micNode.port.onmessage = (e) => { if ('peak' in e.data) sound.peak = Math.max(sound.peak, e.data.peak); else sound.take?.push(e.data.pcm); };
    const [m, b] = [new MessageChannel(), new MessageChannel()];
    micNode.port.postMessage({ net: m.port1 }, [m.port1]);
    monitor.port.postMessage({ net: b.port1 }, [b.port1]);
    theWorker().postMessage({ micPort: m.port2, backPort: b.port2 }, [m.port2, b.port2]);
    Object.assign(sound, { ctx, monitor, volume, low, gain, micNode });
    mixSound();
  })().finally(() => { sound.opening = null; });
  return sound.opening;
}

function mixSound() {
  if (!sound.ctx) return;
  // Without headphones the return would go back into the microphone, so it is cut while talking.
  const muted = !sound.listening || (link.talking && !settings.phones);
  worker?.postMessage({ backMuted: !sound.listening });
  sound.volume.gain.setTargetAtTime(muted ? 0 : (settings.volume / 100) ** 2 * 1.5, sound.ctx.currentTime, 0.015);
  sound.gain.gain.value = 10 ** (settings.gain / 20);
}

$('listen').addEventListener('click', async () => {
  const on = !sound.listening;
  try {
    if (on) await openSound();
    sound.listening = on && link.open;
    mixSound();
  } catch (e) {
    toast(`Sound could not be started: ${e.message}`, true);
  }
  drawLink();
});

async function listMics() {
  const list = ((await navigator.mediaDevices?.enumerateDevices().catch(() => [])) || []).filter((d) => d.kind === 'audioinput' && d.deviceId && d.deviceId !== 'default');
  $('mic-device').replaceChildren(el('option', { value: '', textContent: 'Default microphone' }), ...list.map((d, i) => el('option', { value: d.deviceId, textContent: d.label || `Microphone ${i + 1}` })));
  $('mic-device').value = list.some((d) => d.deviceId === settings.device) ? settings.device : '';
}

function explain(e) {
  if (e.name === 'NotAllowedError') return "The browser is blocking the microphone. Allow it in this site's settings, then try again.";
  if (e.name === 'NotFoundError' || e.name === 'OverconstrainedError') return 'That microphone was not found. Choose another one.';
  if (e.name === 'NotReadableError') return 'Another program is using the microphone.';
  return `The microphone could not be opened: ${e.message}`;
}

async function plugMic() {
  if (!navigator.mediaDevices?.getUserMedia) throw new Error('this browser only allows it on a secure page.');
  await openSound();
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: { channelCount: { ideal: 1 }, echoCancellation: !settings.phones, noiseSuppression: settings.noise, autoGainControl: false, ...(settings.device ? { deviceId: { exact: settings.device } } : {}) },
  });
  unplugMic();
  sound.stream = stream;
  sound.source = sound.ctx.createMediaStreamSource(stream);
  sound.source.connect(sound.low);
  stream.getAudioTracks()[0].onended = () => {
    closeMic();
    toast('The microphone was unplugged or taken by another program.', true);
  };
  mixSound();
  listMics();
  requestAnimationFrame(drawVu);
}
function unplugMic() {
  sound.source?.disconnect();
  for (const t of sound.stream?.getTracks() || []) { t.onended = null; t.stop(); }
  Object.assign(sound, { stream: null, source: null });
}
function closeMic() {
  if (link.talking) setTalk(false);
  unplugMic();
  $('vu').style.width = '0';
  text('mic-note', 'The microphone is closed.');
  drawLink();
}
const replug = () => sound.stream && plugMic().catch((e) => { closeMic(); text('mic-note', explain(e)); }).finally(drawLink);

$('mic').addEventListener('click', async () => {
  if (sound.stream) return closeMic();
  $('mic').disabled = true;
  try {
    await plugMic();
    drawLink();
  } catch (e) {
    closeMic();
    text('mic-note', explain(e));
  }
});

let vuRunning = false;
function drawVu() {
  if (vuRunning) return;
  vuRunning = true;
  const frame = () => {
    if (!sound.stream) { vuRunning = false; return; }
    const db = sound.peak > 0.001 ? 20 * Math.log10(sound.peak) : -60;
    sound.peak = 0;
    sound.shown = Math.max(db, sound.shown - 1.2);
    $('vu').style.width = `${Math.max(0, Math.min(100, (sound.shown + 50) * 2))}%`;
    text('mic-note', sound.shown > -1 ? 'Too loud: lower the mic level.' : link.talking ? 'You are on air.' : 'The microphone is open but not on air. Aim for the amber part of the meter.');
    requestAnimationFrame(frame);
  };
  frame();
}

function setTalk(on) {
  if (on === link.talking || (on && (!link.open || !sound.stream))) return;
  if (on) stopPreview();
  link.talking = on;
  link.since = performance.now();
  worker.postMessage({ talk: on });
  // The voice's last 140 ms still go out after stopping, so the return comes back just after.
  setTimeout(mixSound, on ? 0 : 220);
  drawLink();
}
$('talk').addEventListener('click', () => setTalk(!link.talking));
$('talk-next').addEventListener('click', () => {
  if (!link.talking) return;
  link.talking = false;
  worker.postMessage({ talk: false, next: true });
  setTimeout(mixSound, 220);
  drawLink();
});

for (const [id, key] of [['phones', 'phones'], ['noise', 'noise']]) {
  $(id).checked = settings[key];
  $(id).addEventListener('change', () => { settings[key] = $(id).checked; keep(); mixSound(); replug(); });
}
$('mic-device').addEventListener('change', () => { settings.device = $('mic-device').value; keep(); replug(); });
$('volume').value = settings.volume;
$('volume').addEventListener('input', () => { settings.volume = Number($('volume').value); keep(); mixSound(); });
const gainLabel = () => text('gain-value', `${settings.gain > 0 ? '+' : ''}${settings.gain} dB`);
$('gain').value = settings.gain;
gainLabel();
$('gain').addEventListener('input', () => { settings.gain = Number($('gain').value); keep(); gainLabel(); mixSound(); });

document.addEventListener('visibilitychange', () => {
  if (document.hidden) return;
  sound.ctx?.resume().catch(() => {});
  keepAwake();
  poll();
});
window.addEventListener('beforeunload', (ev) => { if (link.talking) ev.preventDefault(); });

// ------------------------------------------------------------------ messages

function drawUnread() {
  text('unread', state.chat.unread);
  show('unread', state.chat.unread > 0);
}
let chatting = false;
async function pollChat() {
  if (chatting || document.hidden || !state.me) return;
  chatting = true;
  const c = state.chat;
  try {
    const r = await get(`/api/chat?after=${c.last}`);
    if (c !== state.chat || !state.me) return;
    if (r.last_id < c.last) { // RT One restarted and counts from zero again
      c.last = 0;
      $('chat').replaceChildren();
      return;
    }
    const mine = state.me.username || state.user;
    const fresh = r.messages.filter((m) => m.id > c.last);
    if (!fresh.length) return;
    $('chat').append(...fresh.map((m) => el('li', { className: m.from === mine ? 'mine' : '' }, el('span', { className: 'dim small', textContent: `${m.from}, ${m.time}` }), el('div', { textContent: m.text }))));
    c.last = r.last_id;
    const theirs = fresh.filter((m) => m.from !== mine);
    if (state.tabs.right === 'chat') $('chat').scrollTop = $('chat').scrollHeight;
    else if (!c.first && theirs.length) {
      c.unread += theirs.length;
      toast(`${theirs.at(-1).from}: ${theirs.at(-1).text.slice(0, 80)}`);
    }
    drawUnread();
  } catch { /* the on-air poll already shows that RT One is away */ } finally {
    c.first = false;
    chatting = false;
  }
}
$('chat-form').addEventListener('submit', async (ev) => {
  ev.preventDefault();
  const msg = $('chat-text').value.trim();
  if (!msg) return;
  try {
    await post('/api/chat', { text: msg });
    $('chat-text').value = '';
    pollChat();
  } catch (e) {
    toast(e.message, true);
  }
});

// ------------------------------------------------------------------ the RT One window, and newer versions

onView.desk = () => {
  // Opened the first time it is wanted, and kept, so its own sign-in lasts.
  if (!$('desk-frame').firstChild) $('desk-frame').append(el('iframe', { src: '/desk/vnc.html?path=ws&autoconnect=1&resize=scale&reconnect=1', title: 'RT One window', allow: 'clipboard-read; clipboard-write; fullscreen' }));
};

const mine = { version: '' };
async function checkVersion() {
  const v = await fetch('/version').then((r) => r.json()).catch(() => null);
  if (!v?.version) return;
  show('desk-tab', v.desk);
  mine.version ||= v.version;
  show('newer', v.version !== mine.version);
}
checkVersion();
setInterval(checkVersion, 60000);
$('reload-page').addEventListener('click', () => location.reload());
