'use strict';
// Playlists: list, editor and what can be added.

const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const FLAGS = {
  scheduled: ['Active', 'Unticked, it no longer starts by itself at its time.'],
  nonstop: ['Loop', 'Starts again from the top when it ends.'],
  stop_current: ['Cut what is on air', 'Stops the current item as soon as this playlist starts.'],
  no_cut: ["Don't let others interrupt it", "Another scheduled playlist can't replace it before it ends."],
  append_previous: ['Wait for the previous playlist', 'Starts after the active playlist instead of replacing it.'],
  shuffle: ['Shuffle', 'Mixes the order each time it is loaded.'],
  cancel_if_missing: ['Skip if a file is missing', "Doesn't start if an audio file can't be found."],
  hide_title: ['Hide its name on air', "Doesn't publish this playlist's name with the stream."],
  ignore_distance: ['Ignore separation rules', 'No delay between the same artist, album or title.'],
};
const NO_MARKS = { start: 0, intro: 0, refrain_in: 0, refrain_out: 0, outro: 0, end: 0, fade_in: 0 };

const pl = { cur: null, clean: '', readonly: false, at: -1, keep: 0, busy: false, dragging: -1 };
const plDirty = () => Boolean(pl.cur) && !pl.readonly && JSON.stringify(pl.cur) !== pl.clean;
const mayLists = (what) => Boolean(state.me?.is_admin || state.me?.playlists?.[what]);
const mayTouch = (id) => !state.me?.only?.length || state.me.only.includes(id);
const lengthOf = (it) => Math.max(0, (it.marks?.end || 0) - (it.marks?.start || 0));

function checkbox(label, checked, onchange, title = '') {
  return el('label', { className: 'check', title }, el('input', { type: 'checkbox', checked, onchange: (ev) => onchange(ev.target.checked) }), label);
}

// ------------------------------------------------------------------ the list

function drawLists() {
  const kind = $('pl-kind').value;
  const list = (state.cat?.playlists || []).filter((p) => p.kind === kind);
  $('pl-new').disabled = !mayLists('add');
  $('pl-list').replaceChildren(...(list.length ? list.map((p) => {
    const days = p.days.every(Boolean) ? 'Every day' : DAYS.filter((_, i) => p.days[i]).join(', ') || 'No day';
    const b = el('button', { className: 'pick', onclick: () => openPlaylist(p.id) },
      el('span', { textContent: p.title || 'Untitled' }),
      el('span', { className: 'dim small', textContent: [kind === 'scheduled' ? `${hms(p.start_minute * 60 + p.start_second).slice(0, 5)}, ${days}` : '', `${p.item_count} items, ${clock(p.duration)}`, p.locked_by && p.locked_by !== state.me?.username ? `open by ${p.locked_by}` : ''].filter(Boolean).join(' · ') }));
    b.setAttribute('aria-current', pl.cur?.id === p.id);
    return el('li', {}, b);
  }) : [empty({ scheduled: 'No scheduled playlists yet.', template: 'No templates yet.', archived: 'Nothing archived.', trashed: 'The bin is empty.' }[kind])]));
}
$('pl-kind').addEventListener('change', drawLists);

// ------------------------------------------------------------------ opening and closing

/** Asks before unsaved work is lost. True when it is fine to go on. */
async function leavePlaylist() {
  if (plDirty() && !(await ask(`Leave ${pl.cur.title || 'this playlist'} without saving? Your changes will be lost.`, 'Leave'))) return false;
  closePlaylist();
  return true;
}

const reserve = (what, id, extra = {}) => call(`/api/playlists/${what}`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ id, user: state.me?.username || state.user }), ...extra });

function closePlaylist() {
  clearInterval(pl.keep);
  if (pl.cur?.id && !pl.readonly) reserve('unlock', pl.cur.id, { keepalive: true }).catch(() => {});
  Object.assign(pl, { cur: null, clean: '', readonly: false, at: -1 });
  drawEditor();
  drawLists();
}

async function openPlaylist(id) {
  if (pl.busy || pl.cur?.id === id || !(await leavePlaylist())) return;
  pl.busy = true;
  try {
    let note = !mayLists('edit') || !mayTouch(id) ? 'Your account can view this playlist but not change it.' : '';
    if (!note) {
      const me = state.me?.username || state.user;
      const r = await reserve('lock', id).then((x) => x.json()).catch((e) => ({ error: e.message, status: e.status }));
      if (r.status === 404) throw new Error(r.error);
      if (r.error || (r.locked_by && r.locked_by !== me)) note = r.locked_by ? `${r.locked_by} has this playlist open, so you can only view it.` : r.error;
    }
    setPlaylist(await get(`/api/playlists/${id}`), note);
  } catch (e) {
    toast(e.message, true);
  } finally {
    pl.busy = false;
  }
}

function setPlaylist(p, note = '') {
  clearInterval(pl.keep);
  Object.assign(pl, { cur: p, clean: p.id ? JSON.stringify(p) : '', readonly: Boolean(note), at: p.items.length - 1 });
  if (p.id && !note) pl.keep = setInterval(() => reserve('lock', p.id).catch(() => {}), 30000);
  text('pl-note', note);
  show('pl-note', Boolean(note));
  drawEditor();
  drawLists();
}

$('pl-new').addEventListener('click', async () => {
  if (!(await leavePlaylist())) return;
  const kind = { template: 'Template', archived: 'Archived' }[$('pl-kind').value] || 'Scheduled';
  setPlaylist({ id: 0, title: '', comment: '', kind, start_minute: 0, start_second: 0, start_date: '', end_date: '', scheduled: true, days: Array(7).fill(true), items: [], template_items: [], rev: 0,
    nonstop: false, stop_current: false, no_cut: false, append_previous: false, shuffle: false, cancel_if_missing: false, hide_title: false, ignore_distance: false });
  $('pl-options').open = true;
  $('pl-title').focus();
});

// ------------------------------------------------------------------ the editor

function drawEditor() {
  const p = pl.cur;
  show('pl-none', !p);
  show('pl-edit', Boolean(p));
  $('picker').classList.toggle('faded', !p || pl.readonly);
  text('pick-where', !p ? 'Open a playlist to add to it.' : pl.readonly ? '' : 'Items are added after the selected row.');
  drawPicker();
  if (!p) return;
  const ro = pl.readonly;
  $('pl-title').value = p.title;
  $('pl-start').value = hms(p.start_minute * 60 + p.start_second);
  $('pl-from').value = p.start_date;
  $('pl-until').value = p.end_date;
  $('pl-type').value = p.kind === 'Trashed' ? 'Scheduled' : p.kind;
  $('pl-comment').value = p.comment;
  $('pl-days').replaceChildren($('pl-days').firstElementChild, ...DAYS.map((d, i) => checkbox(d, p.days[i], (on) => { p.days[i] = on; changed(); })));
  $('pl-flags').replaceChildren($('pl-flags').firstElementChild, ...Object.entries(FLAGS).map(([k, [label, title]]) => checkbox(label, p[k], (on) => { p[k] = on; changed(); }, title)));
  for (const n of $('pl-edit').querySelectorAll('.form input, .form select, #pl-title')) n.disabled = ro;
  const binned = p.kind === 'Trashed';
  $('pl-more').replaceChildren(el('option', { value: '', textContent: 'More' }),
    ...[!ro && p.id && ['revert', 'Undo my changes'], mayLists('add') && p.id && ['copy', 'Make a copy'], !ro && p.id && !binned && mayLists('delete') && ['bin', 'Move to the bin'],
      !ro && binned && ['restore', 'Restore from the bin'], !ro && binned && mayLists('delete') && ['delete', 'Delete for good'], ['close', 'Close']].filter(Boolean).map(([value, textContent]) => el('option', { value, textContent })));
  drawItems();
}

function changed() {
  const p = pl.cur;
  if (!p) return;
  const dirty = plDirty();
  $('pl-save').disabled = pl.readonly || !dirty || pl.busy || (p.id ? !mayLists('edit') : !mayLists('add'));
  text('pl-save', dirty || !p.id ? 'Save' : 'Saved');
  $('pl-fill').disabled = pl.readonly || pl.busy || !p.items.some((i) => i.rule);
  $('pl-load').disabled = !p.id || !state.me?.live || p.kind === 'Trashed';
  const days = p.days.every(Boolean) ? 'every day' : DAYS.filter((_, i) => p.days[i]).join(', ') || 'no day chosen';
  const dates = p.start_date || p.end_date ? `, ${p.start_date ? `from ${p.start_date}` : ''}${p.end_date ? ` until ${p.end_date}` : ''}` : '';
  text('pl-summary', p.kind === 'Scheduled' ? `${p.scheduled ? 'Starts' : 'Switched off: would start'} at ${hms(p.start_minute * 60 + p.start_second)}, ${days}${dates}` : p.kind === 'Trashed' ? 'In the bin' : `${p.kind}: schedule and options`);
  text('pl-total', `${p.items.length} ${p.items.length === 1 ? 'item' : 'items'}, ${clock(total(p.items.map(lengthOf)))}`);
}

const LABELS = { SequenceMarker: 'Commercials', Comment: 'Note', Template: 'Template', Command: 'Action', VoiceTrack: 'Voice', VoiceIntro: 'Voice', VoiceOutro: 'Voice', Bed: 'Bed', Overlay: 'Overlay', TimeAnnounce: 'Time', Delay: 'Silence', Stream: 'Stream', File: 'File', Jingle: 'Jingle', Spot: 'Spot' };
/** RT One names a song "file name - artist - title". */
const shownTitle = (it) => {
  const file = (it.path || '').split(/[\\/]/).pop();
  return file && it.title.startsWith(`${file} - `) ? it.title.slice(file.length + 3) : it.title || 'Untitled';
};
function ruleText(r) {
  const years = r.year_from || r.year_to ? `${r.year_from || 'up to'}${r.year_from && r.year_to ? ' to ' : ' '}${r.year_to || 'onwards'}` : '';
  return [r.styles?.map(named).join(', '), r.languages?.map(named).join(', '), years, r.rating_min > 1 || (r.rating_max || 10) < 10 ? `rated ${r.rating_min || 1} to ${r.rating_max || 10}` : '', r.hits_only && 'hits only', r.jingle_group].filter(Boolean).join(', ') || 'anything';
}

function drawItems() {
  const p = pl.cur;
  const ro = pl.readonly;
  const timed = p.kind === 'Scheduled';
  let at = p.start_minute * 60 + p.start_second;
  const rows = p.items.map((it, i) => {
    const row = el('li', { draggable: !ro, tabIndex: ro ? -1 : 0, onclick: () => { if (!ro) selectItem(i); } },
      timed ? el('span', { className: 'at num', textContent: hms(at % 86400) }) : null,
      LABELS[it.kind] ? el('span', { className: 'tag small tone', textContent: LABELS[it.kind] }) : null,
      el('div', { className: 'name' }, el('span', { textContent: shownTitle(it) }), it.rule ? el('span', { className: 'cue small', textContent: `${it.song_id || it.path ? 'Drawn from' : 'Random'}: ${ruleText(it.rule)}` }) : null),
      el('span', { className: 'dim num', textContent: lengthOf(it) ? clock(lengthOf(it)) : '' }),
      ro ? null : el('span', { className: 'act' },
        it.rule ? el('button', { textContent: 'Edit', onclick: (ev) => { ev.stopPropagation(); editRandom(i); } }) : null,
        el('button', { textContent: '↑', 'aria-label': 'Move up', disabled: !i, onclick: (ev) => { ev.stopPropagation(); moveItem(i, i - 1); } }),
        el('button', { textContent: '↓', 'aria-label': 'Move down', disabled: i === p.items.length - 1, onclick: (ev) => { ev.stopPropagation(); moveItem(i, i + 1); } }),
        el('button', { textContent: 'Remove', onclick: (ev) => { ev.stopPropagation(); p.items.splice(i, 1); untrackSlots(); if (pl.at >= i) pl.at--; drawItems(); } })));
    paint(row, KIND_TONES[it.kind] || styleTone(tones.songs.get(it.song_id)) || (it.rule ? 'list' : ''));
    row.setAttribute('aria-current', i === pl.at && !ro);
    row.addEventListener('dragstart', (ev) => { pl.dragging = i; ev.dataTransfer.effectAllowed = 'move'; ev.dataTransfer.setData('text/plain', String(i)); });
    row.addEventListener('dragover', (ev) => { if (pl.dragging >= 0) { ev.preventDefault(); row.classList.add(i > pl.dragging ? 'below' : 'above'); } });
    row.addEventListener('dragleave', () => row.classList.remove('above', 'below'));
    row.addEventListener('dragend', () => { pl.dragging = -1; });
    row.addEventListener('drop', (ev) => { ev.preventDefault(); const from = pl.dragging; pl.dragging = -1; if (from >= 0) moveItem(from, i); });
    row.addEventListener('keydown', (ev) => {
      if (ev.target !== row || ro) return;
      if (ev.key === 'Enter') selectItem(i);
      if (ev.altKey && (ev.key === 'ArrowUp' || ev.key === 'ArrowDown')) { ev.preventDefault(); moveItem(i, i + (ev.key === 'ArrowUp' ? -1 : 1), true); }
    });
    at += lengthOf(it);
    return row;
  });
  $('pl-items').replaceChildren(...(rows.length ? rows : [empty(ro ? 'This playlist is empty.' : 'Nothing here yet. Add songs from the panel beside this one.')]));
  changed();
}

function selectItem(i) {
  pl.at = i;
  [...$('pl-items').children].forEach((row, k) => row.setAttribute('aria-current', k === i));
}
/** The original slots RT One keeps no longer match once rows have moved. */
function untrackSlots() { pl.cur.template_items = []; }
function moveItem(from, to, focus = false) {
  const list = pl.cur.items;
  if (to < 0 || to >= list.length || from === to) return;
  list.splice(to, 0, ...list.splice(from, 1));
  untrackSlots();
  pl.at = to;
  drawItems();
  if (focus) $('pl-items').children[to].focus();
}
function addItem(it) {
  if (!pl.cur || pl.readonly) return;
  pl.cur.items.splice(++pl.at, 0, { uid: 0, ...it });
  untrackSlots();
  drawItems();
  $('pl-items').children[pl.at].scrollIntoView({ block: 'nearest' });
}

$('pl-title').addEventListener('input', () => { pl.cur.title = $('pl-title').value; changed(); });
$('pl-comment').addEventListener('input', () => { pl.cur.comment = $('pl-comment').value; changed(); });
$('pl-start').addEventListener('change', () => {
  const [h, m, s = 0] = $('pl-start').value.split(':').map(Number);
  if (Number.isNaN(h)) return;
  Object.assign(pl.cur, { start_minute: h * 60 + m, start_second: s });
  drawItems();
});
$('pl-from').addEventListener('change', () => { pl.cur.start_date = $('pl-from').value; changed(); });
$('pl-until').addEventListener('change', () => { pl.cur.end_date = $('pl-until').value; changed(); });
$('pl-type').addEventListener('change', () => { pl.cur.kind = $('pl-type').value; drawItems(); });

// ------------------------------------------------------------------ saving and the rest

async function savePlaylist(p = pl.cur) {
  if (pl.busy) return false;
  if (!p.title.trim()) { toast('Give the playlist a name first.', true); $('pl-title').focus(); return false; }
  pl.busy = true;
  changed();
  let saved = null;
  let clash = false;
  try {
    saved = await post('/api/playlists', p);
  } catch (e) {
    clash = e.status === 409;
    if (!clash) toast(e.message, true);
  }
  pl.busy = false;
  changed();
  if (clash) {
    if (!(await ask('This playlist was changed in RT One while you had it open. Save yours as a separate copy? Both versions are then kept.', 'Save a copy'))) return false;
    return savePlaylist(asCopy(p));
  }
  if (!saved) return false;
  toast(`${saved.title}: saved`);
  const id = saved.id;
  $('pl-kind').value = saved.kind.toLowerCase();
  setPlaylist(saved);
  reserve('lock', id).catch(() => {});
  // RT One numbers the new rows a moment later. Its version is taken if nothing was changed since.
  setTimeout(async () => {
    if (pl.cur?.id !== id || plDirty()) return;
    const fresh = await get(`/api/playlists/${id}`).catch(() => null);
    if (!fresh || pl.cur?.id !== id || plDirty()) return;
    const at = pl.at;
    setPlaylist(fresh);
    selectItem(Math.min(at, fresh.items.length - 1));
  }, 1500);
  return true;
}
const asCopy = (p) => ({ ...structuredClone(p), id: 0, rev: 0, kind: p.kind === 'Trashed' ? 'Scheduled' : p.kind, title: `${p.title} (copy)`, items: p.items.map((i) => ({ ...i, uid: 0 })), template_items: (p.template_items || []).map((i) => ({ ...i, uid: 0 })) });

$('pl-save').addEventListener('click', () => savePlaylist());

$('pl-fill').addEventListener('click', async () => {
  pl.busy = true;
  changed();
  try {
    const p = pl.cur;
    // Slots drawn before are drawn again.
    const asked = { ...p, items: p.items.map((i) => (i.rule ? { uid: i.uid, kind: i.kind, title: i.kind === 'Jingle' ? 'Random jingle' : 'Random song', marks: { ...NO_MARKS, end: i.kind === 'Jingle' ? 10 : 180 }, rule: i.rule } : i)) };
    const r = await post('/api/playlists/generate', asked);
    if (pl.cur !== p) return;
    const empties = r.items.filter((i) => i.rule && !i.song_id && !i.path).length;
    p.items = r.items;
    p.template_items = asked.items.length === r.items.length ? asked.items : [];
    toast(empties ? `${empties} ${empties === 1 ? 'slot' : 'slots'} could not be filled. No song fits, or its file is missing.` : 'Random slots filled. Save to keep them.', Boolean(empties));
    drawItems();
  } catch (e) {
    toast(e.message, true);
  } finally {
    pl.busy = false;
    changed();
  }
});

$('pl-load').addEventListener('change', async () => {
  const what = $('pl-load').value;
  $('pl-load').value = '';
  const p = pl.cur;
  if (!what || !link.open) return void (what && toast('Take control on the On air screen first.', true));
  if (plDirty()) {
    if (!(await ask('Save your changes first? RT One loads the saved version.', 'Save and load')) || !(await savePlaylist())) return;
    await new Promise((r) => setTimeout(r, 1200)); // RT One files it on its next round
  }
  const saved = pl.cur || p;
  if (what === 'replace') return replaceQueue(saved);
  control(what, { id: saved.id }, `${saved.title}: ${what === 'load' ? 'added to the end' : 'loaded to play next'}`);
});

$('pl-more').addEventListener('change', async () => {
  const what = $('pl-more').value;
  $('pl-more').value = '';
  const p = pl.cur;
  if (what === 'close') return leavePlaylist();
  if (what === 'revert') {
    const fresh = await get(`/api/playlists/${p.id}`).catch((e) => toast(e.message, true));
    return fresh && setPlaylist(fresh);
  }
  if (what === 'copy') {
    const copy = asCopy(p);
    return (await leavePlaylist()) && setPlaylist(copy);
  }
  if (what === 'restore') return savePlaylist({ ...p, kind: 'Scheduled' });
  if (what === 'bin' && (await ask(`Move ${p.title} to the bin? You can restore it from there.`, 'Move to the bin'))) return savePlaylist({ ...p, kind: 'Trashed' });
  if (what === 'delete' && (await ask(`Delete ${p.title} for good? This can't be undone.`, 'Delete'))) {
    try {
      await reserve('delete', p.id);
      pl.readonly = true; // nothing left to release
      closePlaylist();
      toast(`${p.title}: deleted`);
      setTimeout(loadLibrary, 1200);
    } catch (e) {
      toast(e.message, true);
    }
  }
});
window.addEventListener('beforeunload', (ev) => { if (plDirty()) ev.preventDefault(); });
window.addEventListener('pagehide', () => { if (pl.cur?.id && !pl.readonly) reserve('unlock', pl.cur.id, { keepalive: true }).catch(() => {}); });

// ------------------------------------------------------------------ adding

function drawPicker() {
  const kind = $('pick-kind').value;
  const words = plain($('pick-search').value).split(/\s+/).filter(Boolean);
  const source = kind === 'templates'
    ? (state.cat?.playlists || []).filter((p) => p.kind === 'template' && p.id !== pl.cur?.id).map((p) => ({ title: p.title, artist: `${p.item_count} items`, duration: p.duration, enabled: true, find: plain(p.title), item: { kind: 'Template', template_id: p.id, title: p.title } }))
    : state.base[kind] || [];
  const list = source.filter((s) => words.every((w) => s.find.includes(w)));
  const can = Boolean(pl.cur) && !pl.readonly;
  for (const id of ['pick-random', 'pick-jingle', 'pick-note', 'pick-voice']) $(id).disabled = !can;
  $('pick-list').replaceChildren(...(list.length ? list.slice(0, 100).map((s) => {
    const row = el('li', {}, s.audio ? previewButton(s) : null, nameOf(s), el('span', { className: 'dim num', textContent: s.duration > 0 ? clock(s.duration) : '' }),
      el('button', { textContent: 'Add', 'aria-label': `Add ${s.title}`, disabled: !can, onclick: () => addItem({ marks: { ...NO_MARKS, end: kind === 'songs' || kind === 'jingles' ? s.duration || 0 : 0, ...s.marks }, ...s.item }) }));
    row.classList.toggle('off', !s.enabled);
    return row;
  }) : [empty('Nothing to show.')]), ...(list.length > 100 ? [empty(`and ${list.length - 100} more: search to narrow it down`)] : []));
}
$('pick-kind').addEventListener('change', drawPicker);
$('pick-search').addEventListener('input', drawPicker);
$('pick-note').addEventListener('click', async () => {
  const note = prompt('Note to show in the playlist');
  if (note?.trim()) addItem({ kind: 'Comment', title: note.trim(), marks: { ...NO_MARKS } });
});

$('pick-voice').addEventListener('click', async () => {
  const p = pl.cur;
  const it = await recordVoice('Add to the playlist');
  if (it && pl.cur === p) addItem(it);
});

function askRandom(jingle, rule = {}, verb = 'Add') {
  text('random-head', jingle ? 'Random jingle' : 'Random song');
  text('random-ok', verb);
  show('random-song', !jingle);
  show('random-more', !jingle);
  show('random-group-row', jingle);
  const styles = new Set(rule.styles || []);
  $('random-styles').replaceChildren(...[...new Set([...(state.cat?.genres || []), ...styles])].map((g) => el('label', { className: 'check' }, el('input', { type: 'checkbox', value: g, checked: styles.has(g) }), named(g))));
  const options = (id, first, list, value) => { $(id).replaceChildren(el('option', { value: '', textContent: first }), ...list.map((x) => el('option', { value: x, textContent: named(x) }))); $(id).value = value || ''; };
  options('random-language', 'Any', state.cat?.languages || [], rule.languages?.[0]);
  options('random-group', 'Any', [...new Set((state.cat?.jingles || []).map((j) => j.group).filter(Boolean))], rule.jingle_group);
  $('random-from').value = rule.year_from || '';
  $('random-to').value = rule.year_to || '';
  $('random-low').value = rule.rating_min || 1;
  $('random-high').value = rule.rating_max || 10;
  $('random-hits').checked = Boolean(rule.hits_only);
  $('random').returnValue = 'no';
  $('random').showModal();
  return new Promise((done) => $('random').addEventListener('close', () => {
    if ($('random').returnValue !== 'yes') return done(null);
    if (jingle) return done({ ...rule, jingle_group: $('random-group').value });
    const low = Number($('random-low').value) || 1;
    const high = Number($('random-high').value) || 10;
    done({ ...rule, styles: [...$('random-styles').querySelectorAll('input:checked')].map((i) => i.value), languages: $('random-language').value ? [$('random-language').value] : [],
      year_from: Number($('random-from').value) || 0, year_to: Number($('random-to').value) || 0, rating_min: Math.min(low, high), rating_max: Math.max(low, high), hits_only: $('random-hits').checked });
  }, { once: true }));
}
const slot = (kind, rule) => ({ kind, title: kind === 'Jingle' ? 'Random jingle' : 'Random song', marks: { ...NO_MARKS, end: kind === 'Jingle' ? 10 : 180 }, rule });
for (const [id, kind] of [['pick-random', 'Song'], ['pick-jingle', 'Jingle']]) {
  $(id).addEventListener('click', async () => { const rule = await askRandom(kind === 'Jingle'); if (rule) addItem(slot(kind, rule)); });
}
async function editRandom(i) {
  const p = pl.cur;
  const it = p.items[i];
  const rule = await askRandom(it.kind === 'Jingle', it.rule, 'Change');
  if (!rule || pl.cur !== p) return;
  // Other criteria: whatever was drawn no longer counts.
  p.items[i] = { uid: it.uid, ...slot(it.kind, rule) };
  untrackSlots();
  drawItems();
}

onCatalogue.push(() => { drawLists(); drawPicker(); });
onView.playlists = () => { drawLists(); if (pl.cur) changed(); else drawEditor(); };
