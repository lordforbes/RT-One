'use strict';
// Colours that mean something: songs by style, everything else by what it is. studio.css has the colours themselves.

const KIND_TONES = { Jingle: 'jingle', SequenceMarker: 'ads', Spot: 'ads', Comment: 'note', VoiceTrack: 'voice', VoiceIntro: 'voice', VoiceOutro: 'voice', Command: 'action', TimeAnnounce: 'voice' };
const STYLE_TONES = 10;
const tones = { styles: new Map(), songs: new Map(), titles: new Map() };

/** Each style keeps its colour while the list of styles stays the same. */
function learnTones(cat) {
  tones.styles = new Map([...new Set([...(cat.genres || []), ...(cat.songs || []).map((s) => s.genre)])].filter(Boolean).sort().map((g, i) => [g, `s${i % STYLE_TONES}`]));
  tones.songs = new Map((cat.songs || []).map((s) => [s.id, s.genre]));
  tones.titles = new Map((cat.songs || []).map((s) => [`${s.artist}\n${s.title}`, s.genre]));
}
const styleOf = (it) => it.genre || tones.songs.get(it.song_id) || tones.titles.get(`${it.artist}\n${it.title}`) || '';
const styleTone = (style) => tones.styles.get(style) || '';
const toneOf = (it) => (it ? KIND_TONES[it.kind] || styleTone(styleOf(it)) : '');
function paint(node, tone) { if (tone) node.dataset.tone = tone; else delete node.dataset.tone; return node; }

// ------------------------------------------------------------------ the look, remembered in this browser

const LOOKS = { night: 'Night', ocean: 'Ocean', ember: 'Ember', plain: 'Plain' };
const LOOK = 'rtone-studio-look';
function useLook(name) {
  document.documentElement.dataset.look = LOOKS[name] ? name : 'night';
  for (const b of document.querySelectorAll('[data-pick-look]')) b.setAttribute('aria-pressed', b.dataset.pickLook === document.documentElement.dataset.look);
}
{
  let chosen = '';
  try { chosen = localStorage.getItem(LOOK); } catch { /* private window: the default look */ }
  for (const [k, name] of Object.entries(LOOKS)) {
    const b = Object.assign(document.createElement('button'), { textContent: name });
    b.dataset.pickLook = k;
    b.addEventListener('click', () => { useLook(k); try { localStorage.setItem(LOOK, k); } catch { /* not kept */ } });
    document.getElementById('looks').append(b);
  }
  useLook(chosen);
}
