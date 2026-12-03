import { invoke } from '@tauri-apps/api/core';

export interface OverlayStatus {
  connected: boolean;
  connecting: boolean;
  voice_ready: boolean;
  allow_images: boolean;
  phase: 'idle' | 'thinking' | 'streaming' | 'done' | 'error' | string;
  question: string;
  answer: string;
  error: string;
  error_code: string;
  empty: boolean;
  stopped: boolean;
  pending: boolean;
  session_id: string | null;
  workspace_id: string | null;
  updated_at: number;
}

export interface OverlayBootstrap {
  language: 'zh' | 'en' | string;
  theme: 'light' | 'dark' | string;
  reduce_motion: boolean;
  microphone_label: string;
  delay_vr_capture: boolean;
  wake_word: string;
  wake_tokens: string;
  avatar: string;
  accent: string;
  status: OverlayStatus;
}

export interface OverlaySettingsPayload {
  language: 'zh' | 'en' | string;
  reduce_motion: boolean;
  microphone_label: string;
  delay_vr_capture: boolean;
  wake_word: string;
  wake_tokens: string;
  avatar: string;
}

export interface OverlayCapture {
  image_id: string;
  thumbnail: string;
  preview: string;
  preview_width: number;
  preview_height: number;
}

export interface OverlayError {
  code: string;
  message: string;
}

export function overlayError(value: unknown): OverlayError {
  if (typeof value === 'object' && value !== null) {
    const record = value as Record<string, unknown>;
    const code = typeof record.code === 'string' ? record.code : '';
    const message = typeof record.message === 'string' ? record.message : '';
    if (code || message) return { code: code || 'unknown', message };
  }
  if (typeof value === 'string' && value) {
    return { code: 'unknown', message: value };
  }
  return { code: 'unknown', message: '' };
}

export const overlayApi = {
  bootstrap: () => invoke<OverlayBootstrap>('get_vr_overlay_state'),
  ask: (text: string, imageId: string | null) =>
    invoke<void>('vr_overlay_ask', { text, imageId }),
  stop: () => invoke<void>('vr_overlay_stop'),
  reset: () => invoke<void>('vr_overlay_reset'),
  transcribe: (audio: string) => invoke<string>('vr_overlay_transcribe', { audio }),
  capture: () => invoke<OverlayCapture>('vr_overlay_capture'),
  prepareWake: () => invoke<void>('vr_overlay_wake_prepare'),
  wakeAudio: (audio: string) => invoke<boolean>('vr_overlay_wake_audio', { audio }),
  resetWake: () => invoke<void>('vr_overlay_wake_reset'),
  avatar: () => invoke<string | null>('vr_overlay_avatar'),
  setCollapsed: (collapsed: boolean) =>
    invoke<void>('vr_overlay_set_collapsed', { collapsed }),
  log: (message: string) => invoke<void>('vr_overlay_log', { message }).catch(() => {}),
};
