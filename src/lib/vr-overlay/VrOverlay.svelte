<script lang="ts">
  import { onMount } from 'svelte';
  import { fade, fly, scale } from 'svelte/transition';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import type { UnlistenFn } from '@tauri-apps/api/event';
  import Camera from '@lucide/svelte/icons/camera';
  import Loader2 from '@lucide/svelte/icons/loader-2';
  import Maximize2 from '@lucide/svelte/icons/maximize-2';
  import Minimize2 from '@lucide/svelte/icons/minimize-2';
  import Mic from '@lucide/svelte/icons/mic';
  import Sparkles from '@lucide/svelte/icons/sparkles';
  import X from '@lucide/svelte/icons/x';
  import DOMPurify from 'dompurify';
  import { marked } from 'marked';
  import PhotoSwipe from 'photoswipe';
  import PhotoSwipeLightbox from 'photoswipe/lightbox';
  import { Button } from '$lib/components/ui/button/index.js';
  import { copy, setCopyLocale } from '$lib/copy.svelte';
  import character from './character.webp';
  import {
    overlayApi,
    overlayError,
    type OverlayCapture,
    type OverlayError,
    type OverlaySettingsPayload,
    type OverlayStatus,
  } from './api';
  import { VoiceEngine, type VoiceSegment } from './audio';

  type LocalPhase =
    | 'idle'
    | 'preparing'
    | 'recording'
    | 'triggered'
    | 'transcribing'
    | 'capturing';

  type CardKind = 'answer' | 'error' | 'info' | 'status';

  interface CardView {
    kind: CardKind;
    text: string;
    loading: boolean;
    streaming: boolean;
  }

  type TurnPhase = 'thinking' | 'streaming' | 'done' | 'error';

  interface Turn {
    id: number;
    question: string;
    answer: string;
    phase: TurnPhase;
    pending: boolean;
    empty: boolean;
    image: OverlayCapture | null;
  }

  const EMPTY_STATUS: OverlayStatus = {
    connected: false,
    connecting: false,
    voice_ready: false,
    allow_images: false,
    phase: 'idle',
    question: '',
    answer: '',
    error: '',
    error_code: '',
    empty: false,
    stopped: false,
    pending: false,
    session_id: null,
    workspace_id: null,
    updated_at: 0,
  };

  let booted = $state(false);
  let status = $state<OverlayStatus>({ ...EMPTY_STATUS });
  let localPhase = $state<LocalPhase>('idle');
  let notice = $state<{ text: string; kind: 'info' | 'error' } | null>(null);
  let level = $state(0);
  let micLabel = $state('');
  let language = $state<'zh' | 'en'>('zh');
  let delayCapture = $state(false);
  let micStarting = $state(false);
  let micBlocked = $state(false);
  let wakeState = $state<'loading' | 'ready' | 'unavailable'>('loading');
  let wakeWord = $state('大肥鱼');
  let wakeTokens = $state('d à f éi y ú');
  let wakeStreamPrimed = false;
  let avatarName = $state('');
  let avatarUrl = $state<string | null>(null);
  let screenshot = $state<OverlayCapture | null>(null);
  let theme = $state<'light' | 'dark'>('dark');
  let accent = $state('');
  let reduceMotion = $state(false);
  let collapsed = $state(false);
  let collapsedBusy = $state(false);
  let themeEventSeen = false;
  let accentEventSeen = false;
  let turns = $state<Turn[]>([]);
  let turnSeq = 1;
  let conversationSeq = 0;
  let askPending = $state(false);
  let answerView = $state<HTMLDivElement | null>(null);
  let hudViewport = $state<HTMLDivElement | null>(null);
  let lastTurnSignature = '';

  let engine: VoiceEngine | null = null;
  let engineStarting: Promise<boolean> | null = null;
  let wakeQueue: string[] = [];
  let wakeProcessing = false;
  let wakeRetryUsed = false;
  let commandOrigin: 'manual' | 'wake' | null = null;
  let manualStarting = false;
  let manualCancelled = false;
  let statusEventSeen = false;
  let destroyed = false;
  let listenRevision = 0;
  let pointerId: number | null = null;
  let noticeTimer: ReturnType<typeof setTimeout> | null = null;
  let activeLightbox: PhotoSwipeLightbox | null = null;

  DOMPurify.addHook('afterSanitizeAttributes', (node) => {
    if (node.tagName === 'A') {
      node.removeAttribute('href');
      node.removeAttribute('target');
    }
  });

  function renderAnswerMarkdown(text: string): string {
    try {
      const html = marked.parse(text, { async: false, gfm: true, breaks: true }) as string;
      return DOMPurify.sanitize(html, {
        USE_PROFILES: { html: true },
        FORBID_TAGS: [
          'img',
          'iframe',
          'video',
          'audio',
          'style',
          'form',
          'input',
          'button',
          'textarea',
          'select',
        ],
        FORBID_ATTR: ['style'],
      });
    } catch {
      return '';
    }
  }

  const WAKE_PUNCTUATION = /^[\s，。！？、,.!?;；:：…~～-]+/u;

  function stopTimer(): void {
    if (noticeTimer) {
      clearTimeout(noticeTimer);
      noticeTimer = null;
    }
  }

  function clearNotice(): void {
    stopTimer();
    notice = null;
  }

  function motionDuration(duration: number): number {
    return reduceMotion ? 0 : duration;
  }

  function flash(text: string, timeout = 1800): void {
    stopTimer();
    notice = { text, kind: 'info' };
    noticeTimer = setTimeout(() => {
      notice = null;
      noticeTimer = null;
    }, timeout);
  }

  function errorCopy(error: OverlayError): string {
    const source = error.code;
    if (source === 'remote-not-connected') return copy.vrOverlay.remoteNotConnected;
    if (source === 'voice-not-ready') return copy.vrOverlay.voiceUnavailable;
    if (source === 'connection-lost') return copy.vrOverlay.disconnected;
    if (source === 'connect-failed') return copy.vrOverlay.connectFailed;
    if (source === 'disconnected') return copy.vrOverlay.disconnected;
    if (source === 'capture-failed') return copy.vrOverlay.captureFailed;
    if (source === 'capture-disabled') return copy.vrOverlay.captureDisabled;
    if (source === 'upload-failed') return copy.vrOverlay.uploadFailed;
    if (source === 'image-not-allowed') return copy.vrOverlay.imageNotAllowed;
    if (source === 'too-large' || source === 'question-too-long') return copy.vrOverlay.tooLarge;
    if (source === 'transcribe-failed' || source === 'remote-unreachable') return copy.vrOverlay.transcribeFailed;
    if (source === 'unauthorized') return copy.vrOverlay.unauthorized;
    if (source === 'speech-empty' || source === 'empty-question') return copy.vrOverlay.emptySpeech;
    if (source === 'microphone-denied' || source === 'microphone-unsupported') {
      return copy.vrOverlay.micDenied;
    }
    if (source === 'microphone-busy' || source === 'microphone-lost') {
      return copy.vrOverlay.micBusy;
    }
    if (source === 'microphone-unavailable') return copy.vrOverlay.micDenied;
    if (source === 'wake-model-unavailable') return copy.vrOverlay.wakeUnavailable;
    if (source === 'canceled') return copy.vrOverlay.canceled;
    return copy.vrOverlay.genericError;
  }

  function setError(value: unknown): void {
    clearNotice();
    const resolved = overlayError(value);
    notice = { text: errorCopy(resolved), kind: 'error' };
    void overlayApi.log(`错误 ${resolved.code || 'unknown'}: ${resolved.message}`.slice(0, 300));
  }

  function setErrorCode(code: string): void {
    setError({ code, message: '' });
  }

  function dismissStatusCard(): void {
    if (notice) clearNotice();
  }

  function removeScreenshot(): void {
    screenshot = null;
  }

  function isCaptureActive(): boolean {
    return localPhase === 'recording' || localPhase === 'triggered';
  }

  function isBusyPhase(): boolean {
    return (
      status.phase === 'thinking' ||
      status.phase === 'streaming' ||
      localPhase === 'preparing' ||
      localPhase === 'transcribing' ||
      localPhase === 'capturing'
    );
  }

  let canWakeNow = $derived(
    status.connected &&
      status.voice_ready &&
      !isBusyPhase() &&
      !status.pending &&
      !collapsed &&
      localPhase === 'idle' &&
      wakeState === 'ready',
  );

  let canUseVoice = $derived(
    status.connected &&
      status.voice_ready &&
      !status.pending &&
      !collapsed &&
      !isBusyPhase() &&
      localPhase === 'idle',
  );

  let canUseCamera = $derived(
    screenshot !== null ||
      (status.connected &&
        status.allow_images &&
        !collapsed &&
        !isBusyPhase() &&
        localPhase === 'idle'),
  );

  function turnPhaseFromStatus(snapshot: OverlayStatus): TurnPhase {
    if (snapshot.phase === 'error') return 'error';
    if (
      (snapshot.error_code === 'remote-error' || snapshot.error_code === 'quickqa-error') &&
      !snapshot.answer &&
      snapshot.phase !== 'streaming'
    ) {
      return 'error';
    }
    if (snapshot.phase === 'streaming') return 'streaming';
    if (snapshot.phase === 'done') return 'done';
    return 'thinking';
  }

  function appendTurnFromStatus(
    requestedQuestion: string,
    image: OverlayCapture | null = null,
  ): void {
    const hostQuestion = status.question.trim();
    const question = (requestedQuestion || hostQuestion).trim();
    if (!question) return;
    const matches = hostQuestion === question;
    const next: Turn = {
      id: turnSeq++,
      question,
      answer: matches ? status.answer : '',
      phase: matches ? turnPhaseFromStatus(status) : 'thinking',
      pending: matches ? status.pending : false,
      empty: matches ? status.empty : false,
      image,
    };
    turns = [...turns, next];
  }

  function seedTurnFromStatus(): void {
    if (turns.length) return;
    const question = status.question.trim();
    if (!question || status.phase === 'idle') return;
    turns = [
      {
        id: turnSeq++,
        question,
        answer: status.answer,
        phase: turnPhaseFromStatus(status),
        pending: status.pending,
        empty: status.empty,
        image: null,
      },
    ];
  }

  function bindAnswerView(node: HTMLDivElement, active: boolean) {
    if (active) answerView = node;
    return {
      update(next: boolean) {
        if (next && answerView !== node) answerView = node;
      },
      destroy() {
        if (answerView === node) answerView = null;
      },
    };
  }

  function resetConversation(): void {
    if (isCaptureActive()) cancelCurrentCapture();
    conversationSeq += 1;
    turns = [];
    answerView = null;
    lastTurnSignature = '';
    void overlayApi.reset().catch(() => {});
  }

  let statusCard = $derived.by((): CardView | null => {
    if (localPhase === 'preparing') {
      return { kind: 'status', text: copy.vrOverlay.preparing, loading: true, streaming: false };
    }
    if (localPhase === 'transcribing') {
      return {
        kind: 'status',
        text: copy.vrOverlay.transcribing,
        loading: true,
        streaming: false,
      };
    }
    if (localPhase === 'capturing') {
      return {
        kind: 'status',
        text: delayCapture ? copy.vrOverlay.capturingDelayed : copy.vrOverlay.capturing,
        loading: true,
        streaming: false,
      };
    }
    if (localPhase === 'triggered' || localPhase === 'recording') {
      return {
        kind: 'status',
        text: localPhase === 'recording' ? copy.vrOverlay.listening : copy.vrOverlay.talking,
        loading: false,
        streaming: false,
      };
    }
    if (notice) {
      return {
        kind: notice.kind === 'error' ? 'error' : 'info',
        text: notice.text,
        loading: false,
        streaming: false,
      };
    }
    if (!status.connected) {
      if (status.connecting) {
        return { kind: 'status', text: copy.vrOverlay.connecting, loading: true, streaming: false };
      }
      if (status.error_code === 'disconnected' || !status.error_code) {
        return { kind: 'status', text: copy.vrOverlay.disconnected, loading: true, streaming: false };
      }
      return {
        kind: 'error',
        text: errorCopy({ code: status.error_code, message: status.error }),
        loading: false,
        streaming: false,
      };
    }
    if (
      (status.error_code === 'remote-error' || status.error_code === 'quickqa-error') &&
      turns.length === 0
    ) {
      return { kind: 'error', text: copy.vrOverlay.genericError, loading: false, streaming: false };
    }
    return null;
  });

  // The active turn is always the last one; status updates replace only that
  // turn, while earlier turns stay visible as history.
  $effect(() => {
    // Read the reactive sources before the early return. Returning before
    // touching status/turns would drop them as dependencies and the turn would
    // stay on "thinking" forever after a voice ask.
    const snapshot = status;
    const currentTurns = turns;
    const pendingAsk = askPending;
    if (pendingAsk) return;
    const question = snapshot.question.trim();
    if (!question) return;
    const last = currentTurns[currentTurns.length - 1];
    if (!last || last.question !== question) return;
    const phase = turnPhaseFromStatus(snapshot);
    if (
      last.answer === snapshot.answer &&
      last.phase === phase &&
      last.pending === snapshot.pending &&
      last.empty === snapshot.empty
    ) {
      return;
    }
    turns = [
      ...currentTurns.slice(0, -1),
      {
        ...last,
        answer: snapshot.answer,
        phase,
        pending: snapshot.pending,
        empty: snapshot.empty,
      },
    ];
  });

  // New turns and phase changes should be visible. The HUD scrolls as a whole;
  // each answer body keeps its own scroll when the answer itself is long.
  $effect(() => {
    const count = turns.length;
    const last = turns[turns.length - 1];
    const statusKey = statusCard ? `${statusCard.kind}:${statusCard.text}` : '';
    const signature = last ? `${count}:${last.id}:${last.phase}:${statusKey}` : '';
    const viewport = hudViewport;
    if (!signature) {
      lastTurnSignature = '';
      return;
    }
    if (!viewport || signature === lastTurnSignature) return;
    lastTurnSignature = signature;
    requestAnimationFrame(() => {
      if (hudViewport) hudViewport.scrollTop = hudViewport.scrollHeight;
    });
  });

  // Keep the streaming answer body pinned to its own bottom.
  $effect(() => {
    const last = turns[turns.length - 1];
    if (!last || !last.answer || last.phase !== 'streaming' || !answerView) return;
    queueMicrotask(() => {
      if (!answerView) return;
      answerView.scrollTop = answerView.scrollHeight;
    });
  });

  let wakeChip = $derived.by((): string | null => {
    if (statusCard || turns.length || collapsed) return null;
    if (!status.connected) return null;
    if (!status.voice_ready) return copy.vrOverlay.voiceUnavailable;
    if (micStarting) return copy.vrOverlay.preparing;
    if (micBlocked) return copy.vrOverlay.wakeUnavailable;
    if (wakeState === 'loading') return copy.vrOverlay.wakePreparing;
    if (wakeState === 'unavailable') return copy.vrOverlay.wakeUnavailable;
    return copy.vrOverlay.wakeIdle.replace('{word}', wakeWord);
  });

  let wakeChipLoading = $derived(
    micStarting || wakeState === 'loading',
  );

  let avatarAccent = $derived(
    accent || (theme === 'light' ? '#3457d5' : '#7d96ff'),
  );

  $effect(() => {
    if (status.phase === 'thinking') {
      clearNotice();
    }
  });

  $effect(() => {
    const connected = status.connected;
    const voiceReady = status.voice_ready;
    const phase = status.phase;
    const local = localPhase;
    const wakeReady = wakeState === 'ready';
    const pending = status.pending;
    const isCollapsed = collapsed;
    void syncListening(connected, voiceReady, phase, local, wakeReady, pending, isCollapsed);
  });

  async function ensureEngine(): Promise<boolean> {
    if (!engine) return false;
    if (engine.isRunning) return true;
    if (engineStarting) return engineStarting;
    micStarting = true;
    engineStarting = (async () => {
      try {
        await engine!.start(micLabel);
        micBlocked = false;
        micStarting = false;
        return engine!.isRunning;
      } catch (error) {
        micStarting = false;
        const code = error instanceof Error ? error.message : 'microphone-error';
        micBlocked = code === 'microphone-denied' || code === 'microphone-unsupported';
        setErrorCode(code);
        return false;
      } finally {
        engineStarting = null;
      }
    })();
    return engineStarting;
  }

  async function syncListening(
    connected: boolean,
    voiceReady: boolean,
    phase: string,
    local: LocalPhase,
    wakeReady: boolean,
    pending: boolean,
    isCollapsed: boolean,
  ): Promise<void> {
    const revision = ++listenRevision;
    if (isCollapsed) {
      engine?.stop();
      wakeQueue = [];
      wakeStreamPrimed = false;
      return;
    }
    if (manualStarting) return;
    if (local === 'preparing' || local === 'recording' || local === 'triggered') return;
    if (!connected || !voiceReady) {
      engine?.stop();
      wakeQueue = [];
      wakeStreamPrimed = false;
      return;
    }
    if (pending) {
      engine?.pause();
      wakeQueue = [];
      wakeStreamPrimed = false;
      return;
    }
    if (phase === 'thinking' || phase === 'streaming' || local === 'transcribing' || local === 'capturing') {
      engine?.pause();
      wakeQueue = [];
      wakeStreamPrimed = false;
      return;
    }
    if (!wakeReady || micBlocked) {
      engine?.pause();
      wakeStreamPrimed = false;
      return;
    }
    if (!engine?.isRunning) {
      const started = await ensureEngine();
      if (!started || revision !== listenRevision) return;
    }
    if (!canWakeNow) return;
    if (!wakeStreamPrimed) {
      try {
        await overlayApi.resetWake();
      } catch (error) {
        if (destroyed) return;
        void overlayApi.log(
          `唤醒词重置失败: ${overlayError(error).code || 'unknown'}`.slice(0, 300),
        );
      }
      if (revision !== listenRevision || !canWakeNow) return;
      wakeStreamPrimed = true;
    }
    engine?.resumeWake();
  }

  function encodeWakeChunk(samples: Float32Array): string {
    const bytes = new Uint8Array(samples.length * 2);
    const view = new DataView(bytes.buffer);
    for (let index = 0; index < samples.length; index += 1) {
      const sample = Math.max(-1, Math.min(1, samples[index] ?? 0));
      view.setInt16(
        index * 2,
        sample < 0 ? sample * 0x8000 : sample * 0x7fff,
        true,
      );
    }
    let binary = '';
    const block = 0x8000;
    for (let offset = 0; offset < bytes.length; offset += block) {
      binary += String.fromCharCode(...bytes.subarray(offset, offset + block));
    }
    return btoa(binary);
  }

  function queueWakeAudio(samples: Float32Array, _sampleRate: number): void {
    if (!canWakeNow || !wakeStreamPrimed) return;
    wakeQueue.push(encodeWakeChunk(samples));
    if (wakeQueue.length > 24) {
      wakeQueue.splice(0, wakeQueue.length - 24);
    }
    void pumpWake();
  }

  async function pumpWake(): Promise<void> {
    if (wakeProcessing) return;
    wakeProcessing = true;
    try {
      while (wakeQueue.length) {
        if (!canWakeNow) {
          wakeQueue = [];
          break;
        }
        const chunk = wakeQueue.shift();
        if (!chunk) continue;
        const hit = await overlayApi.wakeAudio(chunk);
        if (hit) {
          wakeQueue = [];
          wakeStreamPrimed = false;
          await handleWakeDetected();
          break;
        }
      }
    } catch (error) {
      if (destroyed) return;
      const code = overlayError(error).code;
      void overlayApi.log(`唤醒词处理失败: ${code || 'unknown'}`.slice(0, 300));
      wakeQueue = [];
      wakeStreamPrimed = false;
      if (!wakeRetryUsed) {
        wakeRetryUsed = true;
        wakeState = 'loading';
        window.setTimeout(() => {
          if (!destroyed) void loadWakeModel();
        }, 800);
      } else {
        wakeState = 'unavailable';
      }
    } finally {
      wakeProcessing = false;
    }
    if (wakeQueue.length && canWakeNow) void pumpWake();
  }

  async function handleWakeDetected(): Promise<void> {
    if (!canWakeNow || collapsed || destroyed) return;
    const started = await ensureEngine();
    if (!started || !engine) return;
    if (!canWakeNow) return;
    clearNotice();
    commandOrigin = 'wake';
    localPhase = 'triggered';
    engine.playCue('wake');
    try {
      engine.beginCommand();
      void overlayApi.log('唤醒词已触发');
    } catch {
      localPhase = 'idle';
      commandOrigin = null;
      setErrorCode('microphone-error');
    }
  }

  function beginPointerTracking(id: number): void {
    pointerId = id;
    window.addEventListener('pointerup', onWindowPointerUp, true);
    window.addEventListener('pointercancel', onWindowPointerCancel, true);
  }

  function endPointerTracking(): void {
    pointerId = null;
    window.removeEventListener('pointerup', onWindowPointerUp, true);
    window.removeEventListener('pointercancel', onWindowPointerCancel, true);
  }

  function onWindowPointerUp(event: PointerEvent): void {
    if (pointerId === null || event.pointerId !== pointerId) return;
    if (manualStarting) {
      manualStarting = false;
      manualCancelled = true;
      endPointerTracking();
      if (localPhase === 'preparing') localPhase = 'idle';
      return;
    }
    endPointerTracking();
    if (localPhase === 'recording') engine?.endManual();
  }

  function onWindowPointerCancel(event: PointerEvent): void {
    if (pointerId === null || event.pointerId !== pointerId) return;
    if (manualStarting) {
      manualStarting = false;
      manualCancelled = true;
      endPointerTracking();
      if (localPhase === 'preparing') localPhase = 'idle';
      return;
    }
    endPointerTracking();
    if (localPhase === 'recording') cancelCurrentCapture();
  }

  async function beginManual(event: PointerEvent): Promise<void> {
    if (event.pointerType === 'mouse' && event.button !== 0) return;
    if (!status.connected) {
      setErrorCode('remote-not-connected');
      return;
    }
    if (!status.voice_ready) {
      setErrorCode('voice-not-ready');
      return;
    }
    if (isBusyPhase() || localPhase !== 'idle' || collapsed) return;
    event.preventDefault();
    clearNotice();
    micBlocked = false;
    manualStarting = true;
    manualCancelled = false;
    beginPointerTracking(event.pointerId);
    if (!engine?.isRunning) localPhase = 'preparing';
    await engine?.resume();
    const started = await ensureEngine();
    if (manualCancelled || !manualStarting) {
      manualStarting = false;
      endPointerTracking();
      if (localPhase === 'preparing') localPhase = 'idle';
      return;
    }
    if (!started || !engine || !status.connected || !status.voice_ready) {
      manualStarting = false;
      endPointerTracking();
      if (localPhase === 'preparing') localPhase = 'idle';
      return;
    }
    commandOrigin = 'manual';
    try {
      engine.beginManual();
      localPhase = 'recording';
      manualStarting = false;
    } catch {
      manualStarting = false;
      commandOrigin = null;
      endPointerTracking();
      localPhase = 'idle';
      setErrorCode('microphone-error');
    }
  }

  function cancelCurrentCapture(): void {
    if (!isCaptureActive()) return;
    engine?.cancelCapture();
    engine?.playCue('cancel');
    localPhase = 'idle';
    commandOrigin = null;
    endPointerTracking();
    flash(copy.vrOverlay.canceled);
  }

  async function handleCommand(segment: VoiceSegment): Promise<void> {
    const seq = conversationSeq;
    const origin = commandOrigin;
    commandOrigin = null;
    if (localPhase !== 'recording' && localPhase !== 'triggered') return;
    localPhase = 'transcribing';
    endPointerTracking();

    const tooShort = segment.durationMs < 500 || segment.wav.size < 2000;
    const silentManual = origin === 'manual' && segment.voicedMs < 120 && segment.maxLevel < 0.06;
    if (tooShort || silentManual) {
      localPhase = 'idle';
      flash(tooShort ? copy.vrOverlay.tooShort : copy.vrOverlay.noSpeech);
      return;
    }

    try {
      const audio = await blobToBase64(segment.wav);
      let text = await overlayApi.transcribe(audio);
      if (origin === 'wake') text = stripWakeWord(text);
      if (!text.trim()) {
        localPhase = 'idle';
        flash(copy.vrOverlay.noSpeech);
        return;
      }
      const question = text.trim();
      const attached = screenshot;
      askPending = true;
      try {
        await overlayApi.ask(question, attached?.image_id ?? null);
      } finally {
        askPending = false;
      }
      if (seq !== conversationSeq) {
        localPhase = 'idle';
        return;
      }
      appendTurnFromStatus(question, attached);
      screenshot = null;
      localPhase = 'idle';
      clearNotice();
    } catch (error) {
      localPhase = 'idle';
      setError(error);
    }
  }

  function stripWakeWord(text: string): string {
    const word = wakeWord.trim();
    if (!word) return text.trim();
    const index = text.indexOf(word);
    if (index < 0 || index > 18) return text.trim();
    const rest = text.slice(index + word.length);
    return rest.replace(WAKE_PUNCTUATION, '').trim();
  }

  function blobToBase64(blob: Blob): Promise<string> {
    return new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => {
        const result = typeof reader.result === 'string' ? reader.result : '';
        const comma = result.indexOf(',');
        resolve(comma >= 0 ? result.slice(comma + 1) : '');
      };
      reader.onerror = () => reject(new Error('audio-read-failed'));
      reader.readAsDataURL(blob);
    });
  }

  async function takeScreenshot(): Promise<void> {
    if (!status.connected) {
      setErrorCode('remote-not-connected');
      return;
    }
    if (!status.allow_images) {
      setErrorCode('image-not-allowed');
      return;
    }
    if (isBusyPhase() || localPhase !== 'idle') return;
    clearNotice();
    localPhase = 'capturing';
    try {
      screenshot = await overlayApi.capture();
      localPhase = 'idle';
    } catch (error) {
      localPhase = 'idle';
      setError(error);
    }
  }

  function onCameraClick(): void {
    if (screenshot) {
      openPreview();
      return;
    }
    void takeScreenshot();
  }

  function openPreview(
    image: OverlayCapture | null = screenshot,
    caption = copy.vrOverlay.previewCaption,
  ): void {
    if (!image) return;
    engine?.pause();
    const lightbox = new PhotoSwipeLightbox({
      dataSource: [
        {
          src: image.preview,
          width: image.preview_width,
          height: image.preview_height,
          alt: caption,
        },
      ],
      pswpModule: PhotoSwipe,
      bgOpacity: 0.9,
      showHideAnimationType: 'fade',
      initialZoomLevel: 'fit',
      secondaryZoomLevel: 1.6,
      maxZoomLevel: 3,
      padding: { top: 6, bottom: 6, left: 6, right: 6 },
    });
    activeLightbox = lightbox;
    lightbox.on('close', () => {
      activeLightbox?.destroy();
      activeLightbox = null;
      void syncAfterLightbox();
    });
    try {
      lightbox.init();
      lightbox.loadAndOpen(0);
    } catch (error) {
      activeLightbox?.destroy();
      activeLightbox = null;
      void overlayApi.log(
        `截图预览打开失败: ${error instanceof Error ? error.message : String(error)}`.slice(0, 300),
      );
    }
  }

  async function syncAfterLightbox(): Promise<void> {
    if (!canWakeNow) return;
    await ensureEngine();
    try {
      await overlayApi.resetWake();
    } catch {
      /* The next listening cycle will try again. */
    }
    wakeStreamPrimed = true;
    engine?.resumeWake();
  }

  async function toggleCollapsed(): Promise<void> {
    if (collapsedBusy) return;
    if (isCaptureActive()) cancelCurrentCapture();
    const next = !collapsed;
    collapsedBusy = true;
    collapsed = next;
    try {
      await overlayApi.setCollapsed(next);
      if (next) {
        engine?.stop();
        wakeQueue = [];
      }
    } catch (error) {
      collapsed = !next;
      setError(error);
    } finally {
      collapsedBusy = false;
    }
  }

  async function startDrag(event: PointerEvent): Promise<void> {
    if (event.pointerType === 'mouse' && event.button !== 0) return;
    if (collapsed || localPhase === 'preparing') return;
    event.preventDefault();
    try {
      await getCurrentWindow().startDragging();
    } catch {
      /* A non-draggable environment should not break the overlay. */
    }
  }

  async function boot(): Promise<void> {
    const bootstrap = await overlayApi.bootstrap();
    if (destroyed) return;
    language = bootstrap.language === 'en' ? 'en' : 'zh';
    setCopyLocale(language);
    document.documentElement.lang = language === 'en' ? 'en' : 'zh-CN';
    if (!themeEventSeen) theme = bootstrap.theme === 'light' ? 'light' : 'dark';
    if (!accentEventSeen) accent = bootstrap.accent || '';
    reduceMotion = bootstrap.reduce_motion;
    if (!statusEventSeen) status = bootstrap.status;
    seedTurnFromStatus();
    micLabel = bootstrap.microphone_label;
    delayCapture = bootstrap.delay_vr_capture;
    wakeWord = bootstrap.wake_word || '大肥鱼';
    wakeTokens = bootstrap.wake_tokens || 'd à f éi y ú';
    booted = true;
    if (bootstrap.avatar) void loadAvatar(bootstrap.avatar);
    engine = new VoiceEngine({
      onLevel: (value) => {
        level = value;
      },
      onWakeAudio: (samples, sampleRate) => {
        queueWakeAudio(samples, sampleRate);
      },
      onCommand: (segment) => {
        void handleCommand(segment);
      },
      onError: (code) => {
        setErrorCode(code);
        micBlocked = true;
      },
    });
    void loadWakeModel();
  }

  async function loadWakeModel(): Promise<void> {
    try {
      wakeState = 'loading';
      await overlayApi.prepareWake();
      if (destroyed) return;
      wakeState = 'ready';
    } catch (error) {
      if (destroyed) return;
      const code = overlayError(error).code;
      void overlayApi.log(`唤醒词模型不可用: ${code || 'unknown'}`.slice(0, 300));
      wakeState = 'unavailable';
    }
  }

  async function loadAvatar(name: string): Promise<void> {
    avatarName = name;
    if (!name) {
      avatarUrl = null;
      return;
    }
    try {
      const url = await overlayApi.avatar();
      if (destroyed || avatarName !== name) return;
      avatarUrl = url || null;
    } catch {
      if (!destroyed && avatarName === name) avatarUrl = null;
    }
  }

  onMount(() => {
    let disposed = false;
    const unlisteners: UnlistenFn[] = [];

    void listen<OverlayStatus>('vr-overlay-status', (event) => {
      statusEventSeen = true;
      if (!disposed) {
        status = event.payload;
        if (!askPending) seedTurnFromStatus();
      }
    }).then((unlisten) => {
      if (disposed) unlisten();
      else unlisteners.push(unlisten);
    });

    void listen<string>('vr-overlay-theme', (event) => {
      themeEventSeen = true;
      if (!disposed) theme = event.payload === 'light' ? 'light' : 'dark';
    }).then((unlisten) => {
      if (disposed) unlisten();
      else unlisteners.push(unlisten);
    });

    void listen<string>('vr-overlay-accent', (event) => {
      accentEventSeen = true;
      if (!disposed) accent = event.payload || '';
    }).then((unlisten) => {
      if (disposed) unlisten();
      else unlisteners.push(unlisten);
    });

    void listen<OverlaySettingsPayload>('vr-overlay-settings', (event) => {
      if (disposed) return;
      const next = event.payload;
      const nextLanguage: 'zh' | 'en' = next.language === 'en' ? 'en' : 'zh';
      if (nextLanguage !== language) {
        language = nextLanguage;
        setCopyLocale(language);
        document.documentElement.lang = language === 'en' ? 'en' : 'zh-CN';
      }
      delayCapture = next.delay_vr_capture;
      reduceMotion = next.reduce_motion;
      if (next.wake_word !== wakeWord || next.wake_tokens !== wakeTokens) {
        wakeWord = next.wake_word || '大肥鱼';
        wakeTokens = next.wake_tokens || 'd à f éi y ú';
        wakeStreamPrimed = false;
        void syncListening(
          status.connected,
          status.voice_ready,
          status.phase,
          localPhase,
          wakeState === 'ready',
          status.pending,
          collapsed,
        );
      }
      if (next.avatar !== avatarName) {
        void loadAvatar(next.avatar);
      }
      if (next.microphone_label !== micLabel) {
        micLabel = next.microphone_label;
        if (engine?.isRunning) {
          engine.stop();
          micBlocked = false;
          void syncListening(
            status.connected,
            status.voice_ready,
            status.phase,
            localPhase,
            wakeState === 'ready',
            status.pending,
            collapsed,
          );
        }
      }
    }).then((unlisten) => {
      if (disposed) unlisten();
      else unlisteners.push(unlisten);
    });

    void boot().catch((error) => {
        if (disposed) return;
        booted = true;
        setError(error);
      });

    return () => {
      disposed = true;
      destroyed = true;
      for (const unlisten of unlisteners) unlisten();
      stopTimer();
      endPointerTracking();
      activeLightbox?.destroy();
      activeLightbox = null;
      engine?.stop();
      wakeQueue = [];
      void overlayApi.resetWake().catch(() => {});
    };
  });

</script>

{#if booted}
  <div
    class="overlay-root"
    class:collapsed
    class:theme-light={theme === 'light'}
    class:theme-dark={theme === 'dark'}
    class:reduce-motion={reduceMotion}
    style={`--level:${level.toFixed(3)}; --avatar-accent:${avatarAccent}`}
    aria-busy={localPhase === 'transcribing' || localPhase === 'capturing'}
  >
    {#if collapsed}
      <div class="collapsed-control" transition:fade={{ duration: motionDuration(140) }}>
        <Button
          variant="ghost"
          size="icon"
          class="hud-button collapsed-toggle"
          disabled={collapsedBusy}
          aria-label={copy.vrOverlay.expand}
          title={copy.vrOverlay.expand}
          onclick={toggleCollapsed}
        >
          {#if collapsedBusy}
            <Loader2 class="size-[20px] animate-spin" strokeWidth={2} />
          {:else}
            <Maximize2 class="size-[20px]" strokeWidth={2} />
          {/if}
        </Button>
      </div>
    {:else}
      <div class="hud-viewport" bind:this={hudViewport}>
        <div class="hud-stack">
        {#each turns as turn, index (turn.id)}
          <div
            class="turn-group"
            transition:fly={{ y: motionDuration(6), duration: motionDuration(180) }}
          >
            <div class="question-row" class:has-image={turn.image}>
              {#if turn.image}
                <Button
                  variant="ghost"
                  size="icon"
                  class="question-attachment"
                  aria-label={copy.vrOverlay.previewAttachment}
                  title={copy.vrOverlay.previewAttachment}
                  onclick={() => openPreview(turn.image, copy.vrOverlay.attachmentCaption)}
                >
                  <img src={turn.image.thumbnail} alt="" draggable="false" />
                </Button>
              {/if}
              <div class="question-bubble">
                <span>{turn.question}</span>
              </div>
            </div>
            <div
              class="hud-card answer-card"
              class:historical={index < turns.length - 1}
              class:latest={index === turns.length - 1}
              class:error={turn.phase === 'error'}
              class:pending={turn.pending && turn.phase === 'done'}
              aria-live="polite"
            >
              {#if index === turns.length - 1}
                <Button
                  variant="ghost"
                  size="icon"
                  class="card-close"
                  aria-label={copy.vrOverlay.closeConversation}
                  title={copy.vrOverlay.closeConversation}
                  onclick={resetConversation}
                >
                  <X class="size-[14px]" strokeWidth={2.4} />
                </Button>
              {/if}
              <div class="answer-body" use:bindAnswerView={index === turns.length - 1}>
                {#if turn.phase === 'error'}
                  <p class="answer-text error-text">{copy.vrOverlay.genericError}</p>
                {:else if turn.answer}
                  <div class="answer-markdown">{@html renderAnswerMarkdown(turn.answer)}</div>
                  {#if turn.phase === 'streaming'}
                    <span class="stream-caret" aria-hidden="true"></span>
                  {/if}
                {:else if turn.phase === 'thinking'}
                  <p class="answer-text answer-loading">
                    <Loader2 class="answer-spinner size-[15px]" strokeWidth={2.1} />
                    <span>{copy.vrOverlay.thinking}</span>
                  </p>
                {:else if turn.phase === 'done' && turn.empty}
                  <p class="answer-text">{copy.vrOverlay.emptySpeech}</p>
                {:else}
                  <p class="answer-text">{copy.vrOverlay.thinking}</p>
                {/if}
              </div>
              {#if turn.answer && turn.phase !== 'error'}
                <div class="answer-meta">
                  <Sparkles class="size-[11px]" strokeWidth={2.2} />
                  <span>{copy.vrOverlay.answerLabel}</span>
                </div>
                {#if turn.pending && turn.phase === 'done'}
                  <p class="pending-note">{copy.vrOverlay.pendingHint}</p>
                {/if}
              {/if}
            </div>
          </div>
        {/each}

        {#if statusCard}
          <div
            class="hud-card answer-card"
            class:error={statusCard.kind === 'error'}
            class:status={statusCard.kind === 'status'}
            class:transient={true}
            aria-live="polite"
            transition:fly={{ y: motionDuration(6), duration: motionDuration(180) }}
          >
            {#if statusCard.kind !== 'status' && notice}
              <Button
                variant="ghost"
                size="icon"
                class="card-close"
                aria-label={copy.vrOverlay.closeAnswer}
                title={copy.vrOverlay.closeAnswer}
                onclick={dismissStatusCard}
              >
                <X class="size-[14px]" strokeWidth={2.4} />
              </Button>
            {/if}
            <div class="answer-body">
              <p
                class="answer-text"
                class:answer-loading={statusCard.loading}
                class:error-text={statusCard.kind === 'error'}
              >
                {#if statusCard.loading}
                  <Loader2 class="answer-spinner size-[15px]" strokeWidth={2.1} />
                {/if}
                <span>{statusCard.text}</span>
              </p>
            </div>
          </div>
        {/if}

        {#if wakeChip}
          <div
            class="wake-chip"
            title={copy.vrOverlay.wakeHint.replace('{word}', wakeWord)}
            transition:fly={{ y: motionDuration(4), duration: motionDuration(160) }}
          >
            {#if wakeChipLoading}
              <Loader2 class="size-[13px] animate-spin" strokeWidth={2.1} />
            {:else}
              <Mic class="size-[13px]" strokeWidth={2.1} />
            {/if}
            <span>{wakeChip}</span>
          </div>
        {/if}
        </div>
      </div>

      <div class="avatar-stage">
        <div
          class="avatar-shell"
          class:capturing={isCaptureActive()}
          role="button"
          tabindex="-1"
          aria-label={copy.vrOverlay.dragHint}
          title={copy.vrOverlay.dragHint}
          onpointerdown={startDrag}
          oncontextmenu={(event) => event.preventDefault()}
        >
          <span class="avatar-level-fill" aria-hidden="true"></span>
          <span class="avatar-disc">
            <img
              class:custom-avatar={avatarUrl !== null}
              src={avatarUrl ?? character}
              alt=""
              draggable="false"
            />
          </span>
        </div>

        {#if isCaptureActive()}
          <span
            class="cancel-float-wrap"
            transition:scale={{ duration: motionDuration(120), start: 0.82 }}
          >
            <Button
              variant="ghost"
              size="icon"
              class="hud-button cancel-button"
              aria-label={copy.vrOverlay.cancelWhileRecording}
              title={copy.vrOverlay.cancelWhileRecording}
              onpointerenter={() => {
                if (isCaptureActive()) cancelCurrentCapture();
              }}
              onclick={() => cancelCurrentCapture()}
            >
              <X class="size-[17px]" strokeWidth={2.5} />
            </Button>
          </span>
        {/if}

        <Button
          variant="ghost"
          size="icon"
          class="hud-button mic-button orbit-button orbit-left {isCaptureActive() ? 'active' : ''}"
          disabled={collapsedBusy || (!canUseVoice && localPhase !== 'recording')}
          aria-label={copy.vrOverlay.voice}
          title={!status.connected
            ? copy.vrOverlay.remoteNotConnected
            : !status.voice_ready
              ? copy.vrOverlay.voiceUnavailable
              : localPhase === 'recording'
                ? copy.vrOverlay.releaseToSend
                : copy.vrOverlay.holdToTalk}
          onpointerdown={beginManual}
          oncontextmenu={(event) => event.preventDefault()}
        >
          {#if micStarting || localPhase === 'transcribing'}
            <Loader2 class="size-[21px] animate-spin" strokeWidth={1.9} />
          {:else}
            <Mic class="size-[21px]" strokeWidth={1.9} />
          {/if}
        </Button>

        <div class="orbit-camera orbit-right">
          <Button
            variant="ghost"
            size="icon"
            class="hud-button camera-button {screenshot ? 'has-image' : ''}"
            disabled={collapsedBusy || !canUseCamera}
            aria-label={screenshot ? copy.vrOverlay.previewScreenshot : copy.vrOverlay.screenshot}
            title={screenshot
              ? copy.vrOverlay.previewScreenshot
              : status.allow_images
                ? copy.vrOverlay.screenshot
                : copy.vrOverlay.imageNotAllowed}
            onclick={onCameraClick}
          >
            {#if localPhase === 'capturing'}
              <Loader2 class="size-[21px] animate-spin" strokeWidth={1.9} />
            {:else if screenshot}
              <img class="camera-thumb" src={screenshot.thumbnail} alt="" draggable="false" />
            {:else}
              <Camera class="size-[21px]" strokeWidth={1.9} />
            {/if}
          </Button>
          {#if screenshot}
            <span
              class="screenshot-remove-wrap"
              transition:fade={{ duration: motionDuration(120) }}
            >
              <Button
                variant="ghost"
                size="icon"
                class="screenshot-remove"
                aria-label={copy.vrOverlay.previewRemove}
                title={copy.vrOverlay.previewRemove}
                onclick={removeScreenshot}
              >
                <X class="size-[11px]" strokeWidth={2.8} />
              </Button>
            </span>
          {/if}
        </div>

        <Button
          variant="ghost"
          size="icon"
          class="hud-button collapse-button orbit-button orbit-bottom"
          disabled={collapsedBusy}
          aria-label={copy.vrOverlay.collapse}
          title={copy.vrOverlay.collapse}
          onclick={toggleCollapsed}
        >
          {#if collapsedBusy}
            <Loader2 class="size-[20px] animate-spin" strokeWidth={2} />
          {:else}
            <Minimize2 class="size-[20px]" strokeWidth={2} />
          {/if}
        </Button>
      </div>
    {/if}
  </div>
{/if}
