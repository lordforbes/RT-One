// Liaison du direct avec RT One, dans son propre fil : une page occupée à dessiner ne hache pas la voix.
// Trames de `/api/live` : [genre][contenu], une par message WebSocket.
'use strict';

const MIC_PCM = 1;
const TALK = 2;
const STOP_NEXT = 3;
const PING = 4;
const NEXT_KEEP = 6;
const CONTROL = 8;
const EDIT = 7; // web studio: the queue as it should be
const PONG = 11;
const STATUS = 12;
const QUEUE = 14;
const KICKED = 16;
const BACK_SOUND = 18;
const MIC_LIGHT = 19; // compressé : quatre fois plus léger, décompressé par RT One

const INDEX = [-1, -1, -1, -1, 2, 4, 6, 8];
const STEPS = [
  7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143,
  157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552,
  1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487,
  12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));

/** Le micro reste ouvert un peu après l'arrêt : la fin du dernier mot n'est pas coupée. */
const TAIL_MS = 140;
/** Au-delà de ce retard d'envoi, la voix passe en version légère ; puis des paquets sont sautés. */
const SLOW = 24000;
const STUCK = 60000;

let ws = null;
let mic = null;
let back = null;
let talking = false;
let ending = null; // { next, timer }
let light = false;
let pinger = 0;
let enc = { level: 0, step: 0 };
let wait = 0;
let ms = { rtt: 0, host: 0 };
let total = 0;
let backMuted = false;

function frame(kind, bytes = new Uint8Array(0)) {
  if (!ws || ws.readyState !== 1) return;
  const b = new Uint8Array(bytes.length + 1);
  b[0] = kind;
  b.set(bytes, 1);
  ws.send(b);
}

function pack(pcm) {
  const out = new Uint8Array(10 + Math.ceil(pcm.length / 2));
  const v = new DataView(out.buffer);
  v.setUint32(0, 48000, true);
  v.setUint16(4, pcm.length, true);
  v.setInt16(6, enc.level, true);
  v.setUint8(8, enc.step);
  for (let i = 0; i < pcm.length; i++) {
    const step = STEPS[enc.step];
    let left = Math.abs(pcm[i] - enc.level);
    let code = pcm[i] < enc.level ? 8 : 0;
    let by = step >> 3;
    if (left >= step) { code |= 4; left -= step; by += step; }
    if (left >= step >> 1) { code |= 2; left -= step >> 1; by += step >> 1; }
    if (left >= step >> 2) { code |= 1; by += step >> 2; }
    enc.level = clamp(enc.level + (code & 8 ? -by : by), -32768, 32767);
    enc.step = clamp(enc.step + INDEX[code & 7], 0, 88);
    out[10 + (i >> 1)] |= i & 1 ? code << 4 : code;
  }
  return out;
}

function unpack(b) {
  const v = new DataView(b.buffer, b.byteOffset, b.byteLength);
  const rate = v.getUint32(0, true);
  const n = v.getUint16(4, true);
  let level = v.getInt16(6, true);
  let at = clamp(v.getUint8(8), 0, 88);
  if (rate < 8000 || rate > 48000 || b.length < 10 + Math.ceil(n / 2)) return null;
  const pcm = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    const c = i & 1 ? b[10 + (i >> 1)] >> 4 : b[10 + (i >> 1)] & 15;
    const s = STEPS[at];
    const by = (s >> 3) + (c & 4 ? s : 0) + (c & 2 ? s >> 1 : 0) + (c & 1 ? s >> 2 : 0);
    level = clamp(level + (c & 8 ? -by : by), -32768, 32767);
    at = clamp(at + INDEX[c & 7], 0, 88);
    pcm[i] = level / 32768;
  }
  return { rate, pcm };
}

function sendVoice(pcm) {
  if (!talking && !ending) return;
  const late = ws ? ws.bufferedAmount : 0;
  if (late > STUCK) return;
  if (late > SLOW && !light) {
    light = true;
    postMessage({ light: true });
  }
  if (light) frame(MIC_LIGHT, pack(pcm));
  else frame(MIC_PCM, new Uint8Array(pcm.buffer, pcm.byteOffset, pcm.byteLength));
}

function endVoice() {
  if (!ending) return;
  clearTimeout(ending.timer);
  frame(TALK, [0]);
  if (ending.next) frame(STOP_NEXT);
  ending = null;
}

function talk(on, next = false) {
  if (on) {
    // Reprise avant la fermeture : le micro n'a pas cessé, le suivant demandé part quand même.
    if (ending) {
      clearTimeout(ending.timer);
      if (ending.next) frame(NEXT_KEEP);
      ending = null;
    }
    talking = true;
    frame(TALK, [1]);
  } else if (talking) {
    talking = false;
    ending = { next, timer: setTimeout(endVoice, TAIL_MS) };
  } else if (ending) {
    ending.next = ending.next || next;
  } else if (next) {
    frame(STOP_NEXT);
  }
}

function ping() {
  const b = new Uint8Array(12);
  const v = new DataView(b.buffer);
  v.setFloat64(0, performance.now(), true);
  v.setUint32(8, Math.round(total), true);
  frame(PING, b);
}

function received(data) {
  if (typeof data === 'string') {
    let m;
    try {
      m = JSON.parse(data);
    } catch {
      return;
    }
    if (m.code === 101) {
      ping();
      pinger = setInterval(ping, 1000);
      postMessage({ open: true });
    } else {
      postMessage({ refused: m.code, error: m.error });
    }
    return;
  }
  const b = new Uint8Array(data);
  const body = b.subarray(1);
  switch (b[0]) {
    case BACK_SOUND: {
      const s = backMuted || !back ? null : unpack(body);
      if (s) back.postMessage(s, [s.pcm.buffer]);
      break;
    }
    case PONG: {
      const v = new DataView(data, 1);
      const rtt = performance.now() - v.getFloat64(0, true);
      const host = v.getUint32(8, true);
      const mix = (old, now) => (old ? old * 0.7 + now * 0.3 : now);
      ms = { rtt: mix(ms.rtt, rtt), host: mix(ms.host, host) };
      total = ms.rtt + ms.host + (backMuted ? 0 : wait);
      postMessage({ latency: total });
      break;
    }
    case STATUS:
      {
        const s = parse(body);
        if (s) postMessage({ status: s });
      }
      break;
    case QUEUE: {
      const q = parse(body);
      if (q) postMessage({ queue: true, note: q.note, noteNo: q.note_no, items: q.items || [], ack: q.ack }); // web studio: items and ack
      break;
    }
    case KICKED:
      postMessage({ refused: 403, error: new TextDecoder().decode(body) });
      break;
  }
}

/** Un message abîmé est ignoré : le direct continue. */
function parse(b) {
  try {
    return JSON.parse(new TextDecoder().decode(b));
  } catch {
    return null;
  }
}

function close() {
  clearInterval(pinger);
  endVoice();
  talking = false;
  const old = ws;
  ws = null;
  if (old) old.close();
}

onmessage = ({ data: m }) => {
  if (m.micPort) {
    if (mic) mic.close();
    mic = m.micPort;
    mic.onmessage = (e) => sendVoice(e.data);
  }
  if (m.backPort) {
    if (back) back.close();
    back = m.backPort;
    back.onmessage = (e) => (wait = e.data.wait);
  }
  if (m.open) {
    close();
    light = false;
    enc = { level: 0, step: 0 };
    ms = { rtt: 0, host: 0 };
    total = 0;
    let mine;
    try {
      mine = new WebSocket(m.open.url);
    } catch (e) {
      postMessage({ closed: true });
      return;
    }
    ws = mine;
    mine.binaryType = 'arraybuffer';
    mine.onopen = () => mine.send(m.open.auth);
    mine.onmessage = (e) => ws === mine && received(e.data);
    mine.onclose = () => {
      if (ws !== mine) return;
      ws = null;
      close();
      postMessage({ closed: true });
    };
  }
  if ('talk' in m) talk(m.talk, m.next);
  if (m.next && !('talk' in m)) frame(NEXT_KEEP);
  if (m.control) frame(CONTROL, new TextEncoder().encode(JSON.stringify(m.control)));
  if (m.edit) frame(EDIT, new TextEncoder().encode(JSON.stringify(m.edit))); // web studio
  if ('backMuted' in m) {
    backMuted = m.backMuted;
    if (backMuted && back) back.postMessage({});
  }
  if (m.close) close();
};
