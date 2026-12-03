/**
 * Wake-word pinyin editing for the VR overlay settings.
 *
 * The on-device keyword model expects one token per initial and one token per
 * final, e.g. 大肥鱼 = `d à f éi y ú`. pinyin-pro resolves the default reading
 * (including polyphonic words such as 银行), and this module lets the user pick
 * a different polyphonic reading for each character. The initial, final and
 * tone are always derived from that reading; they are not edited separately.
 */

import { pinyin, polyphonic } from 'pinyin-pro';
import tokenFile from '../../../src-tauri/assets/kws/tokens.txt?raw';

export interface PinyinReading {
  pinyin: string;
  initial: string;
  final: string;
}

export interface WakeSyllable {
  char: string;
  initial: string;
  final: string;
  readings: PinyinReading[];
}

export interface WakeEditor {
  word: string;
  syllables: WakeSyllable[];
}

const KWS_TOKENS = new Set(
  tokenFile
    .split(/\r?\n/u)
    .map((line) => line.trim().split(/\s+/u)[0])
    .filter(Boolean),
);

const readingCache = new Map<string, PinyinReading[]>();

function toReading(value: {
  pinyin: string;
  initial: string;
  final: string;
}): PinyinReading {
  return {
    pinyin: value.pinyin,
    initial: value.initial,
    final: value.final,
  };
}

function isValidReading(reading: PinyinReading): boolean {
  return (
    (reading.initial === '' || KWS_TOKENS.has(reading.initial)) &&
    KWS_TOKENS.has(reading.final)
  );
}

function availableReadings(char: string): PinyinReading[] {
  const cached = readingCache.get(char);
  if (cached) return cached;

  const unique = new Map<string, PinyinReading>();
  const add = (items: Array<{ pinyin: string; initial: string; final: string }>) => {
    for (const item of items) {
      const reading = toReading(item);
      if (isValidReading(reading) && !unique.has(reading.pinyin)) {
        unique.set(reading.pinyin, reading);
      }
    }
  };

  try {
    const groups = polyphonic(char, { type: 'all' }) as unknown as Array<
      Array<{ pinyin: string; initial: string; final: string }>
    >;
    for (const group of groups) add(group);
  } catch {
    // Fall through to the plain reading below.
  }

  if (unique.size === 0) {
    try {
      add(pinyin(char, { type: 'all' }) as Array<{
        pinyin: string;
        initial: string;
        final: string;
      }>);
    } catch {
      // Leave the character without readings; the caller reports it.
    }
  }

  const readings = [...unique.values()];
  readingCache.set(char, readings);
  return readings;
}

function readingTokens(reading: PinyinReading): string[] {
  return reading.initial ? [reading.initial, reading.final] : [reading.final];
}

function contextReadings(word: string): PinyinReading[] {
  try {
    const result = pinyin(word, { type: 'all' }) as Array<{
      pinyin: string;
      initial: string;
      final: string;
    }>;
    return result.map(toReading);
  } catch {
    return [];
  }
}

/**
 * Map saved tokens back onto characters so a previously selected polyphonic
 * reading survives closing and reopening settings. Each character consumes
 * either `<final>` (zero initial) or `<initial> <final>` from the saved list.
 */
function parseSaved(
  chars: string[],
  readings: PinyinReading[][],
  savedTokens: string[],
): PinyinReading[] | null {
  const memo = new Map<string, PinyinReading[] | null>();
  const visit = (charIndex: number, tokenIndex: number): PinyinReading[] | null => {
    if (charIndex === chars.length) {
      return tokenIndex === savedTokens.length ? [] : null;
    }
    const key = `${charIndex}:${tokenIndex}`;
    if (memo.has(key)) return memo.get(key) ?? null;
    for (const reading of readings[charIndex] ?? []) {
      const tokens = readingTokens(reading);
      if (
        tokenIndex + tokens.length <= savedTokens.length &&
        tokens.every((token, offset) => savedTokens[tokenIndex + offset] === token)
      ) {
        const rest = visit(charIndex + 1, tokenIndex + tokens.length);
        if (rest) {
          const result = [reading, ...rest];
          memo.set(key, result);
          return result;
        }
      }
    }
    memo.set(key, null);
    return null;
  };
  return visit(0, 0);
}

function makeSyllable(
  char: string,
  readings: PinyinReading[],
  reading: PinyinReading,
): WakeSyllable {
  return {
    char,
    initial: reading.initial,
    final: reading.final,
    readings,
  };
}

export function buildWakeEditor(word: string, tokens: string): WakeEditor | null {
  const chars = [...word.trim()];
  if (chars.length === 0) return null;
  const contexts = contextReadings(word);
  const readings = chars.map((char, index) => {
    const available = availableReadings(char);
    const context = contexts[index];
    if (
      context &&
      isValidReading(context) &&
      !available.some((reading) => reading.pinyin === context.pinyin)
    ) {
      return [context, ...available];
    }
    return available;
  });
  if (readings.some((items) => items.length === 0)) return null;

  const saved = tokens.trim() ? tokens.trim().split(/\s+/u) : [];
  const parsed = parseSaved(chars, readings, saved);
  if (parsed) {
    return {
      word: chars.join(''),
      syllables: chars.map((char, index) => makeSyllable(char, readings[index], parsed[index])),
    };
  }

  const defaults: PinyinReading[] = [];
  for (let index = 0; index < chars.length; index += 1) {
    const context = contexts[index];
    const available = readings[index];
    const reading =
      (context && available.find((item) => item.pinyin === context.pinyin)) ??
      available[0];
    if (!reading) return null;
    defaults.push(reading);
  }
  return {
    word: chars.join(''),
    syllables: chars.map((char, index) => makeSyllable(char, readings[index], defaults[index])),
  };
}

export function tokensForEditor(editor: WakeEditor): string {
  const tokens: string[] = [];
  for (const syllable of editor.syllables) {
    if (syllable.initial) tokens.push(syllable.initial);
    tokens.push(syllable.final);
  }
  return tokens.join(' ');
}

export function setSyllableReading(
  editor: WakeEditor,
  index: number,
  pinyinValue: string,
): WakeEditor {
  const syllables = editor.syllables.map((syllable) => ({ ...syllable }));
  const target = syllables[index];
  const reading = target?.readings.find((item) => item.pinyin === pinyinValue);
  if (!target || !reading) return editor;
  target.initial = reading.initial;
  target.final = reading.final;
  return { ...editor, syllables };
}

export function hasMultipleReadings(syllable: WakeSyllable): boolean {
  return new Set(syllable.readings.map((reading) => reading.pinyin)).size > 1;
}
