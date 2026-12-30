'use strict';
// Songs: the library table, details and cue points, uploads, export.

const maySongs = (what) => Boolean(state.me?.is_admin || state.me?.songs?.[what]);
const songs = { sort: 'artist', down: false, sheet: null, url: '', uploading: false };
const COLUMNS = [['title', 'Title'], ['artist', 'Artist'], ['album', 'Album'], ['category', 'Category'], ['genre', 'Style'], ['year', 'Year'], ['rating', 'Rating'], ['duration', 'Length'], ['last_play', 'Last played']];

$('so-table').tHead.rows[0].append(el('th'), ...COLUMNS.map(([k, label]) => el('th', {}, el('button', { className: 'quiet', textContent: label, 'data-sort': k, onclick: () => {
  songs.down = songs.sort === k ? !songs.down : false;
  songs.sort = k;
  drawSongs();
} }))), el('th'));

const fill = (id, first, list, value = $(id).value) => {
  $(id).replaceChildren(...(first === null ? [] : [el('option', { value: '', textContent: first })]), ...list.map((x) => el('option', { value: x, textContent: named(x) })));
  $(id).value = list.includes(value) ? value : first === null ? list[0] || '' : '';
};

function drawSongs() {
  const all = state.cat?.songs || [];
  const words = plain($('so-search').value).split(/\s+/).filter(Boolean);
  const [category, style] = [$('so-category').value, $('so-style').value];
  const list = all.filter((s) => (!category || s.category === category) && (!style || [s.genre, s.style, s.genre3].includes(style))
    && words.every((w) => plain([s.title, s.artist, s.album, s.genre, s.style, s.genre3, s.comment].join(' ')).includes(w)));
  const k = songs.sort;
  list.sort((a, b) => (typeof a[k] === 'number' ? a[k] - b[k] : String(a[k] ?? '').localeCompare(String(b[k] ?? ''))) * (songs.down ? -1 : 1));
  for (const b of $('so-table').querySelectorAll('[data-sort]')) b.closest('th').setAttribute('aria-sort', b.dataset.sort === k ? (songs.down ? 'descending' : 'ascending') : 'none');
  text('so-count', `${list.length} ${list.length === 1 ? 'song' : 'songs'}${list.length > 300 ? ', showing the first 300. Search to narrow it down' : ''}`);
  $('so-table').tBodies[0].replaceChildren(...list.slice(0, 300).map((s) => {
    const cell = (k2) => (k2 === 'duration' ? clock(s.duration) : k2 === 'last_play' ? (s.last_play ? new Date(s.last_play * 1000).toLocaleDateString('en-GB') : 'Never') : k2 === 'year' ? s.year || '' : k2 === 'category' || k2 === 'genre' ? named(s[k2]) : s[k2]);
    const row = el('tr', {}, el('td', {}, previewButton({ audio: `${s.id}`, title: s.title })), ...COLUMNS.map(([c]) => el('td', { textContent: cell(c), className: ['year', 'rating', 'duration', 'last_play'].includes(c) ? 'num' : '' })),
      el('td', {}, el('button', { textContent: maySongs('edit') ? 'Edit' : 'Details', 'aria-label': `Details of ${s.title}`, onclick: () => openSheet(s.id) })));
    if (!s.enabled) { row.className = 'off'; row.title = 'Disabled'; }
    return row;
  }));
  show('so-upload', maySongs('add'));
}
let songTyping = 0;
$('so-search').addEventListener('input', () => { clearTimeout(songTyping); songTyping = setTimeout(drawSongs, 150); });
$('so-category').addEventListener('change', drawSongs);
$('so-style').addEventListener('change', drawSongs);

$('so-export').addEventListener('click', async () => {
  try {
    const { text: csv } = await get('/api/library/csv');
    const url = URL.createObjectURL(new Blob([csv], { type: 'text/csv' }));
    el('a', { href: url, download: `songs-${new Date().toISOString().slice(0, 10)}.csv` }).click();
    setTimeout(() => URL.revokeObjectURL(url), 10000);
  } catch (e) {
    toast(e.message, true);
  }
});

// ------------------------------------------------------------------ details

const FIELDS = [['title', 'Title', 'text'], ['artist', 'Artist', 'text'], ['album', 'Album', 'text'], ['category', 'Category', 'categories'], ['genre', 'Style', 'genres'], ['style', 'Second style', 'genres'], ['genre3', 'Third style', 'genres'],
  ['language', 'Language', 'languages'], ['year', 'Year', 'number', 0, 2100], ['rating', 'Rating, 1 to 10', 'number', 1, 10], ['active_from', 'Plays from', 'date'], ['expiration', 'Plays until', 'date'], ['comment', 'Notes', 'text'],
  ['enabled', 'Can be played', 'checkbox'], ['hitlist', 'Hit', 'checkbox']];
const CUES = [['start', 'Start'], ['intro', 'Intro ends'], ['refrain_in', 'Hook starts'], ['refrain_out', 'Hook ends'], ['outro', 'Outro starts'], ['end', 'End']];

async function openSheet(id) {
  let s;
  try { s = await get(`/api/songs/${id}`); } catch (e) { return toast(e.message, true); }
  songs.sheet = s;
  const ro = !maySongs('edit');
  text('sheet-head', s.title || 'Song details');
  show('sheet-error', false);
  $('sheet-fields').replaceChildren(...FIELDS.map(([k, label, type, min, max]) => {
    let input;
    if (Array.isArray(state.cat[type])) {
      const list = [...new Set([...(type === 'genres' ? [''] : []), ...state.cat[type], s[k]])].filter((x) => x || type === 'genres');
      input = el('select', { onchange: () => { s[k] = input.value; } }, ...list.map((x) => el('option', { value: x, textContent: named(x) || 'None' })));
      input.value = s[k];
    } else if (type === 'checkbox') return checkbox(label, s[k], (on) => { s[k] = on; });
    else {
      input = el('input', { type, value: type === 'number' && !s[k] ? '' : s[k], oninput: () => { s[k] = type === 'number' ? Number(input.value) || 0 : input.value; } });
      if (type === 'number') Object.assign(input, { min, max });
    }
    return el('label', {}, label, input);
  }));
  $('sheet-cues').replaceChildren(...CUES.map(([k, label]) => {
    const input = el('input', { type: 'number', step: '0.01', min: 0, max: Math.ceil(s.duration || 36000), value: s.marks[k] || '', placeholder: 'Not set', oninput: () => { s.marks[k] = Number(input.value) || 0; } });
    return el('label', {}, label, el('span', { className: 'pair' }, input, el('button', { type: 'button', textContent: 'Set here', 'aria-label': `Set ${label.toLowerCase()} here`, onclick: () => {
      s.marks[k] = Math.round($('sheet-audio').currentTime * 100) / 100;
      input.value = s.marks[k];
    } })));
  }));
  const ticks = (box, names, list) => $(box).replaceChildren($(box).firstElementChild, ...names.map((n, i) => checkbox(n, list[i], (on) => { list[i] = on; })));
  ticks('sheet-days', DAYS, s.days);
  ticks('sheet-hours', Array.from({ length: 24 }, (_, i) => `${i}h`), s.hours);
  for (const n of $('sheet-form').querySelectorAll('input, select, .pair button')) n.disabled = ro;
  show('sheet-save', !ro);
  show('sheet-delete', maySongs('delete'));
  $('sheet').showModal();
  stopPreview();
  text('sheet-audio-note', 'Loading the audio.');
  show('sheet-audio', false);
  try {
    const blob = await (await call(`/api/audio/${id}`)).blob();
    if (songs.sheet !== s) return;
    songs.url = URL.createObjectURL(blob);
    $('sheet-audio').src = songs.url;
    show('sheet-audio', true);
    text('sheet-audio-note', 'Plays in this browser only, never on air.');
  } catch (e) {
    if (songs.sheet === s) text('sheet-audio-note', e.message);
  }
}
$('sheet').addEventListener('close', () => {
  $('sheet-audio').pause();
  $('sheet-audio').removeAttribute('src');
  if (songs.url) URL.revokeObjectURL(songs.url);
  Object.assign(songs, { sheet: null, url: '' });
});
$('sheet-form').addEventListener('keydown', (ev) => { if (ev.key === 'Enter' && ev.target.tagName === 'INPUT') { ev.preventDefault(); $('sheet-save').click(); } });

function cueProblem(m) {
  if (m.end && m.end <= m.start) return 'The end must come after the start.';
  if (m.intro && m.intro < m.start) return 'The intro must end after the start.';
  if (m.outro && m.end && m.outro > m.end) return 'The outro must start before the end.';
  if (m.refrain_out && m.refrain_out <= m.refrain_in) return 'The hook must end after it starts.';
  return '';
}
$('sheet-save').addEventListener('click', async () => {
  const s = songs.sheet;
  const problem = !s.title.trim() ? 'Give the song a title.' : cueProblem(s.marks);
  text('sheet-error', problem);
  show('sheet-error', Boolean(problem));
  if (problem) return;
  $('sheet-save').disabled = true;
  try {
    // Cue points set by hand are no longer recalculated by RT One.
    await post(`/api/songs/${s.id}`, { sheet: s });
    $('sheet').close();
    toast(`${s.title}: saved`);
    setTimeout(loadLibrary, 1200);
  } catch (e) {
    text('sheet-error', e.message);
    show('sheet-error', true);
  } finally {
    $('sheet-save').disabled = false;
  }
});
$('sheet-delete').addEventListener('click', async () => {
  const s = songs.sheet;
  if (!(await ask(`Remove ${s.title} from RT One's library?`, 'Delete'))) return;
  try {
    await post('/api/library/delete', { ids: [s.id] });
    $('sheet').close();
    toast(`${s.title}: removed from the library`);
    setTimeout(loadLibrary, 1200);
  } catch (e) {
    toast(e.message, true);
  }
});

// ------------------------------------------------------------------ uploads

$('so-upload').addEventListener('click', () => {
  fill('up-category', null, state.cat?.categories || []);
  fill('up-style', "Keep the file's own", state.cat?.genres || []);
  if (!songs.uploading) { $('up-files').value = ''; $('up-list').replaceChildren(); }
  $('upload').showModal();
});
$('up-files').addEventListener('change', () => {
  const have = new Set((state.cat?.songs || []).map((s) => plain(s.path.split(/[\\/]/).pop())));
  $('up-list').replaceChildren(...[...$('up-files').files].map((f) => el('li', {}, el('div', { className: 'name' }, el('span', { textContent: f.name })), el('span', { className: 'dim small', textContent: have.has(plain(f.name)) ? 'Already in the library: will be skipped' : `${(f.size / 1048576).toFixed(1)} MB` }))));
});
$('up-go').addEventListener('click', async () => {
  const files = [...$('up-files').files];
  if (!files.length) return toast('Choose some files first.', true);
  songs.uploading = true;
  $('up-go').disabled = $('up-files').disabled = true;
  const [category, style] = [$('up-category').value, $('up-style').value];
  const have = new Set((state.cat?.songs || []).map((s) => plain(s.path.split(/[\\/]/).pop())));
  let good = 0;
  for (const [i, f] of files.entries()) {
    const row = $('up-list').children[i];
    const say = (msg) => { row.lastElementChild.textContent = msg; row.scrollIntoView({ block: 'nearest' }); };
    if (have.has(plain(f.name))) { say('Skipped: already in the library'); continue; }
    say('Uploading');
    try {
      const s = await call(`/api/library/add?name=${encodeURIComponent(f.name)}`, { method: 'POST', headers: { 'Content-Type': 'application/octet-stream' }, body: f }).then((r) => r.json());
      // Without tags, "Artist - Title.wav" still says who it is.
      const [artist, ...rest] = s.title.split(' - ');
      if (!s.artist && rest.length) Object.assign(s, { artist: artist.trim(), title: rest.join(' - ').trim() });
      Object.assign(s, { category }, style ? { genre: style } : {});
      if (maySongs('edit')) await saveNew(s);
      good++;
      say('Done');
    } catch (e) {
      say(e.message);
      if (e.offline || e.status === 401) break;
    }
  }
  songs.uploading = false;
  $('up-go').disabled = $('up-files').disabled = false;
  toast(`${good} of ${files.length} ${files.length === 1 ? 'song' : 'songs'} uploaded`, !good);
  setTimeout(loadLibrary, 1200);
});
/** A song that has just arrived takes RT One a moment to file. */
async function saveNew(s) {
  for (let go = 0; ; go++) {
    try { return await post(`/api/songs/${s.id}`, { sheet: s }); } catch (e) {
      if (go >= 4 || e.offline) throw e;
      await new Promise((r) => setTimeout(r, 700));
    }
  }
}
window.addEventListener('beforeunload', (ev) => { if (songs.uploading) ev.preventDefault(); });

onCatalogue.push((cat) => {
  fill('so-category', 'All categories', cat.categories || []);
  fill('so-style', 'All styles', cat.genres || []);
  if (state.tabs.view === 'songs') drawSongs();
});
onView.songs = drawSongs;
