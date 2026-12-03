/**
 * Wake-word editing for the VR overlay settings.
 *
 * The on-device keyword model is bilingual: Chinese is encoded as one token per
 * initial and one token per final (大肥鱼 = `d à f éi y ú`), while English is
 * encoded as ARPAbet phonemes (hey = `HH EY1`). pinyin-pro resolves the default
 * Chinese reading (including polyphonic words such as 银行) and this module lets
 * the user pick a different reading for each Chinese character. English words
 * come from the model's bundled `en.phone` lexicon and are shown read-only, as
 * IPA and as the exact phonemes used for detection.
 */

import { pinyin, polyphonic } from 'pinyin-pro';
import tokenFile from '../../../src-tauri/assets/kws/tokens.txt?raw';

export const MAX_WAKE_UNITS = 5;
export const MAX_WAKE_INPUT_CHARS = 96;

export interface PinyinReading {
  pinyin: string;
  initial: string;
  final: string;
}

export interface WakeChineseUnit {
  kind: 'zh';
  text: string;
  initial: string;
  final: string;
  readings: PinyinReading[];
}

export interface WakeEnglishUnit {
  kind: 'en';
  text: string;
  phonemes: string[];
  ipa: string;
}

export type WakeUnit = WakeChineseUnit | WakeEnglishUnit;

export interface WakeEditor {
  word: string;
  units: WakeUnit[];
  hasEnglish: boolean;
}

export type WakeErrorCode = 'empty' | 'invalid' | 'too-many' | 'unsupported';

export type WakeEditorResult =
  | { ok: true; editor: WakeEditor }
  | { ok: false; error: WakeErrorCode; word: string };

interface PhraseUnit {
  kind: 'zh' | 'en';
  text: string;
}

interface ParsedPhrase {
  units: PhraseUnit[];
  word: string;
  error: WakeErrorCode | null;
}

type DraftUnit =
  | {
      kind: 'zh';
      text: string;
      readings: PinyinReading[];
      context: PinyinReading | null;
    }
  | {
      kind: 'en';
      text: string;
      phonemes: string[];
    };

const KWS_TOKENS = new Set(
  tokenFile
    .split(/\r?\n/u)
    .map((line) => line.trim().split(/\s+/u)[0])
    .filter(Boolean),
);

const readingCache = new Map<string, PinyinReading[]>();
const HAN_PATTERN = /^[\u3400-\u4DBF\u4E00-\u9FFF\uF900-\uFAFF]$/u;

let englishLexicon: Promise<Map<string, string>> | null = null;

const ARPABET_IPA: Record<string, string> = {
  AA: 'ɑ',
  AE: 'æ',
  AH: 'ʌ',
  AO: 'ɔ',
  AW: 'aʊ',
  AY: 'aɪ',
  B: 'b',
  CH: 'tʃ',
  D: 'd',
  DH: 'ð',
  EH: 'ɛ',
  ER: 'ɝ',
  EY: 'eɪ',
  F: 'f',
  G: 'ɡ',
  HH: 'h',
  IH: 'ɪ',
  IY: 'i',
  JH: 'dʒ',
  K: 'k',
  L: 'l',
  M: 'm',
  N: 'n',
  NG: 'ŋ',
  OW: 'oʊ',
  OY: 'ɔɪ',
  P: 'p',
  R: 'ɹ',
  S: 's',
  SH: 'ʃ',
  T: 't',
  TH: 'θ',
  UH: 'ʊ',
  UW: 'u',
  V: 'v',
  W: 'w',
  Y: 'j',
  Z: 'z',
  ZH: 'ʒ',
};

function isHan(character: string): boolean {
  return HAN_PATTERN.test(character);
}

function isLatin(character: string): boolean {
  return /^[A-Za-z]$/u.test(character);
}

function isWordJoiner(character: string): boolean {
  return character === "'" || character === '-' || character === '.';
}

function formatUnits(units: PhraseUnit[]): string {
  let word = '';
  let previous: PhraseUnit['kind'] | null = null;
  for (const unit of units) {
    if (word && !(unit.kind === 'zh' && previous === 'zh')) word += ' ';
    word += unit.text;
    previous = unit.kind;
  }
  return word;
}

/**
 * Split a mixed Chinese/English wake phrase into units. A Chinese character is
 * one unit and an English word is one unit; whitespace only separates words.
 */
function parsePhrase(raw: string): ParsedPhrase {
  const text = raw.trim();
  const units: PhraseUnit[] = [];
  let error: WakeErrorCode | null = null;
  let index = 0;

  while (index < text.length) {
    const character = text[index];
    if (/\s/u.test(character)) {
      index += 1;
      continue;
    }
    if (isHan(character)) {
      units.push({ kind: 'zh', text: character });
      index += 1;
    } else if (isLatin(character)) {
      let end = index + 1;
      while (end < text.length && (isLatin(text[end]) || isWordJoiner(text[end]))) {
        end += 1;
      }
      const word = text
        .slice(index, end)
        .replace(/^[.-]+/u, '')
        .replace(/[.-]+$/u, '');
      if (!word) {
        error = 'invalid';
        break;
      }
      units.push({ kind: 'en', text: word });
      index = end;
    } else {
      error = 'invalid';
      break;
    }
    if (units.length > MAX_WAKE_UNITS) {
      error = 'too-many';
      break;
    }
  }

  if (!error) {
    if (units.length === 0) error = 'empty';
    else if (units.length > MAX_WAKE_UNITS) error = 'too-many';
  }

  return { units, word: formatUnits(units), error };
}

/** Number of Chinese characters or English words currently in the field. */
export function countWakeUnits(raw: string): number {
  return parsePhrase(raw).units.length;
}

function loadEnglishLexicon(): Promise<Map<string, string>> {
  englishLexicon ??= import('../../../src-tauri/assets/kws/en.phone?raw').then(
    ({ default: raw }) => {
      const lexicon = new Map<string, string>();
      for (const line of raw.split(/\r?\n/u)) {
        const separator = line.indexOf(' ');
        if (separator <= 0) continue;
        const word = line.slice(0, separator);
        const phonemes = line.slice(separator + 1).trim();
        if (word && phonemes) lexicon.set(word, phonemes);
      }
      return lexicon;
    },
  );
  return englishLexicon;
}

function lookupEnglishPhonemes(
  lexicon: Map<string, string>,
  word: string,
): string[] | null {
  const key = word.toUpperCase();
  const raw =
    lexicon.get(key) ?? lexicon.get(key.replace(/['.-]/gu, ''));
  if (!raw) return null;
  const phonemes = raw.split(/\s+/u).filter(Boolean);
  if (phonemes.length === 0 || !phonemes.every((token) => KWS_TOKENS.has(token))) {
    return null;
  }
  return phonemes;
}

function ipaForToken(token: string): string {
  const match = /^([A-Z]+)([012])?$/u.exec(token);
  if (!match) return token.toLowerCase();
  const base = match[1];
  const stress = match[2] ?? '';
  if (base === 'AH' && stress === '0') return 'ə';
  if (base === 'ER' && stress === '0') return 'ɚ';
  return ARPABET_IPA[base] ?? base.toLowerCase();
}

function ipaForPhonemes(phonemes: string[]): string {
  const ipa = phonemes.map(ipaForToken).join('');
  // The lexicon has no syllable boundaries, so only mark stress when it falls
  // on the first vowel; placing it before a later vowel would be misleading.
  const firstVowel = phonemes.find((token) => /[012]$/u.test(token));
  const stress = firstVowel?.slice(-1);
  if (stress === '1') return 'ˈ' + ipa;
  if (stress === '2') return 'ˌ' + ipa;
  return ipa;
}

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
 * Resolve context readings for every Chinese run. Keeping contiguous characters
 * together lets pinyin-pro disambiguate polyphonic words such as 银行.
 */
function chineseContextReadings(units: PhraseUnit[]): Map<number, PinyinReading> {
  const contexts = new Map<number, PinyinReading>();
  let index = 0;
  while (index < units.length) {
    if (units[index].kind !== 'zh') {
      index += 1;
      continue;
    }
    let end = index;
    while (end < units.length && units[end].kind === 'zh') end += 1;
    const run = units
      .slice(index, end)
      .map((unit) => unit.text)
      .join('');
    const readings = contextReadings(run);
    for (let offset = 0; offset < end - index; offset += 1) {
      const reading = readings[offset];
      if (reading && isValidReading(reading)) {
        contexts.set(index + offset, reading);
      }
    }
    index = end;
  }
  return contexts;
}

/**
 * Match the saved token list back onto the units so a previously selected
 * polyphonic reading survives closing and reopening settings. Chinese units
 * consume `<final>` or `<initial> <final>`; English units consume their exact
 * ARPAbet sequence.
 */
function matchSavedTokens(
  units: DraftUnit[],
  saved: string[],
): (PinyinReading | null)[] | null {
  const chosen: (PinyinReading | null)[] = [];
  let cursor = 0;
  for (const unit of units) {
    if (unit.kind === 'en') {
      if (cursor + unit.phonemes.length > saved.length) return null;
      for (let offset = 0; offset < unit.phonemes.length; offset += 1) {
        if (saved[cursor + offset] !== unit.phonemes[offset]) return null;
      }
      cursor += unit.phonemes.length;
      chosen.push(null);
      continue;
    }

    let matched: PinyinReading | null = null;
    for (const reading of unit.readings) {
      const tokens = readingTokens(reading);
      if (
        tokens.length <= saved.length - cursor &&
        tokens.every((token, offset) => saved[cursor + offset] === token)
      ) {
        matched = reading;
        break;
      }
    }
    if (!matched) return null;
    cursor += readingTokens(matched).length;
    chosen.push(matched);
  }
  return cursor === saved.length ? chosen : null;
}

export async function buildWakeEditor(
  rawWord: string,
  savedTokens: string,
): Promise<WakeEditorResult> {
  const phrase = parsePhrase(rawWord);
  if (phrase.error) {
    return { ok: false, error: phrase.error, word: phrase.word };
  }

  const hasEnglish = phrase.units.some((unit) => unit.kind === 'en');
  let lexicon: Map<string, string> | null = null;
  if (hasEnglish) {
    try {
      lexicon = await loadEnglishLexicon();
    } catch {
      lexicon = null;
    }
  }

  const contexts = chineseContextReadings(phrase.units);
  const drafts: DraftUnit[] = [];
  for (let index = 0; index < phrase.units.length; index += 1) {
    const unit = phrase.units[index];
    if (unit.kind === 'zh') {
      const available = availableReadings(unit.text);
      const context = contexts.get(index) ?? null;
      const readings =
        context && !available.some((reading) => reading.pinyin === context.pinyin)
          ? [context, ...available]
          : available;
      if (readings.length === 0) {
        return { ok: false, error: 'unsupported', word: unit.text };
      }
      drafts.push({ kind: 'zh', text: unit.text, readings, context });
    } else {
      const phonemes = lexicon ? lookupEnglishPhonemes(lexicon, unit.text) : null;
      if (!phonemes) {
        return { ok: false, error: 'unsupported', word: unit.text };
      }
      drafts.push({ kind: 'en', text: unit.text, phonemes });
    }
  }

  const saved = savedTokens.trim() ? savedTokens.trim().split(/\s+/u) : [];
  const chosen = saved.length > 0 ? matchSavedTokens(drafts, saved) : null;

  const units: WakeUnit[] = drafts.map((draft, index) => {
    if (draft.kind === 'en') {
      return {
        kind: 'en',
        text: draft.text,
        phonemes: draft.phonemes,
        ipa: ipaForPhonemes(draft.phonemes),
      };
    }
    const preferred = chosen?.[index] ?? draft.context ?? draft.readings[0];
    const reading =
      draft.readings.find((item) => item.pinyin === preferred?.pinyin) ??
      draft.readings[0];
    return {
      kind: 'zh',
      text: draft.text,
      initial: reading.initial,
      final: reading.final,
      readings: draft.readings,
    };
  });

  return {
    ok: true,
    editor: {
      word: phrase.word,
      units,
      hasEnglish,
    },
  };
}

export function tokensForEditor(editor: WakeEditor): string {
  const tokens: string[] = [];
  for (const unit of editor.units) {
    if (unit.kind === 'zh') {
      if (unit.initial) tokens.push(unit.initial);
      tokens.push(unit.final);
    } else {
      tokens.push(...unit.phonemes);
    }
  }
  return tokens.join(' ');
}

export function setSyllableReading(
  editor: WakeEditor,
  index: number,
  pinyinValue: string,
): WakeEditor {
  const units = editor.units.map((unit) => ({ ...unit }));
  const target = units[index];
  if (!target || target.kind !== 'zh') return editor;
  const reading = target.readings.find((item) => item.pinyin === pinyinValue);
  if (!reading) return editor;
  target.initial = reading.initial;
  target.final = reading.final;
  return { ...editor, units };
}

export function hasMultipleReadings(unit: WakeUnit): boolean {
  if (unit.kind !== 'zh') return false;
  return new Set(unit.readings.map((reading) => reading.pinyin)).size > 1;
}
