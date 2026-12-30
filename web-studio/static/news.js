'use strict';
// News: links written by a model on your own network, checked, approved and aired from here.

const TICKS = ['approval', 'hold_flagged', 'voice_on', 'wikipedia', 'web_news', 'social'];
const NUMBERS = ['seconds', 'speed', 'gap', 'ahead', 'reuse_hours', 'topic_every'];
const LINES = ['feeds', 'topics'];
const STATUS = { writing: ['Writing', ''], waiting: ['Needs approval', 'amber'], ready: ['Ready', 'green'], queued: ['In the queue', 'green'], airing: ['On air', 'red'], aired: ['Aired', ''], rejected: ['Rejected', ''], removed: ['Taken out of the queue', ''], failed: ['Not written', ''] };
const news = { data: null, drawn: '', editing: null, timer: 0, loaded: false, player: new Audio(), playing: '', models: null };
const mayNews = () => Boolean(state.me?.is_admin || state.me?.news?.edit);
const mayAir = () => mayNews() && Boolean(state.me?.is_admin || state.me?.live);

async function newsCall(path, body) {
  try {
    const d = await (body ? post(path, body) : get(path));
    takeNews(d);
    return true;
  } catch (e) {
    if (e.status === 401) return signedOut('Your session has ended. Sign in again.'), false;
    toast(e.message, true);
    return false;
  }
}

let newsBusy = false;
async function pollNews() {
  if (newsBusy || document.hidden || !state.me || news.missing || state.me.reads?.news === false) return;
  newsBusy = true;
  try {
    takeNews(await get('/news/state'));
  } catch (e) {
    if (e.status === 502 && /isn't running/.test(e.message)) {
      text('nw-error', e.message);
      show('nw-error', true);
    }
  } finally {
    newsBusy = false;
  }
}
setInterval(() => pollNews(), 4000);

function takeNews(d) {
  if (!d?.settings) return;
  news.data = d;
  const todo = d.items.filter((i) => i.status === 'waiting').length;
  text('news-count', todo);
  show('news-count', todo > 0);
  if (!news.loaded) fillNews();
  if (state.tabs.view === 'news') drawNews();
}

function ago(t) {
  const m = Math.round((Date.now() / 1000 - t) / 60);
  return m < 1 ? 'just now' : m < 60 ? `${m} min ago` : m < 1440 ? `${Math.round(m / 60)} h ago` : new Date(t * 1000).toLocaleDateString('en-GB');
}

function drawNews() {
  const d = news.data;
  if (!d) return;
  const s = d.settings;
  press($('nw-on'), s.on);
  text('nw-on', s.on ? 'Assistant on' : 'Assistant off');
  $('nw-on').disabled = !mayAir();
  text('nw-state', d.busy ? `Writing about ${d.busy}` : !s.model ? 'Choose a model to begin' : !s.on ? 'It writes only when you ask' : `Following the queue as ${d.runs_as}${d.usual_seconds ? `, about ${d.usual_seconds} s per item` : ''}. ${!s.voice_on ? 'Scripts are for a presenter to read.' : s.approval ? 'Items air once approved.' : 'Items air by themselves.'}`);
  text('nw-error', d.error);
  show('nw-error', Boolean(d.error));
  $('nw-go').disabled = !mayNews() || Boolean(d.busy);
  // Never redrawn while somebody is typing in a script.
  if (news.editing) return;
  const list = d.items.filter((i) => $('nw-show').value === 'all' || ['writing', 'waiting', 'ready', 'queued', 'airing'].includes(i.status) || (i.status === 'failed' && i.at > Date.now() / 1000 - 1800));
  const key = JSON.stringify([list, s.voice_on, mayNews(), mayAir(), news.playing, Boolean(d.busy)]);
  if (key === news.drawn) return;
  news.drawn = key;
  $('nw-items').replaceChildren(...(list.length ? list.map(newsCard) : [el('p', { className: 'dim pad', textContent: 'Nothing here yet. Switch the assistant on, or ask for an item above.' })]));
}

function newsCard(it) {
  const s = news.data.settings;
  const [label, cls] = STATUS[it.status] || [it.status, ''];
  const open = ['waiting', 'ready', 'removed', 'rejected', 'aired'].includes(it.status) && it.script;
  const act = (action, extra = {}) => newsCall('/news/item', { id: it.id, action, ...extra });
  const button = (textContent, onclick, className = '') => el('button', { textContent, className, onclick: async (ev) => {
    const b = ev.currentTarget;
    b.disabled = true;
    await onclick();
    b.disabled = false;
  } });
  const box = el('textarea', { className: 'script', value: it.script, rows: 4, readOnly: !open || !mayNews(), 'aria-label': `Script about ${it.artist || it.topic}` });
  const save = el('div', { className: 'line', hidden: true },
    button('Keep changes', async () => { const script = box.value; news.editing = null; news.drawn = ''; await act('edit', { script }); }, 'primary'),
    button('Undo', () => { news.editing = null; news.drawn = ''; drawNews(); }));
  box.addEventListener('input', () => { news.editing = it.id; save.hidden = false; buttons.hidden = true; });
  const words = (it.script.match(/\S+/g) || []).length;
  const buttons = el('div', { className: 'line' },
    it.status === 'waiting' && mayAir() ? button('Approve', () => act('approve'), 'primary') : null,
    open && s.voice_on ? button(news.playing === it.id ? 'Stop' : 'Listen', () => hear(it)) : null,
    open && mayAir() ? button('Play next on air', async () => { if (await ask(`Play this next on air? ${it.flags.length ? `It has a warning: ${it.flags.join('. ')}.` : ''}`, 'Play next')) await act('air'); }) : null,
    it.status === 'ready' && !s.voice_on && mayNews() ? button('Mark as read out', () => act('read')) : null,
    ['waiting', 'ready', 'failed', 'rejected'].includes(it.status) && mayNews() && !news.data.busy ? button(it.status === 'failed' ? 'Try again' : 'Write it again', () => act('again')) : null,
    ['waiting', 'ready'].includes(it.status) && mayNews() ? button('Reject', () => act('reject'), 'quiet') : null);
  const after = it.title ? `After ${it.title}` : it.topic ? 'Topic' : 'Any time';
  return el('article', { className: 'item' },
    el('header', {}, el('strong', { textContent: it.artist || it.topic }), el('span', { className: `tag ${cls}`, textContent: label }), el('span', { className: 'dim small', textContent: [after, ago(it.at), it.length ? clock(it.length) : words ? `${words} words` : '', it.approved_by && `approved: ${it.approved_by}`].filter(Boolean).join(' · ') })),
    it.problem ? el('p', { className: 'dim', textContent: it.problem }) : null,
    ...it.flags.map((f) => el('p', { className: 'flag', textContent: f })),
    it.script ? box : null, save, buttons,
    it.sources.length && it.script ? el('details', {}, el('summary', { className: 'small', textContent: `${it.sources.length} sources, ${it.used.length} used` }), el('ul', {}, ...it.sources.map((x) => el('li', { className: it.used.includes(x.n) ? '' : 'dim' },
      /^https?:/.test(x.url) ? el('a', { href: x.url, target: '_blank', rel: 'noopener noreferrer', textContent: `${x.name}${x.title ? `: ${x.title}` : ''}` }) : el('span', { textContent: x.name }),
      el('span', { className: 'dim small', textContent: ` ${x.date} ${x.kind === 'social' ? 'Social post, not a fact. ' : ''}${x.text}` }))))) : null);
}

news.player.addEventListener('ended', () => { news.playing = ''; drawNews(); });
async function hear(it) {
  const same = news.playing === it.id;
  news.player.pause();
  news.playing = '';
  if (same) return drawNews();
  if (link.talking) return toast('Your microphone is on air. Stop talking before you listen.', true);
  if (!it.audio && !(await newsCall('/news/item', { id: it.id, action: 'listen' }))) return;
  try {
    const blob = await (await call(`/news/audio/${it.id}`)).blob();
    if (news.url) URL.revokeObjectURL(news.url);
    news.url = URL.createObjectURL(blob);
    news.player.src = news.url;
    await news.player.play();
    news.playing = it.id;
  } catch (e) {
    toast(e.message, true);
  }
  drawNews();
}

// ------------------------------------------------------------------ settings

function fillNews() {
  const s = news.data.settings;
  news.loaded = true;
  for (const k of TICKS) $(`nw-${k}`).checked = s[k];
  for (const k of NUMBERS) $(`nw-${k}`).value = s[k];
  for (const k of LINES) $(`nw-${k}`).value = s[k].join('\n');
  $('nw-prompt').value = s.prompt;
  $('nw-ollama').value = s.ollama;
  $('nw-voice').replaceChildren(...(news.data.voices.length ? news.data.voices : ['']).map((v) => el('option', { value: v, textContent: v ? v.replace(/^en_GB-/, 'British: ').replace(/-(low|medium|high)$/, '').replaceAll('_', ' ') : 'None installed' })));
  $('nw-voice').value = s.voice || news.data.voices[0] || '';
  for (const n of $('nw-settings').querySelectorAll('input, select, textarea, button')) n.disabled = !mayNews();
  // These decide what goes out unattended.
  for (const k of ['approval', 'hold_flagged', 'voice_on']) $(`nw-${k}`).disabled = !mayAir();
  $('nw-model').replaceChildren(el('option', { value: s.model, textContent: s.model || 'Loading' }));
  loadModels();
}

async function loadModels() {
  const chosen = news.data.settings.model;
  try {
    const { models } = await get('/news/models');
    $('nw-model').replaceChildren(el('option', { value: '', textContent: 'Choose a model' }), ...models.map((m) => el('option', { value: m.name, textContent: m.cloud ? `${m.name} (sent to Ollama's cloud)` : m.name })));
    $('nw-model').value = models.some((m) => m.name === chosen) ? chosen : '';
    news.models = models;
    modelNote();
  } catch (e) {
    text('nw-model-note', e.message);
  }
}
function modelNote() {
  const m = news.models?.find((x) => x.name === $('nw-model').value);
  text('nw-model-note', m?.cloud ? 'This model runs on Ollama\'s servers, so your prompts leave your network.' : 'Runs on your own server. Nothing is sent to an AI company.');
}
$('nw-model').addEventListener('change', modelNote);

$('nw-settings').addEventListener('submit', async (ev) => {
  ev.preventDefault();
  const s = { prompt: $('nw-prompt').value, ollama: $('nw-ollama').value, voice: $('nw-voice').value };
  if (news.models) s.model = $('nw-model').value;
  for (const k of TICKS) s[k] = $(`nw-${k}`).checked;
  for (const k of NUMBERS) s[k] = Number($(`nw-${k}`).value);
  for (const k of LINES) s[k] = $(`nw-${k}`).value.split('\n').map((x) => x.trim()).filter(Boolean);
  const was = news.data.settings;
  if (was.approval && !s.approval && !(await ask('Switch approval off? The AI voice will then broadcast items nobody has read first.', 'Switch it off'))) return;
  const moved = s.ollama !== was.ollama;
  $('nw-save').disabled = true;
  if (await newsCall('/news/settings', s)) {
    toast('Settings saved');
    if (moved) loadModels();
  }
  $('nw-save').disabled = false;
});

$('nw-on').addEventListener('click', () => newsCall('/news/settings', { on: !news.data?.settings.on }));
$('nw-write').addEventListener('submit', async (ev) => {
  ev.preventDefault();
  const about = $('nw-about').value.trim() || ($('nw-kind').value === 'artist' ? state.snap?.current?.artist : '');
  if (!about) return toast('Say which artist or topic to write about.', true);
  if (await newsCall('/news/write', { [$('nw-kind').value]: about })) $('nw-about').value = '';
});
$('nw-show').addEventListener('change', () => { news.drawn = ''; drawNews(); });

onView.news = () => {
  $('nw-about').placeholder = state.snap?.current?.artist ? `An artist or a topic (empty: ${state.snap.current.artist})` : 'An artist or a topic';
  news.drawn = '';
  drawNews();
  pollNews();
};
