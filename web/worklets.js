// Son du direct, dans le fil audio du navigateur : le micro part, le retour casque arrive.
// Tout est à 48 kHz sur la liaison, quelle que soit la fréquence du téléphone.
'use strict';

const NET_RATE = 48000;
const FRAME = 960; // 20 ms

/** Micro : une voie, 48 kHz, limité pour ne jamais saturer, par paquets de 20 ms. */
class MicOut extends AudioWorkletProcessor {
  constructor() {
    super();
    this.net = null;
    this.keep = false;
    this.buf = new Int16Array(FRAME);
    this.n = 0;
    this.step = sampleRate / NET_RATE;
    this.at = 0;
    this.last = 0;
    this.squeeze = 1;
    this.peak = 0;
    this.blocks = 0;
    this.port.onmessage = (e) => {
      if (e.data.net) this.net = e.data.net;
      if ('keep' in e.data) this.keep = e.data.keep;
    };
  }

  put(x) {
    const a = Math.abs(x);
    if (a > this.peak) this.peak = a;
    if (a * this.squeeze > 0.95) this.squeeze = 0.95 / a;
    else this.squeeze += (1 - this.squeeze) * 0.0002;
    this.buf[this.n++] = x * this.squeeze * 32767;
    if (this.n < FRAME) return;
    this.n = 0;
    if (this.keep) this.port.postMessage({ pcm: this.buf.slice() });
    if (this.net) {
      const out = this.buf.slice();
      this.net.postMessage(out, [out.buffer]);
    }
  }

  process(inputs) {
    const ch = inputs[0];
    const len = ch.length ? ch[0].length : 128;
    for (let i = 0; i < len; i++) {
      let x = 0;
      for (let c = 0; c < ch.length; c++) x += ch[c][i];
      if (ch.length > 1) x /= ch.length;
      // Passage à 48 kHz : on lit entre l'échantillon d'avant et celui-ci.
      while (this.at < 1) {
        this.put(this.last + (x - this.last) * this.at);
        this.at += this.step;
      }
      this.at -= 1;
      this.last = x;
    }
    if (++this.blocks * len >= sampleRate / 20) {
      this.port.postMessage({ peak: this.peak });
      this.peak = 0;
      this.blocks = 0;
    }
    return true;
  }
}

/** Retour casque : même réserve que RT Link (`monitor.rs`), qui grandit après un trou et se réduit au calme. */
class MonitorIn extends AudioWorkletProcessor {
  constructor() {
    super();
    this.rate = NET_RATE;
    this.ring = new Float32Array(NET_RATE * 2);
    this.r = 0;
    this.len = 0;
    this.reserve = 60;
    this.filling = true;
    this.mean = 0;
    this.a = 0;
    this.b = 0;
    this.at = 0;
    this.rise = 0;
    this.low = 999;
    this.calm = 0;
    this.holes = 0;
    this.peak = 0;
    this.blocks = 0;
    this.port.onmessage = (e) => {
      this.net = e.data.net;
      this.net.onmessage = (m) => this.push(m.data);
    };
  }

  ms(n) {
    return Math.floor((n * this.rate) / 1000);
  }

  push({ rate, pcm }) {
    if (!pcm) {
      this.len = 0;
      this.filling = true;
      return;
    }
    if (rate !== this.rate) {
      this.rate = rate;
      this.len = 0;
      this.filling = true;
    }
    const size = this.ring.length;
    for (let i = 0; i < pcm.length && this.len < size; i++) this.ring[(this.r + this.len++) % size] = pcm[i];
    // Trop d'avance : on saute au présent, en fondu pour ne pas cliquer.
    const keep = this.ms(this.reserve);
    const fade = this.ms(5);
    if (this.len > keep + this.ms(80)) {
      const skip = this.len - keep;
      for (let i = 0; i < fade; i++) {
        const to = (this.r + skip + i) % size;
        const t = i / fade;
        this.ring[to] = this.ring[(this.r + i) % size] * (1 - t) + this.ring[to] * t;
      }
      this.r = (this.r + skip) % size;
      this.len = keep;
      this.mean = keep;
    }
  }

  take() {
    if (!this.filling && this.len > 0) {
      const x = this.ring[this.r];
      this.r = (this.r + 1) % this.ring.length;
      this.len--;
      this.rise = Math.min(1, this.rise + 1 / 96);
      return x * this.rise;
    }
    if (!this.filling) {
      this.filling = true;
      this.holes++;
      this.reserve = Math.min(200, this.reserve + 15);
      this.low = 999;
      this.calm = 0;
    }
    return this.b * 0.98;
  }

  process(_, outputs) {
    const out = outputs[0];
    const n = out[0].length;
    const want = this.ms(this.reserve);
    if (this.filling && this.len >= want) {
      this.filling = false;
      this.rise = 0;
      this.mean = this.len;
    }
    this.mean += (this.len - this.mean) * 0.01;
    const drift = this.filling ? 0 : Math.max(-1, Math.min(1, this.mean / want - 1)) * 0.01;
    const step = (this.rate / sampleRate) * (1 + drift);
    for (let i = 0; i < n; i++) {
      this.at += step;
      while (this.at >= 1) {
        this.at -= 1;
        this.a = this.b;
        this.b = this.take();
      }
      const x = this.a + (this.b - this.a) * this.at;
      for (let c = 0; c < out.length; c++) out[c][i] = x;
      const p = Math.abs(x);
      if (p > this.peak) this.peak = p;
    }
    if (!this.filling) {
      this.low = Math.min(this.low, (this.len * 1000) / this.rate);
      this.calm += n;
      if (this.calm >= 30 * sampleRate) {
        if (this.low >= 15) this.reserve = Math.max(40, this.reserve - 5);
        this.low = 999;
        this.calm = 0;
      }
    }
    if (++this.blocks * n >= sampleRate / 10) {
      this.blocks = 0;
      this.port.postMessage({ peak: this.peak });
      if (this.net) this.net.postMessage({ wait: (this.len * 1000) / this.rate, holes: this.holes });
      this.peak = 0;
    }
    return true;
  }
}

registerProcessor('mic-out', MicOut);
registerProcessor('monitor-in', MonitorIn);
