import { signal } from "@preact/signals";

let context: AudioContext | undefined;
/** Browsers only allow sound after the visitor has done something; this picks it up when they do. */
export function audioContext() {
  context ??= new AudioContext();
  if (context.state === "suspended") context.resume().catch(() => {});
  return context;
}

/** Plays sentences in order, fetching the next while one is being spoken. */
export class Player {
  /** How open the mouth is, 0 to 1. */
  readonly level = signal(0);
  readonly speaking = signal(false);
  /** Speaking, or about to: the next sentence is still being made. */
  readonly busy = signal(false);
  private queue: Promise<AudioBuffer | null>[] = [];
  private source?: AudioBufferSourceNode;
  private meter?: AnalyserNode;
  private round = 0;
  private running = false;

  constructor(private fetchSpeech: (text: string) => Promise<ArrayBuffer>, private onError: (e: Error) => void) {}

  say(text: string) {
    const round = this.round;
    const ctx = audioContext();
    this.busy.value = true;
    this.queue.push(
      this.fetchSpeech(text)
        .then((bytes) => ctx.decodeAudioData(bytes))
        .catch((e) => {
          if (round === this.round) this.onError(e);
          return null;
        }),
    );
    if (!this.running) this.run();
  }

  private async run() {
    const round = this.round;
    this.running = true;
    while (this.queue.length && round === this.round) {
      const buffer = await this.queue.shift()!;
      if (!buffer || round !== this.round) continue;
      await this.play(buffer);
    }
    if (round === this.round) {
      this.running = false;
      this.speaking.value = this.busy.value = false;
      this.level.value = 0;
    }
  }

  private play(buffer: AudioBuffer) {
    const ctx = audioContext();
    if (!this.meter) {
      this.meter = ctx.createAnalyser();
      this.meter.fftSize = 512;
      this.meter.connect(ctx.destination);
    }
    const source = (this.source = ctx.createBufferSource());
    source.buffer = buffer;
    source.connect(this.meter);
    this.speaking.value = true;
    const wave = new Float32Array(this.meter.fftSize);
    let live = true;
    const watch = () => {
      if (!live) return;
      this.meter!.getFloatTimeDomainData(wave);
      const loud = Math.sqrt(wave.reduce((s, v) => s + v * v, 0) / wave.length);
      this.level.value = this.level.value * 0.45 + Math.min(1, loud * 5.5) * 0.55;
      requestAnimationFrame(watch);
    };
    watch();
    return new Promise<void>((done) => {
      source.onended = () => { live = false; done(); };
      source.start();
    });
  }

  stop() {
    this.round++;
    this.queue = [];
    this.running = false;
    try { this.source?.stop(); } catch { /* already over */ }
    this.speaking.value = this.busy.value = false;
    this.level.value = 0;
  }
}

/** Reads aloud with the device's own voices, for websites without a server. */
export class SystemPlayer {
  readonly level = signal(0);
  readonly speaking = signal(false);
  readonly busy = this.speaking;
  private timer = 0;
  constructor(private lang: () => string) {}
  say(text: string) {
    const lang = this.lang();
    const u = new SpeechSynthesisUtterance(text);
    u.lang = lang;
    u.voice = speechSynthesis.getVoices().find((v) => v.localService && v.lang.toLowerCase().startsWith(lang)) ?? null;
    u.onstart = () => {
      this.speaking.value = true;
      clearInterval(this.timer);
      // These voices give no sound to measure, so the mouth follows a speech-like rhythm.
      this.timer = window.setInterval(() => { this.level.value = 0.25 + 0.5 * Math.abs(Math.sin(performance.now() / 90)) * Math.random(); }, 70);
    };
    u.onend = u.onerror = () => {
      if (!speechSynthesis.pending) this.stop(false);
    };
    speechSynthesis.speak(u);
  }
  stop(cancel = true) {
    if (cancel) speechSynthesis.cancel();
    clearInterval(this.timer);
    this.speaking.value = false;
    this.level.value = 0;
  }
}

const RATE = 16000;

function wav(samples: Float32Array): ArrayBuffer {
  const out = new DataView(new ArrayBuffer(44 + samples.length * 2));
  const text = (at: number, s: string) => [...s].forEach((c, i) => out.setUint8(at + i, c.charCodeAt(0)));
  text(0, "RIFF"); out.setUint32(4, 36 + samples.length * 2, true); text(8, "WAVEfmt ");
  out.setUint32(16, 16, true); out.setUint16(20, 1, true); out.setUint16(22, 1, true);
  out.setUint32(24, RATE, true); out.setUint32(28, RATE * 2, true); out.setUint16(32, 2, true); out.setUint16(34, 16, true);
  text(36, "data"); out.setUint32(40, samples.length * 2, true);
  samples.forEach((s, i) => out.setInt16(44 + i * 2, Math.max(-1, Math.min(1, s)) * 32767, true));
  return out.buffer;
}

/** Averages down to 16 kHz, which also removes what the lower rate can't hold. */
function downsample(samples: Float32Array, from: number): Float32Array {
  if (from === RATE) return samples;
  const step = from / RATE;
  const out = new Float32Array(Math.floor(samples.length / step));
  for (let i = 0; i < out.length; i++) {
    const a = Math.floor(i * step);
    const b = Math.max(a + 1, Math.floor((i + 1) * step));
    let sum = 0;
    for (let j = a; j < b && j < samples.length; j++) sum += samples[j];
    out[i] = sum / (b - a);
  }
  return out;
}

export type EarState = "off" | "listening" | "hearing";

/** The microphone. Stops by itself when the speaker does. */
export class Ear {
  readonly state = signal<EarState>("off");
  readonly level = signal(0);
  private stream?: MediaStream;
  private node?: AudioWorkletNode;
  private source?: MediaStreamAudioSourceNode;
  private parts: Float32Array[] = [];
  private floor = 0.006;
  private voiced = 0;
  private quiet = 0;
  private spoke = false;
  private started = 0;
  private hold = false;

  /** `keep` listens for one utterance after another. */
  constructor(private onSpeech: (wav: ArrayBuffer) => void, private onSilence: () => void, private base: string) {}

  static available() {
    return !!navigator.mediaDevices?.getUserMedia;
  }

  async start(keep = false) {
    this.hold = keep;
    if (this.state.value !== "off") return;
    const ctx = audioContext();
    this.stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1 } });
    await ctx.audioWorklet.addModule(`${this.base}recorder.js`);
    this.source = ctx.createMediaStreamSource(this.stream);
    this.node = new AudioWorkletNode(ctx, "openbot-recorder", { numberOfOutputs: 0 });
    this.node.port.onmessage = (e) => this.take(e.data);
    this.source.connect(this.node);
    this.reset();
    this.state.value = "listening";
  }

  private reset() {
    this.parts = [];
    this.voiced = this.quiet = 0;
    this.spoke = false;
    this.started = performance.now();
  }

  private take(block: Float32Array) {
    if (this.state.value === "off") return;
    const rate = audioContext().sampleRate;
    const seconds = block.length / rate;
    const loud = Math.sqrt(block.reduce((s, v) => s + v * v, 0) / block.length);
    this.level.value = this.level.value * 0.8 + Math.min(1, loud * 8) * 0.2;
    // The background level follows quiet moments quickly and loud ones slowly.
    this.floor += (loud - this.floor) * (loud < this.floor ? 0.1 : this.spoke ? 0.0002 : 0.002);
    const talking = loud > Math.max(0.008, this.floor * 2.6);
    this.parts.push(block);
    if (talking) {
      this.voiced += seconds;
      this.quiet = 0;
      if (this.voiced > 0.12 && !this.spoke) {
        this.spoke = true;
        this.state.value = "hearing";
      }
    } else {
      this.quiet += seconds;
      if (!this.spoke) this.voiced = Math.max(0, this.voiced - seconds);
    }
    const total = this.parts.length * seconds;
    // Before anyone speaks, keep only the last moment, so the first syllable isn't lost.
    if (!this.spoke && total > 0.6) this.parts.shift();
    if (this.spoke && (this.quiet > 0.9 || total > 28)) this.finish();
    else if (!this.spoke && !this.hold && performance.now() - this.started > 8000) {
      this.stop();
      this.onSilence();
    }
  }

  /** Ends the utterance now, as when the button is let go. */
  finish() {
    if (this.state.value === "off") return;
    const all = new Float32Array(this.parts.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const p of this.parts) { all.set(p, at); at += p.length; }
    const spoke = this.spoke;
    const rate = audioContext().sampleRate;
    if (this.hold) {
      this.reset();
      this.state.value = "listening";
    } else {
      this.stop();
    }
    if (spoke) this.onSpeech(wav(downsample(all, rate)));
    else this.onSilence();
  }

  stop() {
    this.state.value = "off";
    this.level.value = 0;
    this.node?.disconnect();
    this.source?.disconnect();
    this.stream?.getTracks().forEach((t) => t.stop());
    this.node = this.source = this.stream = undefined;
  }
}
