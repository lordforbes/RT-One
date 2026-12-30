'use strict';
// Schedule: everything due on one day. Commercials and events can only be viewed remotely.

const isoDay = (d) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
const dayShown = () => new Date(`${$('day').value || isoDay(new Date())}T12:00:00`);
$('day').value = isoDay(new Date());

function drawSchedule() {
  const cat = state.cat;
  if (!cat) return;
  const day = dayShown();
  const iso = isoDay(day);
  const wd = (day.getDay() + 6) % 7; // RT One's weeks start on Monday
  const due = (days, from, to) => days[wd] && (!from || iso >= from) && (!to || iso <= to);
  text('day-name', day.toLocaleDateString('en-GB', { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' }));
  const rows = [];
  if ($('see-lists').checked) for (const p of cat.playlists) if (p.kind === 'scheduled' && due(p.days, p.start_date, p.end_date)) rows.push({ at: p.start_minute * 60 + p.start_second, tag: 'Playlist', title: p.title, sub: `${p.item_count} items`, length: p.duration, open: p.id });
  if ($('see-breaks').checked) for (const q of cat.sequences) if (due(q.days, q.start_date, q.end_date)) rows.push({ at: q.time, tag: 'Commercials', title: q.title, sub: [`${q.spots} ${q.spots === 1 ? 'spot' : 'spots'}`, q.forced && 'exactly on time'].filter(Boolean).join(', '), length: q.duration, off: !q.enabled });
  if ($('see-events').checked) for (const e of cat.events) if (due(e.days, e.date_from, e.date_to)) rows.push({ at: e.hourly ? e.time % 3600 : e.time, hourly: e.hourly, tag: 'Event', title: e.name, sub: [e.action, e.mode].filter(Boolean).join(', '), off: !e.enabled });
  rows.sort((a, b) => Boolean(b.hourly) - Boolean(a.hourly) || a.at - b.at);
  const now = new Date();
  const seconds = iso === isoDay(now) ? now.getHours() * 3600 + now.getMinutes() * 60 : -1;
  const next = seconds < 0 ? -1 : rows.findIndex((r) => !r.hourly && r.at >= seconds);
  $('day-rows').replaceChildren(...(rows.length ? rows.map((r, i) => {
    const row = el('li', {}, el('span', { className: 'at num', textContent: r.hourly ? `xx:${hms(r.at).slice(3)}` : hms(r.at) }), el('span', { className: 'tag small tone', textContent: r.tag }),
      el('div', { className: 'name' }, el('span', { textContent: r.title }), el('span', { className: 'dim small', textContent: [r.hourly && 'Every hour', r.sub, r.off && 'switched off'].filter(Boolean).join(', ') })),
      el('span', { className: 'dim num', textContent: r.length > 0 ? clock(r.length) : '' }),
      r.open ? el('button', { textContent: 'Open', 'aria-label': `Open ${r.title}`, onclick: () => { $('pl-kind').value = 'scheduled'; tab('view', 'playlists'); openPlaylist(r.open); } }) : null);
    paint(row, { Playlist: 'list', Commercials: 'ads', Event: 'action' }[r.tag]);
    row.classList.toggle('off', Boolean(r.off));
    row.classList.toggle('above', i === next);
    return row;
  }) : [empty('Nothing is scheduled for this day.')]));
  return next;
}
function showDay(d) {
  $('day').value = isoDay(d);
  const next = drawSchedule();
  if (next > 0) $('day-rows').children[next].scrollIntoView({ block: 'center' });
}
const step = (n) => { const d = dayShown(); d.setDate(d.getDate() + n); showDay(d); };
$('day-back').addEventListener('click', () => step(-1));
$('day-on').addEventListener('click', () => step(1));
$('day-today').addEventListener('click', () => showDay(new Date()));
for (const id of ['day', 'see-lists', 'see-breaks', 'see-events']) $(id).addEventListener('change', drawSchedule);

onCatalogue.push(() => { if (state.tabs.view === 'schedule') drawSchedule(); });
onView.schedule = () => showDay(dayShown());
