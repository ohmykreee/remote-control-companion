/**
 * Microphone capture for the standalone VR overlay.
 *
 * The engine keeps a small rolling pre-roll while it waits for the local
 * keyword spotter, then records a command until the voice goes quiet. It never
 * performs speech recognition itself; the recorded WAV is handed to the remote
 * page's speech endpoint after the capture ends.
 */

export interface VoiceSegment {
  wav: Blob;
  durationMs: number;
  voicedMs: number;
  maxLevel: number;
}

export type VoiceMode = 'off' | 'wake' | 'command' | 'manual' | 'paused';

export interface VoiceEngineCallbacks {
  onLevel(level: number): void;
  onWakeAudio(samples: Float32Array, sampleRate: number): void;
  onCommand(segment: VoiceSegment): void;
  onError(code: string): void;
}

const TARGET_RATE = 16_000;
const PRE_ROLL_SECONDS = 1.2;
const KWS_CHUNK_SAMPLES = 1_600;
const COMMAND_SILENCE_MS = 1_100;
const COMMAND_MAX_MS = 20_000;
const COMMAND_EMPTY_TIMEOUT_MS = 6_000;
const MIN_COMMAND_MS = 450;
const LEVEL_EMIT_MS = 50;

function rms(samples: Float32Array): number {
  if (samples.length === 0) return 0;
  let sum = 0;
  for (const sample of samples) sum += sample * sample;
  return Math.sqrt(sum / samples.length);
}

function flatten(frames: Float32Array[]): Float32Array {
  const length = frames.reduce((total, frame) => total + frame.length, 0);
  const result = new Float32Array(length);
  let offset = 0;
  for (const frame of frames) {
    result.set(frame, offset);
    offset += frame.length;
  }
  return result;
}

function writeAscii(view: DataView, offset: number, text: string): void {
  for (let index = 0; index < text.length; index += 1) {
    view.setUint8(offset + index, text.charCodeAt(index));
  }
}

function resample(samples: Float32Array, sourceRate: number, targetRate: number): Float32Array {
  if (sourceRate === targetRate || samples.length === 0) return samples;
  const ratio = sourceRate / targetRate;
  const length = Math.max(1, Math.round(samples.length / ratio));
  const result = new Float32Array(length);
  for (let index = 0; index < length; index += 1) {
    const start = Math.floor(index * ratio);
    const end = Math.max(start + 1, Math.floor((index + 1) * ratio));
    let sum = 0;
    let count = 0;
    for (let source = start; source < end && source < samples.length; source += 1) {
      sum += samples[source];
      count += 1;
    }
    result[index] = count > 0 ? sum / count : 0;
  }
  return result;
}

function encodeWav(samples: Float32Array, sampleRate = TARGET_RATE): Blob {
  const buffer = new ArrayBuffer(44 + samples.length * 2);
  const view = new DataView(buffer);
  writeAscii(view, 0, 'RIFF');
  view.setUint32(4, 36 + samples.length * 2, true);
  writeAscii(view, 8, 'WAVE');
  writeAscii(view, 12, 'fmt ');
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  writeAscii(view, 36, 'data');
  view.setUint32(40, samples.length * 2, true);
  let offset = 44;
  for (const sample of samples) {
    const clamped = Math.max(-1, Math.min(1, sample));
    view.setInt16(offset, clamped < 0 ? clamped * 0x8000 : clamped * 0x7fff, true);
    offset += 2;
  }
  return new Blob([buffer], { type: 'audio/wav' });
}

function microphoneErrorCode(error: unknown): string {
  const name = typeof error === 'object' && error !== null
    ? String((error as { name?: unknown }).name ?? '')
    : '';
  if (name === 'NotAllowedError' || name === 'SecurityError') return 'microphone-denied';
  if (name === 'NotFoundError' || name === 'OverconstrainedError') return 'microphone-unavailable';
  if (name === 'NotReadableError' || name === 'AbortError') return 'microphone-busy';
  return 'microphone-error';
}

export class VoiceEngine {
  private callbacks: VoiceEngineCallbacks;
  private stream: MediaStream | null = null;
  private context: AudioContext | null = null;
  private source: MediaStreamAudioSourceNode | null = null;
  private processor: ScriptProcessorNode | null = null;
  private sink: GainNode | null = null;
  private running = false;
  private mode: VoiceMode = 'off';
  private sampleRate = TARGET_RATE;

  private preRoll: Float32Array[] = [];
  private preRollSamples = 0;
  private segmentFrames: Float32Array[] = [];
  private segmentSamples = 0;
  private kwsFrames: Float32Array[] = [];
  private kwsSamples = 0;

  private noiseFloor = 0.012;
  private level = 0;
  private lastLevelAt = 0;
  private voicedSamples = 0;
  private maxLevel = 0;
  private lastVoiceAt = 0;

  constructor(callbacks: VoiceEngineCallbacks) {
    this.callbacks = callbacks;
  }

  get isRunning(): boolean {
    return this.running;
  }

  get currentMode(): VoiceMode {
    return this.mode;
  }

  async start(deviceLabel: string): Promise<void> {
    if (this.running) return;
    if (!navigator.mediaDevices?.getUserMedia) {
      throw new Error('microphone-unsupported');
    }

    let stream: MediaStream;
    try {
      stream = await this.openStream(deviceLabel);
    } catch (error) {
      throw new Error(microphoneErrorCode(error));
    }

    const Ctor = globalThis.AudioContext
      ?? (globalThis as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!Ctor) {
      for (const track of stream.getTracks()) track.stop();
      throw new Error('audio-unsupported');
    }

    const context = new Ctor({ sampleRate: TARGET_RATE, latencyHint: 'interactive' });
    const source = context.createMediaStreamSource(stream);
    const processor = context.createScriptProcessor(1024, 1, 1);
    const sink = context.createGain();
    sink.gain.value = 0;
    source.connect(processor);
    processor.connect(sink);
    sink.connect(context.destination);

    this.stream = stream;
    this.context = context;
    this.source = source;
    this.processor = processor;
    this.sink = sink;
    this.sampleRate = context.sampleRate || TARGET_RATE;
    this.running = true;
    this.mode = 'paused';
    this.resetBuffers();

    processor.onaudioprocess = (event) => {
      const channel = event.inputBuffer.getChannelData(0);
      if (channel.length === 0) return;
      const frame = new Float32Array(channel.length);
      for (let index = 0; index < channel.length; index += 1) {
        const sample = channel[index];
        frame[index] = Number.isFinite(sample)
          ? Math.max(-1, Math.min(1, sample))
          : 0;
      }
      this.handleFrame(frame);
    };

    for (const track of stream.getAudioTracks()) {
      track.addEventListener('ended', () => {
        if (!this.running) return;
        this.callbacks.onError('microphone-lost');
        this.stop();
      });
    }

    try {
      await context.resume();
    } catch {
      // WebView2 normally allows this without a gesture; if the browser keeps
      // it suspended, the first pointer interaction retries through resume().
    }
  }


  /** A short local cue; "wake" is the rising two-note chime. */
  playCue(kind: 'wake' | 'cancel'): void {
    const context = this.context;
    if (!context) return;
    if (context.state === 'suspended') {
      void context.resume().catch(() => {});
    }
    const now = context.currentTime;
    const oscillator = context.createOscillator();
    const gain = context.createGain();
    oscillator.type = 'sine';
    if (kind === 'wake') {
      oscillator.frequency.setValueAtTime(740, now);
      oscillator.frequency.setValueAtTime(988, now + 0.09);
    } else {
      oscillator.frequency.setValueAtTime(420, now);
    }
    gain.gain.setValueAtTime(0.0001, now);
    gain.gain.exponentialRampToValueAtTime(0.1, now + 0.012);
    gain.gain.exponentialRampToValueAtTime(0.0001, now + 0.22);
    oscillator.connect(gain);
    gain.connect(context.destination);
    oscillator.start(now);
    oscillator.stop(now + 0.24);
  }

  async resume(): Promise<void> {
    if (this.context && this.context.state === 'suspended') {
      try {
        await this.context.resume();
      } catch {
        /* ignore */
      }
    }
  }

  stop(): void {
    this.running = false;
    this.mode = 'off';
    this.resetBuffers();
    if (this.processor) {
      this.processor.onaudioprocess = null;
      try {
        this.processor.disconnect();
      } catch {
        /* ignore */
      }
    }
    if (this.source) {
      try {
        this.source.disconnect();
      } catch {
        /* ignore */
      }
    }
    if (this.sink) {
      try {
        this.sink.disconnect();
      } catch {
        /* ignore */
      }
    }
    if (this.stream) {
      for (const track of this.stream.getTracks()) {
        try {
          track.stop();
        } catch {
          /* ignore */
        }
      }
    }
    if (this.context) {
      void this.context.close().catch(() => {});
    }
    this.stream = null;
    this.context = null;
    this.source = null;
    this.processor = null;
    this.sink = null;
    this.level = 0;
    this.callbacks.onLevel(0);
  }

  pause(): void {
    if (!this.running) return;
    this.mode = 'paused';
    this.resetBuffers();
    this.level = 0;
    this.callbacks.onLevel(0);
  }

  resumeWake(): void {
    if (!this.running) return;
    this.mode = 'wake';
    this.resetBuffers();
  }

  beginCommand(): void {
    if (!this.running) throw new Error('microphone-not-running');
    this.mode = 'command';
    this.startSegment(PRE_ROLL_SECONDS * 1000);
  }

  beginManual(): void {
    if (!this.running) throw new Error('microphone-not-running');
    this.mode = 'manual';
    // A short pre-roll keeps the first syllable without pulling in an entire
    // preceding sentence when the user presses the button deliberately.
    this.startSegment(250);
  }

  endManual(): void {
    if (this.mode !== 'manual') return;
    this.finishSegment();
  }

  cancelCapture(): void {
    if (this.mode !== 'manual' && this.mode !== 'command') return;
    this.mode = 'paused';
    this.segmentFrames = [];
    this.segmentSamples = 0;
    this.level = 0;
    this.callbacks.onLevel(0);
  }

  private async openStream(deviceLabel: string): Promise<MediaStream> {
    const constraints: MediaStreamConstraints = {
      video: false,
      audio: {
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
        channelCount: 1,
      },
    };
    let stream = await navigator.mediaDevices.getUserMedia(constraints);
    const wanted = deviceLabel.trim();
    if (!wanted) return stream;

    let devices: MediaDeviceInfo[] = [];
    try {
      devices = await navigator.mediaDevices.enumerateDevices();
    } catch {
      return stream;
    }
    const match = devices.find(
      (device) => device.kind === 'audioinput' && device.label === wanted,
    );
    if (!match) return stream;
    const current = stream.getAudioTracks()[0]?.label ?? '';
    if (current === wanted) return stream;

    for (const track of stream.getTracks()) track.stop();
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        video: false,
        audio: {
          echoCancellation: true,
          noiseSuppression: true,
          autoGainControl: true,
          channelCount: 1,
          deviceId: { exact: match.deviceId },
        },
      });
    } catch {
      stream = await navigator.mediaDevices.getUserMedia(constraints);
    }
    return stream;
  }

  private resetBuffers(): void {
    this.preRoll = [];
    this.preRollSamples = 0;
    this.segmentFrames = [];
    this.segmentSamples = 0;
    this.kwsFrames = [];
    this.kwsSamples = 0;
    this.voicedSamples = 0;
    this.maxLevel = 0;
    this.lastVoiceAt = 0;
  }

  private startSegment(preRollMs: number): void {
    let frames = preRollMs > 0 ? this.preRoll.slice() : [];
    let total = frames.reduce((sum, frame) => sum + frame.length, 0);
    const maxSamples = Math.round((preRollMs / 1000) * this.sampleRate);
    while (total > maxSamples && frames.length > 0) {
      const removed = frames.shift();
      if (!removed) break;
      total -= removed.length;
    }
    this.segmentFrames = frames;
    this.segmentSamples = total;
    this.preRoll = [];
    this.preRollSamples = 0;
    this.kwsFrames = [];
    this.kwsSamples = 0;
    this.voicedSamples = 0;
    this.maxLevel = 0;
    this.lastVoiceAt = performance.now();
  }

  private threshold(): number {
    return Math.max(0.06, Math.min(0.28, this.noiseFloor * 3));
  }

  private handleFrame(frame: Float32Array): void {
    if (!this.running || this.mode === 'off' || this.mode === 'paused') return;

    const level = Math.min(1, rms(frame) * 7);
    this.level = this.level * 0.55 + level * 0.45;
    this.emitLevel();

    if (this.mode === 'wake') {
      this.pushPreRoll(frame);
      this.pushKws(frame);
      if (level < this.threshold()) {
        this.noiseFloor = this.noiseFloor * 0.995 + level * 0.005;
      }
      return;
    }

    if (this.mode !== 'command' && this.mode !== 'manual') return;
    this.segmentFrames.push(frame);
    this.segmentSamples += frame.length;
    this.maxLevel = Math.max(this.maxLevel, level);

    const threshold = this.threshold();
    if (level > threshold) {
      this.voicedSamples += frame.length;
      this.lastVoiceAt = performance.now();
    } else {
      this.noiseFloor = this.noiseFloor * 0.995 + level * 0.005;
    }

    if (this.mode === 'manual') return;

    const durationMs = (this.segmentSamples / this.sampleRate) * 1000;
    const silentMs = performance.now() - this.lastVoiceAt;
    const voicedMs = (this.voicedSamples / this.sampleRate) * 1000;
    if (durationMs >= COMMAND_MAX_MS) {
      this.finishSegment();
      return;
    }
    if (
      durationMs >= MIN_COMMAND_MS &&
      silentMs >= COMMAND_SILENCE_MS &&
      (this.mode === 'command' || voicedMs >= 180)
    ) {
      this.finishSegment();
      return;
    }
    if (voicedMs < 20 && durationMs >= COMMAND_EMPTY_TIMEOUT_MS) {
      this.finishSegment();
    }
  }

  private addPreRoll(frame: Float32Array): void {
    this.preRoll.push(frame);
    this.preRollSamples += frame.length;
    const maxSamples = Math.round(PRE_ROLL_SECONDS * this.sampleRate);
    while (this.preRollSamples > maxSamples && this.preRoll.length > 0) {
      const removed = this.preRoll.shift();
      if (!removed) break;
      this.preRollSamples -= removed.length;
    }
  }

  private pushPreRoll(frame: Float32Array): void {
    this.addPreRoll(frame);
  }

  private pushKws(frame: Float32Array): void {
    this.kwsFrames.push(frame);
    this.kwsSamples += frame.length;
    if (this.kwsSamples < KWS_CHUNK_SAMPLES) return;
    const chunk = flatten(this.kwsFrames);
    this.kwsFrames = [];
    this.kwsSamples = 0;
    this.callbacks.onWakeAudio(chunk, this.sampleRate);
  }

  private emitLevel(): void {
    const now = performance.now();
    if (now - this.lastLevelAt < LEVEL_EMIT_MS) return;
    this.lastLevelAt = now;
    this.callbacks.onLevel(this.level);
  }

  private finishSegment(): void {
    const frames = this.segmentFrames;
    const samples = this.segmentSamples;
    const voicedSamples = this.voicedSamples;
    const maxLevel = this.maxLevel;
    this.segmentFrames = [];
    this.segmentSamples = 0;
    this.mode = 'paused';
    this.level = 0;
    this.callbacks.onLevel(0);

    const raw = flatten(frames);
    const resampled = resample(raw, this.sampleRate, TARGET_RATE);
    const wav = encodeWav(resampled, TARGET_RATE);
    const durationMs = (samples / this.sampleRate) * 1000;
    const voicedMs = (voicedSamples / this.sampleRate) * 1000;
    this.callbacks.onCommand({ wav, durationMs, voicedMs, maxLevel });
  }
}
