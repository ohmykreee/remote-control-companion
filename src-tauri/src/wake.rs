//! Native wake-word detection.
//!
//! The overlay still captures microphone audio in its WebView so that the same
//! stream can be used for the post-wake command recording. Only the keyword
//! spotting step runs here, using the official Sherpa-ONNX Rust API. The model
//! is bundled with the application and unpacked into the portable cache on
//! first use.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde_json::Value;
use sherpa_onnx::{KeywordSpotter, KeywordSpotterConfig, OnlineStream};

use crate::logging;
use crate::paths;

const SAMPLE_RATE: i32 = 16_000;
const MODEL_DATA: &[u8] = include_bytes!("../assets/kws/preload.data");
const MODEL_METADATA: &str = include_str!("../assets/kws/preload.js.metadata");
const TOKENS_FILE: &str = include_str!("../assets/kws/tokens.txt");

struct WakeEngine {
    spotter: KeywordSpotter,
    stream: Option<OnlineStream>,
    keyword_signature: String,
}

pub struct WakeRuntime {
    engine: Mutex<Option<WakeEngine>>,
}

impl Default for WakeRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl WakeRuntime {
    pub fn new() -> Self {
        Self {
            engine: Mutex::new(None),
        }
    }

    /// Load the acoustic model once. Repeated calls return the already-loaded
    /// engine, so reopening or expanding the overlay is cheap.
    pub fn prepare(&self) -> Result<(), String> {
        let mut slot = self
            .engine
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.is_some() {
            return Ok(());
        }
        let model_dir = ensure_model_files()?;
        let spotter = create_spotter(&model_dir)?;
        *slot = Some(WakeEngine {
            spotter,
            stream: None,
            keyword_signature: String::new(),
        });
        logging::info("唤醒词模型已就绪");
        Ok(())
    }

    /// Feed one mono 16 kHz PCM chunk. Returns true when the wake word is
    /// detected. The stream is dropped after a hit so the next prepare/reset
    /// starts clean.
    pub fn process(&self, tokens: &str, wake_word: &str, samples: &[f32]) -> Result<bool, String> {
        if samples.is_empty() {
            return Ok(false);
        }
        let keywords = keyword_line(tokens, wake_word)?;
        let mut slot = self
            .engine
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let engine = slot.as_mut().ok_or_else(|| "wake-not-ready".to_string())?;

        if engine.stream.is_none() || engine.keyword_signature != keywords {
            engine.stream = Some(engine.spotter.create_stream_with_keywords(&keywords));
            engine.keyword_signature = keywords;
        }

        {
            let stream = engine
                .stream
                .as_ref()
                .ok_or_else(|| "wake-stream-missing".to_string())?;
            stream.accept_waveform(SAMPLE_RATE, samples);
            let mut detected = false;
            while engine.spotter.is_ready(stream) {
                engine.spotter.decode(stream);
                if let Some(result) = engine.spotter.get_result(stream) {
                    if !result.keyword.is_empty() {
                        detected = true;
                        break;
                    }
                }
            }
            if !detected {
                return Ok(false);
            }
        }

        engine.stream = None;
        engine.keyword_signature.clear();
        logging::info("唤醒词已在本机命中");
        Ok(true)
    }

    /// Discard buffered audio. Used after the overlay stops listening and
    /// after an answer, so the next phrase starts on a clean stream.
    pub fn reset(&self) {
        let mut slot = self
            .engine
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(engine) = slot.as_mut() {
            engine.stream = None;
            engine.keyword_signature.clear();
        }
    }

    /// Free the native model when the overlay is closed or the feature is
    /// disabled.
    pub fn shutdown(&self) {
        let mut slot = self
            .engine
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot = None;
    }
}

fn create_spotter(model_dir: &Path) -> Result<KeywordSpotter, String> {
    let mut config = KeywordSpotterConfig::default();
    config.model_config.transducer.encoder = Some(
        model_dir
            .join("encoder.onnx")
            .to_string_lossy()
            .into_owned(),
    );
    config.model_config.transducer.decoder = Some(
        model_dir
            .join("decoder.onnx")
            .to_string_lossy()
            .into_owned(),
    );
    config.model_config.transducer.joiner =
        Some(model_dir.join("joiner.onnx").to_string_lossy().into_owned());
    config.model_config.tokens = Some(model_dir.join("tokens.txt").to_string_lossy().into_owned());
    config.model_config.num_threads = 1;
    config.model_config.provider = Some("cpu".to_string());
    config.model_config.debug = false;
    config.keywords_score = 1.0;
    config.keywords_threshold = 0.25;
    config.max_active_paths = 4;
    config.num_trailing_blanks = 1;
    // The C API requires an initial keyword list even when every stream uses
    // `create_stream_with_keywords` with the user's configured phrase.
    config.keywords_buf = Some(format!(
        "{} @{}",
        crate::settings::DEFAULT_WAKE_TOKENS,
        crate::settings::DEFAULT_WAKE_WORD
    ));

    KeywordSpotter::create(&config).ok_or_else(|| "wake-model-create-failed".to_string())
}

/// The keyword list is the exact token sequence selected in settings plus the
/// display word, matching the format used by the bundled model. The model
/// expects the display word after `@` to be free of spaces, so an English
/// phrase is joined with underscores.
fn keyword_line(tokens: &str, wake_word: &str) -> Result<String, String> {
    let wake_word = wake_word.trim();
    if wake_word.is_empty() {
        return Err("wake-word-empty".to_string());
    }
    let allowed = kws_tokens();
    let mut normalized = Vec::new();
    for token in tokens.split_whitespace() {
        if !allowed.contains(token) {
            return Err("wake-tokens-invalid".to_string());
        }
        normalized.push(token);
    }
    if normalized.is_empty() || normalized.len() > crate::settings::MAX_WAKE_TOKENS {
        return Err("wake-tokens-invalid".to_string());
    }
    let display: String = wake_word.split_whitespace().collect::<Vec<_>>().join("_");
    Ok(format!("{} @{}", normalized.join(" "), display))
}

fn kws_tokens() -> &'static HashSet<String> {
    static TOKENS: OnceLock<HashSet<String>> = OnceLock::new();
    TOKENS.get_or_init(|| parse_tokens(TOKENS_FILE))
}

fn parse_tokens(raw: &str) -> HashSet<String> {
    raw.lines()
        .filter_map(|line| line.split_whitespace().next().map(ToString::to_string))
        .collect()
}

/// Unpack the bundled model pack into Data/Cache/KwsModel. The pack is a JSON
/// table of byte ranges followed by the ONNX files.
fn ensure_model_files() -> Result<PathBuf, String> {
    let dir = paths::cache_dir().join("KwsModel");
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("无法创建唤醒词缓存目录（{error}）。"))?;

    let metadata: Value = serde_json::from_str(MODEL_METADATA)
        .map_err(|error| format!("唤醒词模型信息无效（{error}）。"))?;
    let files = metadata
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| "唤醒词模型缺少文件列表。".to_string())?;

    let mut expected = Vec::new();
    for file in files {
        let name = file
            .get("filename")
            .and_then(Value::as_str)
            .ok_or_else(|| "唤醒词模型文件名无效。".to_string())?
            .trim_start_matches('/');
        if !matches!(
            name,
            "encoder.onnx" | "decoder.onnx" | "joiner.onnx" | "tokens.txt"
        ) {
            continue;
        }
        let start = file.get("start").and_then(Value::as_u64).unwrap_or(0) as usize;
        let end = file.get("end").and_then(Value::as_u64).unwrap_or(0) as usize;
        if start >= end || end > MODEL_DATA.len() {
            return Err("唤醒词模型数据不完整。".to_string());
        }
        let path = dir.join(name);
        let expected_len = end - start;
        let valid = std::fs::metadata(&path)
            .map(|meta| meta.len() as usize == expected_len)
            .unwrap_or(false);
        if !valid {
            std::fs::write(&path, &MODEL_DATA[start..end])
                .map_err(|error| format!("无法写入唤醒词模型（{error}）。"))?;
        }
        expected.push(path);
    }

    if expected.len() != 4 {
        return Err("唤醒词模型缺少必要文件。".to_string());
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyword_line_accepts_the_default_phrase() {
        assert_eq!(
            keyword_line("d à f éi y ú", "大肥鱼").unwrap(),
            "d à f éi y ú @大肥鱼"
        );
    }

    #[test]
    fn keyword_line_rejects_unknown_tokens() {
        assert!(keyword_line("d à nope y ú", "大肥鱼").is_err());
        assert!(keyword_line("", "大肥鱼").is_err());
    }

    #[test]
    fn keyword_line_accepts_arpabet_english() {
        assert_eq!(
            keyword_line("HH EY1 JH AA1 R V AH0 S", "Hey Jarvis").unwrap(),
            "HH EY1 JH AA1 R V AH0 S @Hey_Jarvis"
        );
    }

    #[test]
    #[ignore = "loads the native ONNX model and is slower than unit tests"]
    fn native_wake_model_loads_and_accepts_silence() {
        let runtime = WakeRuntime::new();
        runtime.prepare().expect("wake model should load");
        let silence = vec![0.0f32; 16_000];
        assert!(!runtime
            .process("d à f éi y ú", "大肥鱼", &silence)
            .expect("silence should decode"));
        runtime.shutdown();
    }

    #[test]
    #[ignore = "needs DSH_COMPANION_WAKE_SAMPLE"]
    fn native_wake_model_detects_sample() {
        let Ok(path) = std::env::var("DSH_COMPANION_WAKE_SAMPLE") else {
            return;
        };
        let tokens = std::env::var("DSH_COMPANION_WAKE_TOKENS")
            .unwrap_or_else(|_| "d à f éi y ú".to_string());
        let wake_word =
            std::env::var("DSH_COMPANION_WAKE_WORD").unwrap_or_else(|_| "大肥鱼".to_string());
        let wave = sherpa_onnx::Wave::read(&path).expect("read wake sample");
        let mut samples = vec![0.0f32; 8_000];
        samples.extend_from_slice(wave.samples());
        samples.extend(std::iter::repeat_n(0.0f32, 8_000));
        let runtime = WakeRuntime::new();
        runtime.prepare().expect("wake model should load");
        let mut hit = false;
        for chunk in samples.chunks(1600) {
            if runtime
                .process(&tokens, &wake_word, chunk)
                .expect("decode wake sample")
            {
                hit = true;
                break;
            }
        }
        runtime.shutdown();
        assert!(hit, "wake word was not detected in the sample");
    }
}
