/**
 * Local wake-phrase detection.
 *
 * Uses the Sherpa-ONNX keyword-spotting model bundled with the app. This is
 * deliberately only a trigger: it reports that the phrase was recognized, and
 * the actual question is recorded afterwards and sent to the remote speech
 * endpoint.
 */

import { createKeywordSpotter, type KeywordSpotter } from '@sherpaw/kws';
import { overlayApi } from './api';

const MODEL_DATA_URL = '/kws/preload.data';
const MODEL_METADATA_URL = '/kws/preload.js.metadata';

/**
 * Tokens come from the model's tokens.txt. Pinyin is split into an initial
 * and a final, so 大肥鱼 is d + à, f + éi, y + ú. The second match covers the
 * common “大飞鱼” mispronunciation without changing the label.
 */
const KEYWORDS = [
  {
    label: '大肥鱼',
    matches: [
      { tokens: ['d', 'à', 'f', 'éi', 'y', 'ú'] },
      { tokens: ['d', 'à', 'f', 'ēi', 'y', 'ú'] },
    ],
    threshold: 0.25,
  },
];

export interface WakeSpotter {
  process(samples: Float32Array, sampleRate: number): Promise<boolean>;
  reset(): Promise<void>;
  dispose(): void;
}

let pending: Promise<WakeSpotter> | null = null;

/** Drop the cached loader so a remounted overlay builds a fresh worker. */
export function releaseWakeSpotter(): void {
  pending = null;
}

export function loadWakeSpotter(): Promise<WakeSpotter> {
  if (!pending) {
    pending = createSpotter().catch((error) => {
      pending = null;
      void overlayApi.log(
        `唤醒词模型加载失败: ${error instanceof Error ? error.message : String(error)}`,
      );
      throw error;
    });
  }
  return pending;
}

async function createSpotter(): Promise<WakeSpotter> {
  const [dataResponse, metadataResponse] = await Promise.all([
    fetch(MODEL_DATA_URL, { cache: 'force-cache' }),
    fetch(MODEL_METADATA_URL, { cache: 'force-cache' }),
  ]);
  if (!dataResponse.ok || !metadataResponse.ok) {
    throw new Error('wake-model-unavailable');
  }
  const [data, metadata] = await Promise.all([
    dataResponse.arrayBuffer(),
    metadataResponse.json() as Promise<{
      files: Array<{ filename: string; start: number; end: number }>;
      remote_package_size: number;
    }>,
  ]);
  const spotter: KeywordSpotter = await createKeywordSpotter({
    model: {
      data: new Uint8Array(data),
      metadata,
    },
    keywords: KEYWORDS,
    maxActivePaths: 4,
    maxPendingAudio: 2,
  });
  void overlayApi.log('唤醒词模型已就绪');
  return {
    async process(samples, sampleRate) {
      const detections = await spotter.processAudio(samples, sampleRate);
      return detections.length > 0;
    },
    async reset() {
      try {
        await spotter.reset();
      } catch {
        /* A reset failure must not stop the overlay. */
      }
    },
    dispose() {
      spotter.dispose();
    },
  };
}
