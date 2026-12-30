'use strict';
// Records a voice link in the browser and hands it to RT One, for the queue or a playlist.

const voice = { on: false, blob: null, url: '', opened: false, done: null, timer: 0 };

function wavOf(parts) {
  const n = total(parts.map((p) => p.length));
  const v = new DataView(new ArrayBuffer(44 + n * 2));
  const put = (at, s) => [...s].forEach((c, i) => v.setUint8(at + i, c.charCodeAt(0)));
  put(0, 'RIFF'); v.setUint32(4, 36 + n * 2, true); put(8, 'WAVEfmt '); v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 1, true);
  v.setUint32(24, 48000, true); v.setUint32(28, 96000, true); v.setUint16(32, 2, true); v.setUint16(34, 16, true); put(36, 'data'); v.setUint32(40, n * 2, true);
  let at = 44;
  for (const p of parts) for (const x of p) { v.setInt16(at, x, true); at += 2; }
  return new Blob([v], { type: 'audio/wav' });
}

/** Opens the recorder. Gives the item RT One made of the recording, or nothing. */
function recordVoice(useLabel) {
  if (link.talking) { toast('Your microphone is on air. Stop talking first.', true); return Promise.resolve(null); }
  Object.assign(voice, { blob: null });
  text('voice-use', useLabel);
  text('voice-go', 'Start recording');
  text('voice-note', 'Ready to record. Nothing goes on air.');
  $('voice-use').disabled = true;
  show('voice-audio', false);
  $('voice').returnValue = 'no';
  $('voice').showModal();
  return new Promise((done) => { voice.done = done; });
}

function stopRecording() {
  if (!voice.on) return;
  voice.on = false;
  clearInterval(voice.timer);
  sound.micNode?.port.postMessage({ keep: false });
  const parts = sound.take || [];
  sound.take = null;
  $('voice-vu').style.width = '0';
  text('voice-go', 'Record again');
  if (total(parts.map((p) => p.length)) < 24000) return text('voice-note', 'That was too short. Try again.');
  voice.blob = wavOf(parts);
  if (voice.url) URL.revokeObjectURL(voice.url);
  voice.url = URL.createObjectURL(voice.blob);
  $('voice-audio').src = voice.url;
  show('voice-audio', true);
  text('voice-note', 'Listen back, then use it or record again.');
  $('voice-use').disabled = false;
}

$('voice-go').addEventListener('click', async () => {
  if (voice.on) return stopRecording();
  $('voice-go').disabled = true;
  try {
    if (!sound.stream) { await plugMic(); voice.opened = true; }
    if (!$('voice').open) return closeRecorder();
    $('voice-audio').pause();
    stopPreview();
    sound.take = [];
    sound.micNode.port.postMessage({ keep: true });
    voice.on = true;
    $('voice-use').disabled = true;
    text('voice-go', 'Stop');
    const began = performance.now();
    voice.timer = setInterval(() => {
      const s = (performance.now() - began) / 1000;
      text('voice-note', `Recording ${clock(s)}. This is not on air.`);
      $('voice-vu').style.width = $('vu').style.width;
      if (s > 600) stopRecording();
    }, 100);
  } catch (e) {
    text('voice-note', explain(e));
  } finally {
    $('voice-go').disabled = false;
  }
});

function closeRecorder() {
  if (voice.on) { voice.on = false; clearInterval(voice.timer); sound.take = null; sound.micNode?.port.postMessage({ keep: false }); }
  $('voice-audio').pause();
  // A microphone opened just for this is closed again.
  if (voice.opened) { voice.opened = false; closeMic(); }
  voice.done?.(null);
  voice.done = null;
}
$('voice').addEventListener('close', closeRecorder);

$('voice-use').addEventListener('click', async () => {
  $('voice-use').disabled = true;
  text('voice-note', 'Sending it to RT One.');
  try {
    const now = new Date();
    const name = `voice ${isoDay(now)} ${now.toTimeString().slice(0, 8).replaceAll(':', '-')}`;
    const r = await call(`/api/voicetracks?name=${encodeURIComponent(`${name}.wav`)}`, { method: 'POST', headers: { 'Content-Type': 'application/octet-stream' }, body: voice.blob }).then((x) => x.json());
    voice.done?.({ ...r.item, uid: 0, title: `Voice ${now.toTimeString().slice(0, 5)}, ${state.me?.username || state.user}` });
    voice.done = null;
    $('voice').close();
  } catch (e) {
    text('voice-note', e.message);
    $('voice-use').disabled = false;
  }
});

$('record-air').addEventListener('click', async () => {
  const it = await recordVoice('Play it next');
  if (it) queueDo({ action: 'insert', at: 0, items: [it] }, 'Your voice link plays next');
});
