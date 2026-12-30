(() => {
  'use strict';

  const STORAGE_KEY = 'rtlink_mobile_session_v1';
  const MIC_KEY = 'rtlink_mobile_mic_v2';
  const MAX_VISIBLE = 200;
  /** Position « tout à la fin » : RT One la ramène à la longueur de sa file. */
  const END = 1e9;

  const $ = (id) => document.getElementById(id);
  const show = (id, on) => $(id).classList.toggle('hidden', !on);
  const setText = (id, t) => {
    if ($(id).textContent !== t) $(id).textContent = t;
  };

  function readJson(key) {
    try {
      return JSON.parse(localStorage.getItem(key) || 'null');
    } catch {
      return null;
    }
  }

  const state = {
    serverUrl: '',
    authHeader: '',
    username: '',
    me: null,
    tab: 'air',
    snap: null,
    snapAt: 0,
    timers: [],
    queueKey: '',
    historyKey: '',
    kind: 'songs',
    base: { songs: [], jingles: [] },
    picked: new Map(),
    preview: { key: '', url: '', busy: false },
    chat: { last: 0, unread: 0, first: true },
  };

  // ---------------------------------------------------------------- outils

  function fmtTime(sec) {
    const s = Math.max(0, Math.floor(Number.isFinite(sec) ? sec : 0));
    const h = Math.floor(s / 3600);
    const mm = String(Math.floor((s % 3600) / 60)).padStart(2, '0');
    const ss = String(s % 60).padStart(2, '0');
    return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
  }

  const esc = (str) =>
    String(str ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);

  /** Sans accents ni majuscules : « ete » trouve « Été ». */
  const plain = (s) => String(s ?? '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();

  /** Un style reste le même quelle que soit son écriture : « POP », « pop », « Hip-Hop », « hip hop ». */
  const styleKey = (s) => plain(s).replace(/[^\p{L}\p{N}]/gu, '') || plain(s).trim();

  function normalizeUrl(raw) {
    let url = (raw || '').trim().replace(/\/+$/, '');
    if (!url) return '';
    // Une page sécurisée ne peut appeler qu'une adresse sécurisée ; RT One répond aux deux sur le même port.
    const secure = location.protocol === 'https:';
    if (!/^https?:\/\//i.test(url)) url = `${secure ? 'https' : 'http'}://${url}`;
    else if (secure) url = url.replace(/^http:/i, 'https:');
    const typed = (raw || '').trim();
    if (!/^https:/i.test(typed) && !/:\d+$/.test(url) && !/^https?:\/\/[^/]+\//i.test(url)) url += ':9420';
    return url;
  }

  let toastTimer = 0;
  function toast(msg, kind = 'ok') {
    const el = $('toast');
    el.textContent = msg;
    el.className = `toast ${kind}`;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => el.classList.add('hidden'), kind === 'err' ? 5000 : 2500);
  }

  async function call(path, options = {}) {
    let res;
    try {
      res = await fetch(`${state.serverUrl}${path}`, {
        ...options,
        headers: { Authorization: state.authHeader, ...(options.headers || {}) },
      });
    } catch {
      const err = new Error('RT One ne répond pas. Vérifiez l’adresse, le réseau, et que RT One est ouvert.');
      err.offline = true;
      throw err;
    }
    if (res.ok) return res;
    const data = await res.json().catch(() => null);
    const err = new Error((data && data.error) || `Erreur ${res.status}`);
    err.status = res.status;
    throw err;
  }
  const api = (path) => call(path).then((r) => r.json());
  const post = (path, body) =>
    call(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }).then((r) => r.json());

  // ---------------------------------------------------------------- connexion

  function showLogin(msg = '') {
    state.timers.forEach(clearInterval);
    state.timers = [];
    closeDirect();
    closeMic();
    stopPreview();
    show('main-view', false);
    show('login-view', true);
    setText('login-error', msg);
    show('login-error', Boolean(msg));
  }

  /** Droits changés au studio pendant ce temps. */
  async function refreshMe() {
    if (document.hidden || !state.me) return;
    const me = await api('/api/me').catch(() => null);
    if (!me || !state.me || JSON.stringify(me) === JSON.stringify(state.me)) return;
    state.me = me;
    show('no-live', !me.live);
    show('direct-body', Boolean(me.live));
    drawSendBar();
    if (state.snap) drawAir();
    drawDirect();
  }

  /** Le mot de passe ne reste pas dans le téléphone : RT One donne une session à la place. Un RT One plus ancien n'en a pas. */
  async function openSession() {
    try {
      const { session } = await api('/api/session');
      if (session) state.authHeader = session;
    } catch (e) {
      if (e.offline) throw e;
    }
  }

  async function enter() {
    state.me = await api('/api/me');
    await openSession();
    localStorage.setItem(STORAGE_KEY, JSON.stringify({ serverUrl: state.serverUrl, authHeader: state.authHeader, username: state.username }));
    show('login-view', false);
    show('main-view', true);
    show('no-live', !state.me.live);
    show('direct-body', Boolean(state.me.live));
    state.chat = { last: 0, unread: 0, first: true };
    $('chat-list').innerHTML = '';
    // Une reprise automatique a pu passer en même temps que le formulaire.
    state.timers.forEach(clearInterval);
    state.timers = [setInterval(poll, 1000), setInterval(drawTimers, 200), setInterval(pollChat, 3000), setInterval(refreshMe, 15000)];
    poll();
    pollChat();
    loadBase();
    switchTab(state.tab);
  }

  $('login-form').addEventListener('submit', async (ev) => {
    ev.preventDefault();
    const btn = $('login-btn');
    show('login-error', false);
    btn.disabled = true;
    btn.textContent = 'Connexion…';
    try {
      state.serverUrl = $('server-field').classList.contains('hidden') ? location.origin : normalizeUrl($('server-url').value);
      state.username = $('username').value.trim();
      state.authHeader = `User ${encodeURIComponent(state.username)}:${encodeURIComponent($('password').value)}`;
      await enter();
      $('password').value = '';
    } catch (e) {
      setText('login-error', e.message);
      show('login-error', true);
    } finally {
      btn.disabled = false;
      btn.textContent = 'Se connecter';
    }
  });

  $('logout-btn').addEventListener('click', () => {
    if (direct.talking && !confirm('Votre micro est à l’antenne. Se déconnecter quand même ?')) return;
    localStorage.removeItem(STORAGE_KEY);
    Object.assign(state, { authHeader: '', me: null, snap: null, base: { songs: [], jingles: [] }, queueKey: '', historyKey: '' });
    state.picked.clear();
    drawSendBar();
    showLogin();
  });

  // ---------------------------------------------------------------- onglets

  function switchTab(name) {
    state.tab = name;
    document.querySelectorAll('.tab-panel').forEach((p) => p.classList.toggle('active', p.id === `tab-${name}`));
    document.querySelectorAll('.nav-btn').forEach((b) => b.classList.toggle('active', b.dataset.tab === name));
    drawSendBar();
    drawDock();
    if (name === 'songs' && !state.base.songs.length) loadBase();
    if (name === 'direct') listMics();
    if (name === 'chat') {
      state.chat.unread = 0;
      drawBadge();
      $('chat-list').lastElementChild?.scrollIntoView();
    }
    // Un essai de micro oublié ne reste pas ouvert.
    if (name !== 'direct' && !direct.wanted) closeMic();
  }
  document.querySelectorAll('.nav-btn').forEach((b) => b.addEventListener('click', () => switchTab(b.dataset.tab)));

  // ---------------------------------------------------------------- à l'antenne

  let polling = false;
  async function poll() {
    if (polling || document.hidden) return;
    polling = true;
    try {
      const a = await api('/api/air');
      const live = state.snap;
      // Le direct envoie déjà les chronos, plus souvent et sans attente.
      const newer = direct.open && live ? { ...a, ...pickTimers(live) } : a;
      if (!(direct.open && live)) state.snapAt = performance.now();
      state.snap = newer;
      $('conn-logo').classList.remove('off');
      show('offline', false);
      drawAir();
    } catch (e) {
      $('conn-logo').classList.add('off');
      if (e.status === 401) showLogin('Identifiants refusés : reconnectez-vous.');
      else {
        setText('offline', e.status === 404 ? 'Cette version de RT One est trop ancienne pour l’application : mettez RT One à jour.' : e.message);
        show('offline', true);
      }
    } finally {
      polling = false;
    }
  }

  const TIMERS = ['current', 'current_pos', 'current_len', 'current_intro_left', 'current_outro_left', 'paused', 'live_talk', 'automatic', 'block', 'level'];
  const pickTimers = (s) => Object.fromEntries(TIMERS.map((k) => [k, s[k]]));

  function names(it) {
    return { title: it?.title || '—', artist: it?.artist || '' };
  }

  function drawAir() {
    const s = state.snap;
    if (!s) return;
    setText('account-label', [s.station, state.me?.username || state.username].filter(Boolean).join(' · '));
    setText('playlist-pill', s.current_playlist || '');

    const badge = $('air-badge');
    const [label, cls] = s.live_talk ? ['EN DIRECT', 'badge-live'] : s.paused ? ['PAUSE', 'badge-warn'] : [s.automatic ? 'AUTO' : 'MANUEL', 'badge-muted'];
    setText('air-badge', label);
    badge.className = `badge ${cls}`;

    const cur = s.current ? names(s.current) : { title: 'Rien à l’antenne', artist: '' };
    for (const where of ['now', 'live']) {
      setText(`${where}-artist`, cur.artist || ' ');
      setText(`${where}-title`, cur.title);
    }
    const next = (s.queue || []).find((i) => i.kind !== 'Comment');
    setText('live-next', next ? [names(next).artist, names(next).title].filter(Boolean).join(' - ') : 'File vide');

    setText('info-playlist', s.next_playlist || '—');
    setText('info-ad', s.next_ad || '—');
    setText('info-event', s.next_event || '—');
    show('block-note', Boolean(s.block));
    drawTimers();

    const queue = s.queue || [];
    setText('queue-count', `${s.queue_len ?? queue.length}`);
    const key = JSON.stringify([queue.map((i) => [i.uid, i.title, i.artist, Math.round(i.duration), introOf(i), i.time_label.slice(0, 5)]), s.queue_len, state.me?.live, s.block]);
    if (key !== state.queueKey && !armed) {
      state.queueKey = key;
      drawQueue(queue, s.queue_len ?? queue.length);
    }
    const hist = s.history || [];
    const hkey = hist.map((i) => i.time_label + i.title).join('|');
    if (hkey !== state.historyKey) {
      state.historyKey = hkey;
      $('history-list').innerHTML = hist.length ? hist.map((i) => row(i, '')).join('') : '<div class="empty-state">Rien pour l’instant.</div>';
    }
    drawDirect();
  }

  function drawTimers() {
    const s = state.snap;
    if (!s || !state.snapAt) return;
    const gone = s.paused || !s.current ? 0 : (performance.now() - state.snapAt) / 1000;
    const len = Math.max(0, s.current_len || 0);
    const pos = Math.min(len, Math.max(0, (s.current_pos || 0) + gone));
    // En direct, la voix met un peu de temps à arriver : les chronos en tiennent compte.
    const lag = direct.open ? direct.latency / 1000 : 0;
    const left = Math.max(0, len - pos - lag);
    const intro = Math.max(0, (s.current_intro_left || 0) - gone - lag);
    const outro = Math.max(0, (s.current_outro_left || 0) - gone - lag);
    const pct = len > 0 ? `${((pos / len) * 100).toFixed(1)}%` : '0%';

    setText('time-elapsed', fmtTime(pos));
    setText('time-remaining', `-${fmtTime(left)}`);
    setText('time-total', fmtTime(len));
    setText('live-remaining', `-${fmtTime(left)}`);
    $('live-remaining').classList.toggle('soon', Boolean(s.current) && len > 0 && left < 15);
    for (const w of ['now', 'live']) {
      $(`${w}-progress`).style.width = pct;
      show(`${w}-intro`, intro > 0.2);
      setText(`${w}-intro`, `Intro ${Math.ceil(intro)} s`);
      show(`${w}-outro`, outro > 0.2 && outro < 30);
      setText(`${w}-outro`, `Outro dans ${Math.ceil(outro)} s`);
    }
    if (direct.talking) {
      const since = fmtTime((performance.now() - direct.since) / 1000);
      setText('talk-time', since);
      setText('dock-talk-label', `À L’ANTENNE ${since}`);
    }
  }

  /** Intro d'un titre de la file, en secondes. Un tapis en a une aussi, mais elle ne sert qu'à sa boucle. */
  const introOf = (it) => (['Song', 'Jingle', 'File'].includes(it.kind) ? Math.round(it.intro || 0) : 0);

  function row(it, controls, intro = 0) {
    const n = names(it);
    return `<div class="row-card">
      ${it.time_label ? `<span class="row-at mono">${esc(it.time_label.slice(0, 5))}</span>` : ''}
      <div class="row-meta"><div class="row-title">${esc(n.title)}</div>${n.artist ? `<div class="row-sub">${esc(n.artist)}</div>` : ''}</div>
      <div class="row-right"><div class="row-times">${it.duration > 0 ? `<span class="row-time mono">${fmtTime(it.duration)}</span>` : ''}${intro ? `<span class="pill row-intro">Intro ${intro} s</span>` : ''}</div>${controls}</div>
    </div>`;
  }

  function drawQueue(queue, total) {
    const can = state.me?.live && !state.snap.block;
    const html = queue.map((it, i) =>
      row(
        it,
        can
          ? `${i ? `<button type="button" class="mini-btn" data-top="${it.uid}" aria-label="Passer en premier">↑</button>` : ''}
             <button type="button" class="mini-btn danger" data-del="${it.uid}" aria-label="Retirer">×</button>`
          : '',
        introOf(it)
      )
    );
    if (total > queue.length) html.push(`<div class="empty-state">… et ${total - queue.length} de plus dans RT One</div>`);
    $('queue-list').innerHTML = html.join('') || '<div class="empty-state">La file d’attente est vide.</div>';
  }

  /** Bouton « × » touché une fois : il demande confirmation pendant 3 s. */
  let armed = null;
  function disarm() {
    if (!armed) return;
    clearTimeout(armed.timer);
    armed.btn.textContent = '×';
    armed.btn.classList.remove('armed');
    armed = null;
  }

  $('queue-list').addEventListener('click', async (ev) => {
    const top = ev.target.closest('[data-top]');
    const del = ev.target.closest('[data-del]');
    if (del && armed?.btn !== del) {
      disarm();
      del.textContent = 'Retirer ?';
      del.classList.add('armed');
      armed = { btn: del, timer: setTimeout(disarm, 3000) };
      return;
    }
    disarm();
    if (!top && !del) return;
    try {
      const uid = Number(top ? top.dataset.top : del.dataset.del);
      await post('/api/queue/action', { action: top ? 'move_top' : 'remove', uid });
      toast(top ? 'Passe en premier' : 'Retiré de la file');
      setTimeout(poll, 250);
    } catch (e) {
      toast(e.message, 'err');
    }
  });

  // ---------------------------------------------------------------- chansons et jingles

  async function loadBase() {
    const btn = $('refresh-btn');
    btn.disabled = true;
    try {
      const cat = await api('/api/catalog');
      const find = (parts) => plain(parts.join(' '));
      state.base.songs = (cat.songs || []).map((s) => ({
        key: `s${s.id}`,
        audio: `${s.id}`,
        title: s.title || 'Sans titre',
        sub: [s.artist, s.genre, s.year > 0 ? s.year : ''].filter(Boolean).join(' · '),
        groups: [s.genre, s.style, s.genre3].map((x) => (x || '').trim()).filter(Boolean),
        find: find([s.artist, s.title, s.album, s.genre, s.style, s.genre3]),
        enabled: s.enabled,
        duration: s.duration,
        item: { kind: 'Song', song_id: s.id, title: s.artist ? `${s.artist} - ${s.title}` : s.title },
      }));
      state.base.jingles = (cat.jingles || []).map((j) => ({
        key: `j${j.id}`,
        audio: `j${j.id}`,
        title: j.title || 'Sans titre',
        sub: [j.family, j.group].filter(Boolean).join(' · '),
        groups: [j.group].map((x) => (x || '').trim()).filter(Boolean),
        find: find([j.title, j.family, j.group]),
        enabled: j.enabled,
        duration: j.duration,
        item: { kind: 'Jingle', title: j.title, path: j.path, marks: j.marks, fade_out: j.fade_out, volume: j.volume, note: j.group, lufs: j.lufs, peak: j.peak },
      }));
      drawGroups();
      drawBase();
    } catch (e) {
      toast(`Base : ${e.message}`, 'err');
    } finally {
      btn.disabled = false;
    }
  }

  function drawGroups() {
    const sel = $('song-style');
    const was = sel.value;
    // Une seule ligne par style, sous son écriture la plus courante.
    const spelt = new Map();
    for (const g of state.base[state.kind].flatMap((s) => s.groups)) {
      const k = styleKey(g);
      if (!spelt.has(k)) spelt.set(k, new Map());
      spelt.get(k).set(g, (spelt.get(k).get(g) || 0) + 1);
    }
    const all = [...spelt].map(([k, forms]) => {
      const name = [...forms].sort((a, b) => b[1] - a[1])[0][0];
      return [k, name[0].toUpperCase() + name.slice(1)];
    });
    all.sort((a, b) => a[1].localeCompare(b[1], 'fr'));
    sel.innerHTML =
      `<option value="">${state.kind === 'songs' ? 'Tous les styles' : 'Tous les groupes'}</option>` +
      all.map(([k, name]) => `<option value="${esc(k)}">${esc(name)}</option>`).join('');
    if (spelt.has(was)) sel.value = was;
  }

  function drawBase() {
    const words = plain($('song-search').value).split(/\s+/).filter(Boolean);
    const group = $('song-style').value;
    const list = state.base[state.kind].filter((s) => (!group || s.groups.some((g) => styleKey(g) === group)) && words.every((w) => s.find.includes(w)));
    const what = state.kind === 'songs' ? 'chanson' : 'jingle';
    setText('song-count', `${list.length} ${what}${list.length > 1 ? 's' : ''}`);
    const html = list.slice(0, MAX_VISIBLE).map(
      (s) => `<div class="row-card pick ${state.picked.has(s.key) ? 'selected' : ''} ${s.enabled ? '' : 'off'}" data-key="${s.key}" role="checkbox" tabindex="0" aria-checked="${state.picked.has(s.key)}">
        <button type="button" class="mini-btn play" data-play="${s.audio}" aria-label="Écouter">${state.preview.key === s.audio ? '■' : '▶'}</button>
        <div class="row-meta"><div class="row-title">${esc(s.title)}</div><div class="row-sub">${esc(s.sub || '—')}${s.enabled ? '' : ' · désactivé'}</div></div>
        <div class="row-right"><span class="row-time mono">${s.duration > 0 ? fmtTime(s.duration) : ''}</span><span class="tick">✓</span></div>
      </div>`
    );
    if (list.length > MAX_VISIBLE) html.push(`<div class="empty-state">Les ${MAX_VISIBLE} premiers sur ${list.length} : précisez la recherche.</div>`);
    $('songs-list').innerHTML = html.join('') || `<div class="empty-state">Aucun ${what} trouvé.</div>`.replace('Aucun chanson trouvé', 'Aucune chanson trouvée');
    drawSendBar();
  }

  function drawSendBar() {
    const n = state.picked.size;
    show('send-bar', n > 0 && state.tab === 'songs');
    setText('send-count', `${n} titre${n > 1 ? 's' : ''}`);
  }

  let typing = 0;
  $('song-search').addEventListener('input', () => {
    clearTimeout(typing);
    typing = setTimeout(drawBase, 120);
  });
  $('song-style').addEventListener('change', drawBase);
  $('refresh-btn').addEventListener('click', loadBase);
  $('clear-btn').addEventListener('click', () => {
    state.picked.clear();
    drawBase();
  });
  document.querySelectorAll('[data-kind]').forEach((b) =>
    b.addEventListener('click', () => {
      state.kind = b.dataset.kind;
      document.querySelectorAll('[data-kind]').forEach((x) => x.classList.toggle('active', x === b));
      $('song-style').value = '';
      drawGroups();
      drawBase();
    })
  );

  function pick(card) {
    const key = card.dataset.key;
    if (state.picked.has(key)) state.picked.delete(key);
    else state.picked.set(key, state.base[key[0] === 's' ? 'songs' : 'jingles'].find((s) => s.key === key).item);
    const on = state.picked.has(key);
    card.classList.toggle('selected', on);
    card.setAttribute('aria-checked', on);
    drawSendBar();
  }
  $('songs-list').addEventListener('click', (ev) => {
    const play = ev.target.closest('[data-play]');
    if (play) return void togglePreview(play.dataset.play);
    const card = ev.target.closest('[data-key]');
    if (card) pick(card);
  });
  $('songs-list').addEventListener('keydown', (ev) => {
    if ((ev.key === ' ' || ev.key === 'Enter') && ev.target.matches('[data-key]')) {
      ev.preventDefault();
      pick(ev.target);
    }
  });

  async function send(toEnd) {
    if (!state.me?.live) return toast('Votre compte n’a pas le droit de modifier la file : cochez « Prise d’antenne en direct » dans RT One.', 'err');
    const items = [...state.picked.values()];
    if (!items.length) return;
    $('send-next-btn').disabled = $('send-end-btn').disabled = true;
    try {
      await post('/api/queue/action', { action: 'insert', at: toEnd ? END : 0, items });
      state.picked.clear();
      drawBase();
      toast(`${items.length} titre${items.length > 1 ? 's' : ''} ajouté${items.length > 1 ? 's' : ''} ${toEnd ? 'en fin de file' : 'à suivre'}`);
      setTimeout(poll, 250);
    } catch (e) {
      toast(e.message, 'err');
    } finally {
      $('send-next-btn').disabled = $('send-end-btn').disabled = false;
    }
  }
  $('send-next-btn').addEventListener('click', () => send(false));
  $('send-end-btn').addEventListener('click', () => send(true));

  // Écoute dans le téléphone, jamais à l'antenne.
  const player = new Audio();
  player.addEventListener('ended', () => state.preview.url && stopPreview());
  function markPreview() {
    document.querySelectorAll('[data-play]').forEach((b) => (b.textContent = b.dataset.play === state.preview.key ? '■' : '▶'));
  }
  function stopPreview() {
    player.pause();
    if (state.preview.url) URL.revokeObjectURL(state.preview.url);
    state.preview = { key: '', url: '' };
    markPreview();
  }
  async function togglePreview(id) {
    const same = state.preview.key === id;
    stopPreview();
    if (same) return;
    if (direct.talking) return toast('Votre micro est à l’antenne : fermez-le avant d’écouter.', 'err');
    state.preview.key = id;
    markPreview();
    // Un téléphone n'accepte le son que lancé par le doigt : le lecteur est réveillé tout de suite, le fichier suit.
    player.src = 'data:audio/wav;base64,UklGRiQAAABXQVZFZm10IBAAAAABAAEAQB8AAIA+AAACABAAZGF0YQAAAAA=';
    player.play().catch(() => {});
    try {
      const blob = await (await call(`/api/audio/${id}`)).blob();
      if (state.preview.key !== id) return;
      state.preview.url = URL.createObjectURL(blob);
      player.src = state.preview.url;
      await player.play();
    } catch (e) {
      if (state.preview.key !== id) return;
      stopPreview();
      toast(e.status ? e.message : 'Ce son ne se lit pas dans ce navigateur.', 'err');
    }
  }

  // ---------------------------------------------------------------- micro

  const settings = { device: '', gain: 0, headphones: true, noise: false, agc: false, lowcut: true, back: 80, ...readJson(MIC_KEY) };
  const saveSettings = () => localStorage.setItem(MIC_KEY, JSON.stringify(settings));

  const audio = { ctx: null, stream: null, source: null, low: null, gain: null, mic: null, monitor: null, volume: null, peak: 0, shown: -60, opening: null, take: null };
  let worker = null;

  /** Le navigateur ne donne le micro qu'à une adresse sécurisée. */
  const micAllowed = () => window.isSecureContext && Boolean(navigator.mediaDevices?.getUserMedia) && 'AudioWorkletNode' in window;

  function micError(msg) {
    setText('mic-error', msg);
    show('mic-error', Boolean(msg));
    drawDock();
  }

  async function listMics() {
    const ok = micAllowed();
    show('insecure', !ok);
    show('mic-card', ok);
    show('direct-card', ok);
    if (!ok) {
      const secure = window.isSecureContext;
      const url = `${state.serverUrl.replace(/^http:/, 'https:')}/`;
      setText('insecure-text', secure ? 'Ce navigateur ne sait pas ouvrir le micro : essayez avec Chrome ou Safari, à jour.' : 'Pour utiliser le micro, ouvrez l’application par son adresse sécurisée. Au premier passage, le navigateur avertit que le certificat n’est pas reconnu : choisissez « Avancé », puis « Continuer ».');
      show('secure-link', !secure);
      $('secure-link').href = url;
      setText('secure-link', url);
      return;
    }
    const list = (await navigator.mediaDevices.enumerateDevices()).filter((d) => d.kind === 'audioinput' && d.deviceId);
    const sel = $('mic-select');
    // Avant l'autorisation, le navigateur ne donne pas les noms.
    sel.innerHTML = '<option value="">Micro par défaut</option>' + list.filter((d) => d.deviceId !== 'default').map((d, i) => `<option value="${esc(d.deviceId)}">${esc(d.label || `Micro ${i + 1}`)}</option>`).join('');
    sel.value = list.some((d) => d.deviceId === settings.device) ? settings.device : '';
  }

  async function openStream() {
    const want = {
      channelCount: { ideal: 1 },
      // Sans casque, le téléphone retire lui-même du micro ce qui sort de son haut-parleur.
      echoCancellation: !settings.headphones,
      noiseSuppression: settings.noise,
      autoGainControl: settings.agc,
    };
    const ask = (more) => navigator.mediaDevices.getUserMedia({ audio: { ...want, ...more } });
    if (!settings.device) return ask({});
    try {
      return await ask({ deviceId: { exact: settings.device } });
    } catch (e) {
      if (e.name !== 'OverconstrainedError' && e.name !== 'NotFoundError') throw e;
      toast('Le micro choisi n’est plus branché : micro par défaut utilisé.', 'err');
      return ask({});
    }
  }

  function explain(e) {
    if (e.name === 'NotAllowedError') return 'Le navigateur bloque le micro : autorisez-le dans les réglages du site, puis recommencez.';
    if (e.name === 'NotFoundError') return 'Aucun micro trouvé.';
    if (e.name === 'NotReadableError') return 'Le micro est déjà pris par une autre application (un appel, par exemple).';
    return `Micro impossible à ouvrir : ${e.message}`;
  }

  /** Relie le micro choisi au reste. Refait quand on change de micro ou de réglage. */
  async function plugMic() {
    const stream = await openStream();
    if (!audio.ctx) return stream.getTracks().forEach((t) => t.stop());
    audio.stream?.getTracks().forEach((t) => {
      t.onended = null;
      t.stop();
    });
    audio.source?.disconnect();
    audio.stream = stream;
    audio.source = audio.ctx.createMediaStreamSource(stream);
    audio.source.connect(audio.low);
    stream.getAudioTracks()[0].onended = () => {
      setTalk(false);
      closeDirect();
      closeMic();
      micError('Le micro a été débranché ou pris par une autre application.');
    };
    listMics();
  }

  function applyMic() {
    if (!audio.ctx) return;
    audio.gain.gain.value = 10 ** (settings.gain / 20);
    audio.low.frequency.value = settings.lowcut ? 90 : 10;
    // Sans casque, le retour se coupe pendant qu'on parle : sinon la musique repartirait dans le micro.
    const muted = !settings.back || (direct.talking && !settings.headphones);
    // Retour coupé dans les réglages : inutile de le décoder, et il ne compte plus dans la latence.
    worker?.postMessage({ backMuted: !settings.back });
    audio.volume.gain.setTargetAtTime(muted ? 0 : (settings.back / 100) ** 2 * 1.5, audio.ctx.currentTime, 0.015);
  }

  function openMic() {
    audio.opening ||= (async () => {
      micError('');
      if (audio.ctx) return void (await audio.ctx.resume());
      if (navigator.audioSession) navigator.audioSession.type = 'play-and-record';
      const Ctx = window.AudioContext || window.webkitAudioContext;
      let ctx = new Ctx({ latencyHint: 'interactive', sampleRate: 48000 });
      audio.ctx = ctx;
      try {
        // Lancé tout de suite, pendant que le doigt autorise encore le son.
        ctx.resume();
        const build = async () => {
          await audio.ctx.audioWorklet.addModule('./worklets.js');
          ctx = audio.ctx;
          audio.low = new BiquadFilterNode(ctx, { type: 'highpass', frequency: 90, Q: 0.7 });
          audio.gain = new GainNode(ctx);
          audio.mic = new AudioWorkletNode(ctx, 'mic-out', { numberOfOutputs: 1, outputChannelCount: [1] });
          audio.monitor = new AudioWorkletNode(ctx, 'monitor-in', { numberOfInputs: 0, outputChannelCount: [2] });
          audio.volume = new GainNode(ctx, { gain: 0 });
          audio.low.connect(audio.gain).connect(audio.mic).connect(ctx.destination); // muet, mais garde le micro actif
          audio.monitor.connect(audio.volume).connect(ctx.destination);
          audio.mic.port.onmessage = (e) => {
            if ('peak' in e.data) audio.peak = Math.max(audio.peak, e.data.peak);
            else audio.take?.push(e.data.pcm);
          };
          if (!worker) {
            worker = new Worker('./live-worker.js');
            worker.onmessage = fromWorker;
          }
          const [m, b] = [new MessageChannel(), new MessageChannel()];
          audio.mic.port.postMessage({ net: m.port1 }, [m.port1]);
          audio.monitor.port.postMessage({ net: b.port1 }, [b.port1]);
          worker.postMessage({ micPort: m.port2, backPort: b.port2 }, [m.port2, b.port2]);
        };
        await build();
        try {
          await plugMic();
        } catch (e) {
          // Firefox refuse un micro d'une autre fréquence que la sortie : la sienne est prise.
          if (e.name !== 'NotSupportedError') throw e;
          audio.stream?.getTracks().forEach((t) => t.stop());
          await audio.ctx.close();
          audio.ctx = new Ctx({ latencyHint: 'interactive' });
          await build();
          await plugMic();
        }
        applyMic();
        if (audio.ctx.state !== 'running') await audio.ctx.resume();
        hintAt = performance.now();
        setText('mic-hint', 'Parlez normalement…');
        requestAnimationFrame(drawMeter);
      } catch (e) {
        closeMic();
        micError(explain(e));
        throw e;
      }
    })().finally(() => {
      audio.opening = null;
      drawDirect();
    });
    return audio.opening;
  }

  function closeMic() {
    audio.stream?.getTracks().forEach((t) => {
      t.onended = null;
      t.stop();
    });
    audio.ctx?.close().catch(() => {});
    Object.assign(audio, { ctx: null, stream: null, source: null, take: null, peak: 0, shown: -60 });
    if (navigator.audioSession) navigator.audioSession.type = 'auto';
    drawVu(-60);
    drawDirect();
  }

  function drawVu(db) {
    const pct = Math.max(0, Math.min(100, ((db + 50) / 50) * 100));
    for (const id of ['vu-mask', 'vu-live-mask', 'vu-dock-mask']) $(id).style.width = `${100 - pct}%`;
    setText('vu-db', db <= -59 ? '-∞ dB' : `${db.toFixed(0)} dB`);
  }

  let hintAt = 0;
  let loudest = -60;
  function drawMeter(now) {
    if (!audio.ctx) return;
    const db = audio.peak > 0.001 ? 20 * Math.log10(audio.peak) : -60;
    audio.peak = 0;
    // Monte aussitôt, redescend doucement.
    audio.shown = Math.max(db, audio.shown - 1.2);
    drawVu(audio.shown);
    loudest = Math.max(loudest, db);
    if (now - hintAt > 2500) {
      hintAt = now;
      setText('mic-hint', loudest <= -59 ? 'Aucun son : ce micro est peut-être coupé.' : loudest > -1 ? 'Trop fort : baissez le niveau.' : loudest < -26 ? 'Parlez : l’aiguille doit monter vers -12 dB.' : 'Bon niveau.');
      loudest = -60;
    }
    requestAnimationFrame(drawMeter);
  }

  $('mic-test-btn').addEventListener('click', () => {
    if (audio.ctx) closeMic();
    else openMic().catch(() => {});
  });

  // Cinq secondes enregistrées avec les réglages en cours, puis rejouées : ce qu'on entend est ce qui partirait.
  $('mic-take-btn').addEventListener('click', async () => {
    if (audio.take || direct.talking) return;
    try {
      await openMic();
    } catch {
      return;
    }
    audio.take = [];
    audio.mic.port.postMessage({ keep: true });
    for (let s = 5; s > 0 && audio.take; s--) {
      setText('mic-take-btn', `Parlez… ${s}`);
      await new Promise((r) => setTimeout(r, 1000));
    }
    const parts = audio.take;
    if (audio.ctx) audio.mic.port.postMessage({ keep: false });
    if (parts && audio.ctx) {
      const n = parts.reduce((a, p) => a + p.length, 0);
      if (n) {
        const buf = audio.ctx.createBuffer(1, n, 48000);
        const out = buf.getChannelData(0);
        let at = 0;
        for (const p of parts) for (const x of p) out[at++] = x / 32768;
        const src = new AudioBufferSourceNode(audio.ctx, { buffer: buf });
        src.connect(audio.ctx.destination);
        setText('mic-take-btn', 'Vous vous écoutez…');
        audio.replay = src;
        src.start();
        await new Promise((r) => {
          src.onended = r;
          setTimeout(r, 7000);
        });
        audio.replay = null;
      }
    }
    audio.take = null;
    setText('mic-take-btn', 'Essai de 5 s');
  });

  $('mic-select').addEventListener('change', () => {
    settings.device = $('mic-select').value;
    replug();
  });
  function replug() {
    saveSettings();
    if (audio.ctx) plugMic().catch((e) => micError(explain(e)));
  }
  for (const [id, key] of [['opt-headphones', 'headphones'], ['opt-noise', 'noise'], ['opt-agc', 'agc']]) {
    $(id).checked = settings[key];
    $(id).addEventListener('change', () => {
      settings[key] = $(id).checked;
      replug();
      applyMic();
    });
  }
  $('opt-lowcut').checked = settings.lowcut;
  $('opt-lowcut').addEventListener('change', () => {
    settings.lowcut = $('opt-lowcut').checked;
    saveSettings();
    applyMic();
  });
  const slider = (id, key, text) => {
    const draw = () => setText(`${id}-val`, text(settings[key]));
    $(id).value = settings[key];
    draw();
    $(id).addEventListener('input', () => {
      settings[key] = Number($(id).value);
      draw();
      saveSettings();
      applyMic();
    });
  };
  slider('mic-gain', 'gain', (v) => `${v > 0 ? '+' : ''}${v} dB`);
  slider('back-volume', 'back', (v) => (v ? `${v} %` : 'coupé'));

  // ---------------------------------------------------------------- direct

  const direct = { wanted: false, open: false, talking: false, since: 0, latency: 0, retry: 0, note: null, lock: null, light: false };

  const wsUrl = () => `${state.serverUrl.replace(/^http/, 'ws')}/api/live/web`;

  function linkUp() {
    worker.postMessage({ open: { url: wsUrl(), auth: state.authHeader } });
  }

  async function openDirect() {
    directError('');
    stopPreview();
    direct.wanted = true;
    drawDirect();
    try {
      await openMic();
    } catch {
      direct.wanted = false;
      drawDirect();
      return;
    }
    if (!direct.wanted) return;
    linkUp();
    keepAwake();
  }

  function closeDirect() {
    if (direct.talking) setTalk(false);
    clearTimeout(direct.retry);
    direct.wanted = direct.open = false;
    direct.latency = 0;
    worker?.postMessage({ close: true });
    direct.lock?.release().catch(() => {});
    direct.lock = null;
    drawDirect();
  }

  function directError(msg) {
    setText('direct-error', msg);
    show('direct-error', Boolean(msg));
    drawDock();
  }

  /** L'écran reste allumé : verrouillé, le téléphone couperait le micro. */
  async function keepAwake() {
    if (!direct.wanted || document.hidden) return;
    try {
      direct.lock = await navigator.wakeLock?.request('screen');
    } catch {
      direct.lock = null;
    }
  }

  function fromWorker({ data: m }) {
    if (m.open) {
      Object.assign(direct, { open: true, note: null, light: false, wait: 0 });
      directError('');
      applyMic();
    }
    if (m.refused) {
      // Refusé par RT One : inutile d'insister.
      closeDirect();
      closeMic();
      directError(m.error || 'RT One a refusé le direct.');
      if (m.refused === 401) showLogin('Identifiants refusés : reconnectez-vous.');
    }
    if (m.closed && direct.wanted) {
      const was = direct.talking;
      Object.assign(direct, { open: false, talking: false, latency: 0 });
      applyMic();
      directError(was ? 'Liaison perdue : votre micro n’est plus à l’antenne. Nouvel essai…' : 'Liaison perdue. Nouvel essai…');
      if (was) navigator.vibrate?.([200, 100, 200]);
      clearTimeout(direct.retry);
      // De plus en plus espacé : un téléphone hors réseau ne vide pas sa batterie.
      direct.wait = Math.min((direct.wait || 750) * 2, 20000);
      direct.retry = setTimeout(() => direct.wanted && linkUp(), direct.wait);
    }
    if (m.status && direct.open) {
      const q = state.snap || {};
      state.snap = { ...q, ...m.status, queue: q.queue || [], history: q.history || [] };
      state.snapAt = performance.now();
      drawAir();
      return;
    }
    if (m.queue) {
      if (direct.note !== null && m.noteNo !== direct.note && m.note) toast(m.note, 'err');
      direct.note = m.noteNo;
      poll();
    }
    if ('latency' in m) direct.latency = m.latency;
    if (m.light) direct.light = true;
    drawDirect();
  }

  function setTalk(on, next = false) {
    if (on && !direct.open) return;
    if (on === direct.talking) return;
    if (on) {
      stopPreview();
      // Un essai en cours ne doit pas être rejoué en plein direct.
      audio.take = null;
      audio.replay?.stop();
    }
    direct.talking = on;
    direct.since = performance.now();
    worker.postMessage({ talk: on, next });
    navigator.vibrate?.(on ? 40 : 20);
    clearTimeout(direct.back);
    // Le micro reste ouvert 140 ms pour la fin du dernier mot : le haut-parleur ne revient qu'après.
    if (on) applyMic();
    else direct.back = setTimeout(applyMic, 220);
    drawDirect();
  }

  function drawDirect() {
    const s = state.snap;
    const { wanted, open, talking } = direct;
    show('open-direct', !wanted);
    show('live-panel', wanted);
    show('mic-settings', !talking);
    document.body.classList.toggle('on-air', talking);
    setText('mic-test-btn', audio.ctx ? 'Arrêter l’essai' : 'Tester le micro');
    show('mic-test-btn', !wanted);
    show('mic-hint', Boolean(audio.ctx));
    $('mic-take-btn').disabled = talking;

    const talk = $('talk-btn');
    talk.disabled = !open;
    talk.classList.toggle('on', talking);
    talk.setAttribute('aria-pressed', talking);
    setText('talk-label', !open ? 'Connexion…' : talking ? 'À L’ANTENNE' : 'PARLER');
    setText('talk-time', talking ? fmtTime((performance.now() - direct.since) / 1000) : open ? 'Micro fermé' : '');
    // RT One confirme que la voix passe : sinon, mieux vaut le savoir.
    const deaf = talking && s && !s.live_talk && performance.now() - direct.since > 2000;
    show('talk-warn', Boolean(deaf));
    for (const id of ['next-btn', 'stop-next-btn', 'dock-next', 'dock-stop-next']) $(id).disabled = !open || nextBusy;
    $('auto-btn').disabled = $('pause-btn').disabled = !open;
    $('auto-btn').classList.toggle('active', Boolean(s?.automatic));
    $('pause-btn').classList.toggle('active', Boolean(s?.paused));
    setText('latency', open ? `${direct.latency ? `Retard ${Math.round(direct.latency)} ms` : 'Connecté'}${direct.light ? ' · liaison lente, son allégé' : ''}` : 'Connexion…');
    $('latency').classList.toggle('bad', direct.latency > 500);
    show('nav-live', talking);
    const other = !wanted && s?.live_user && s.live_user !== state.me?.username;
    setText('taken', other ? `${s.live_user} est déjà en direct.` : '');
    show('taken', Boolean(other));
    drawDock();
  }

  /** Les boutons du direct, au bas de l'onglet Antenne. */
  function drawDock() {
    const { wanted, open, talking } = direct;
    const on = Boolean(state.me?.live) && state.tab === 'air';
    show('dock', on);
    document.body.classList.toggle('docked', on);
    show('dock-open', !wanted);
    show('dock-live', wanted);
    const talk = $('dock-talk');
    talk.disabled = !open;
    talk.classList.toggle('on', talking);
    talk.setAttribute('aria-pressed', talking);
    setText('dock-talk-label', !open ? 'Connexion…' : talking ? `À L’ANTENNE ${fmtTime((performance.now() - direct.since) / 1000)}` : 'PARLER');
    // Le même avertissement que dans l'onglet Direct, le plus urgent d'abord.
    const note = ['talk-warn', 'direct-error', 'mic-error', 'taken'].map($).find((e) => !e.classList.contains('hidden'));
    setText('dock-note', note?.textContent || '');
    show('dock-note', Boolean(note));
  }

  $('open-direct-btn').addEventListener('click', openDirect);
  $('dock-open').addEventListener('click', () => {
    // Micro impossible à cette adresse : l'onglet Direct explique quoi faire.
    if (micAllowed()) openDirect();
    else switchTab('direct');
  });
  $('close-direct-btn').addEventListener('click', () => {
    if (direct.talking && !confirm('Votre micro est à l’antenne. Déconnecter le direct ?')) return;
    closeDirect();
    closeMic();
  });
  /** Un double appui ne saute pas deux titres. */
  let nextBusy = false;
  function goNext(stop) {
    if (nextBusy || !direct.open) return;
    nextBusy = true;
    setTimeout(() => {
      nextBusy = false;
      drawDirect();
    }, 1000);
    if (stop && direct.talking) setTalk(false, true);
    else worker.postMessage(stop ? { talk: false, next: true } : { next: true });
    drawDirect();
  }
  for (const id of ['talk-btn', 'dock-talk']) $(id).addEventListener('click', () => setTalk(!direct.talking));
  for (const id of ['stop-next-btn', 'dock-stop-next']) $(id).addEventListener('click', () => goNext(true));
  for (const id of ['next-btn', 'dock-next']) $(id).addEventListener('click', () => goNext(false));
  $('auto-btn').addEventListener('click', () => worker.postMessage({ control: { what: 'auto', on: !state.snap?.automatic } }));
  $('pause-btn').addEventListener('click', () => {
    const on = !state.snap?.paused;
    if (on && !confirm('Mettre l’antenne en pause ? La musique s’arrête pour tous les auditeurs.')) return;
    worker.postMessage({ control: { what: 'pause', on } });
  });

  document.addEventListener('visibilitychange', () => {
    if (document.hidden) return;
    audio.ctx?.resume().catch(() => {});
    keepAwake();
    if (state.me) poll();
    refreshMe();
  });
  window.addEventListener('beforeunload', (ev) => {
    if (direct.talking) ev.preventDefault();
  });

  // ---------------------------------------------------------------- messages

  async function pollChat() {
    if (document.hidden) return;
    try {
      const r = await api(`/api/chat?after=${state.chat.last}`);
      // RT One redémarré : ses numéros repartent de zéro.
      if (r.last_id < state.chat.last) {
        state.chat.last = 0;
        $('chat-list').innerHTML = '';
        return;
      }
      if (!r.messages.length || !state.me) return;
      const mine = state.me.username;
      const box = $('chat-list');
      const fresh = r.messages.filter((m) => m.id > state.chat.last);
      box.insertAdjacentHTML(
        'beforeend',
        fresh.map((m) => `<div class="msg ${m.from === mine ? 'mine' : ''}"><div class="msg-who">${esc(m.from)} · ${esc(m.time)}</div><div>${esc(m.text)}</div></div>`).join('')
      );
      state.chat.last = r.last_id;
      const theirs = fresh.filter((m) => m.from !== mine);
      if (state.tab === 'chat') box.lastElementChild?.scrollIntoView();
      else if (!state.chat.first && theirs.length) {
        state.chat.unread += theirs.length;
        const m = theirs[theirs.length - 1];
        toast(`${m.from} : ${m.text.slice(0, 80)}`);
      }
      drawBadge();
    } catch {
      /* La panne se voit déjà sur l'onglet Antenne. */
    } finally {
      state.chat.first = false;
    }
  }
  function drawBadge() {
    setText('chat-badge', `${state.chat.unread}`);
    show('chat-badge', state.chat.unread > 0);
  }
  $('chat-form').addEventListener('submit', async (ev) => {
    ev.preventDefault();
    const text = $('chat-text').value.trim();
    if (!text) return;
    try {
      await post('/api/chat', { text });
      $('chat-text').value = '';
      pollChat();
    } catch (e) {
      toast(e.message, 'err');
    }
  });

  // ---------------------------------------------------------------- départ

  if ('serviceWorker' in navigator) navigator.serviceWorker.register('./sw.js').catch(() => {});

  (async () => {
    // Servie par RT One : l'adresse est déjà la bonne.
    const home = await fetch('/api/ping').then((r) => r.json()).then((p) => p.app === 'RT One').catch(() => false);
    show('server-field', !home);
    $('server-url').required = !home;
    const saved = readJson(STORAGE_KEY);
    if (saved?.username) $('username').value = saved.username;
    if (saved?.serverUrl) $('server-url').value = saved.serverUrl;
    if (!/^(User|Session) /.test(saved?.authHeader || '')) return showLogin();
    state.serverUrl = home ? location.origin : saved.serverUrl;
    state.authHeader = saved.authHeader;
    state.username = saved.username || '';
    const resume = async () => {
      // Il a commencé à taper : on le laisse faire.
      if ($('password').value || state.me) return;
      try {
        await enter();
      } catch (e) {
        showLogin(e.offline ? `${e.message} Nouvel essai…` : e.message);
        if (e.offline) setTimeout(resume, 4000);
      }
    };
    resume();
  })();
})();
