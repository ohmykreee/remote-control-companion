use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

use crate::paths;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub remote_url: String,
    pub remember_address: bool,
    pub microphone_id: String,
    pub microphone_label: String,
    pub replace_clipboard_with_vr: bool,
    pub delay_vr_capture: bool,
    pub vr_overlay_enabled: bool,
    pub vr_overlay_avatar: String,
    pub vr_overlay_wake_word: String,
    pub vr_overlay_wake_tokens: String,
    pub force_secure_context: bool,
    pub auto_secure_context: bool,
    pub window_opacity: u8,
    pub boss_key: String,
    pub edge_autohide: bool,
    pub edge_autohide_edges: Vec<String>,
    pub reduce_motion: bool,
    pub language: String,
    pub vrchat_osc_enabled: bool,
    pub vrchat_osc_host: String,
    pub vrchat_osc_port: u16,
    pub vrchat_osc_mode: String,
    pub vrchat_osc_custom_text: String,
    pub vrchat_osc_push_enabled: bool,
}

pub const MIN_WINDOW_OPACITY: u8 = 5;
pub const EDGE_SIDES: [&str; 3] = ["top", "left", "right"];
pub const VRC_OSC_MODES: [&str; 5] = ["clock", "music", "system", "agent", "custom"];
pub const VRC_OSC_CUSTOM_MAX_CHARS: usize = 160;
pub const VRC_OSC_CUSTOM_MAX_LINES: usize = 4;
pub const DEFAULT_VRC_OSC_HOST: &str = "127.0.0.1";
pub const DEFAULT_VRC_OSC_PORT: u16 = 9000;
pub const DEFAULT_VRC_OSC_MODE: &str = "clock";
pub const DEFAULT_WAKE_WORD: &str = "大肥鱼";
pub const DEFAULT_WAKE_TOKENS: &str = "d à f éi y ú";
pub const MAX_WAKE_WORD_UNITS: usize = 5;
pub const MAX_WAKE_TOKENS: usize = 120;

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            remote_url: String::new(),
            remember_address: true,
            microphone_id: String::new(),
            microphone_label: String::new(),
            replace_clipboard_with_vr: false,
            delay_vr_capture: false,
            vr_overlay_enabled: false,
            vr_overlay_avatar: String::new(),
            vr_overlay_wake_word: DEFAULT_WAKE_WORD.to_string(),
            vr_overlay_wake_tokens: DEFAULT_WAKE_TOKENS.to_string(),
            force_secure_context: false,
            auto_secure_context: true,
            window_opacity: 100,
            boss_key: String::new(),
            edge_autohide: false,
            edge_autohide_edges: vec!["right".to_string()],
            reduce_motion: false,
            language: "zh".to_string(),
            vrchat_osc_enabled: false,
            vrchat_osc_host: DEFAULT_VRC_OSC_HOST.to_string(),
            vrchat_osc_port: DEFAULT_VRC_OSC_PORT,
            vrchat_osc_mode: DEFAULT_VRC_OSC_MODE.to_string(),
            vrchat_osc_custom_text: String::new(),
            vrchat_osc_push_enabled: false,
        }
    }
}

impl Settings {
    pub fn sanitize(&mut self) {
        self.version = 1;
        self.remote_url = self.remote_url.trim().to_string();
        self.microphone_id = self.microphone_id.trim().to_string();
        self.microphone_label = self.microphone_label.trim().to_string();
        if !self.remember_address {
            // The active session keeps its address in memory; only the
            // remembered value is cleared from disk.
            self.remote_url.clear();
        }
        if self.microphone_id.len() > 1024 {
            self.microphone_id.truncate(1024);
        }
        if self.microphone_label.len() > 512 {
            self.microphone_label.truncate(512);
        }
        if self.remote_url.len() > 4096 {
            self.remote_url.truncate(4096);
        }
        if !self.replace_clipboard_with_vr {
            self.delay_vr_capture = false;
            self.vr_overlay_enabled = false;
        }
        self.vr_overlay_avatar = sanitize_avatar_name(&self.vr_overlay_avatar);
        let wake_word = sanitize_wake_word(&self.vr_overlay_wake_word);
        let wake_tokens = sanitize_wake_tokens(&self.vr_overlay_wake_tokens);
        match (wake_word, wake_tokens) {
            (Some(word), Some(tokens))
                if wake_word_has_english(&word) == wake_tokens_have_english(&tokens) =>
            {
                self.vr_overlay_wake_word = word;
                self.vr_overlay_wake_tokens = tokens;
            }
            _ => {
                self.vr_overlay_wake_word = DEFAULT_WAKE_WORD.to_string();
                self.vr_overlay_wake_tokens = DEFAULT_WAKE_TOKENS.to_string();
            }
        }
        self.window_opacity = self.window_opacity.clamp(MIN_WINDOW_OPACITY, 100);
        self.boss_key = self.boss_key.trim().to_string();
        if self.boss_key.len() > 64 {
            self.boss_key.truncate(64);
        }
        self.language = if self.language.eq_ignore_ascii_case("en") {
            "en".to_string()
        } else {
            "zh".to_string()
        };
        self.vrchat_osc_host = sanitize_osc_host(&self.vrchat_osc_host);
        if self.vrchat_osc_port == 0 {
            self.vrchat_osc_port = DEFAULT_VRC_OSC_PORT;
        }
        let osc_mode = self.vrchat_osc_mode.trim().to_ascii_lowercase();
        self.vrchat_osc_mode = if VRC_OSC_MODES.contains(&osc_mode.as_str()) {
            osc_mode
        } else {
            DEFAULT_VRC_OSC_MODE.to_string()
        };
        self.vrchat_osc_custom_text = sanitize_custom_text(&self.vrchat_osc_custom_text);
        let mut edges = Vec::new();
        for edge in &self.edge_autohide_edges {
            let normalized = edge.trim().to_ascii_lowercase();
            if EDGE_SIDES.contains(&normalized.as_str()) && !edges.contains(&normalized) {
                edges.push(normalized);
            }
        }
        self.edge_autohide_edges = edges;
    }
}

pub(crate) fn sanitize_avatar_name(raw: &str) -> String {
    let name = raw.trim();
    if name.is_empty()
        || name.len() > 96
        || !name.starts_with("avatar-")
        || !(name.ends_with(".png") || name.ends_with(".webp"))
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '.'))
    {
        return String::new();
    }
    name.to_string()
}

fn is_han(character: char) -> bool {
    matches!(character as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

fn is_wake_latin(character: char) -> bool {
    character.is_ascii_alphabetic() || matches!(character, '\'' | '-')
}

fn flush_wake_unit(units: &mut Vec<String>, current: &mut String) {
    if !current.is_empty() {
        units.push(std::mem::take(current));
    }
}

fn join_wake_units(units: &[String]) -> String {
    let mut joined = String::new();
    for unit in units {
        let current_han = unit.chars().count() == 1 && unit.chars().next().is_some_and(is_han);
        let previous_han = joined.chars().last().is_some_and(is_han);
        if !joined.is_empty() && !(current_han && previous_han) {
            joined.push(' ');
        }
        joined.push_str(unit);
    }
    joined
}

/// Keep up to five units, where one Chinese character or one English word is
/// one unit. Spaces between two Chinese characters are dropped so the stored
/// phrase matches what pinyin-pro sees.
fn sanitize_wake_word(raw: &str) -> Option<String> {
    let mut units: Vec<String> = Vec::new();
    let mut current = String::new();
    for character in raw.chars().take(256) {
        if is_han(character) {
            flush_wake_unit(&mut units, &mut current);
            units.push(character.to_string());
        } else if is_wake_latin(character) {
            current.push(character);
        } else {
            flush_wake_unit(&mut units, &mut current);
        }
    }
    flush_wake_unit(&mut units, &mut current);
    units.truncate(MAX_WAKE_WORD_UNITS);
    if units.is_empty() {
        None
    } else {
        Some(join_wake_units(&units))
    }
}

fn wake_word_has_english(word: &str) -> bool {
    word.chars()
        .any(|character| character.is_ascii_alphabetic())
}

fn wake_tokens_have_english(tokens: &str) -> bool {
    tokens.split_whitespace().any(|token| {
        token
            .chars()
            .any(|character| character.is_ascii_uppercase() || character.is_ascii_digit())
    })
}

fn is_wake_token_char(character: char) -> bool {
    character.is_ascii_alphanumeric()
        || matches!(
            character,
            'ā' | 'á'
                | 'ǎ'
                | 'à'
                | 'ē'
                | 'é'
                | 'ě'
                | 'è'
                | 'ī'
                | 'í'
                | 'ǐ'
                | 'ì'
                | 'ō'
                | 'ó'
                | 'ǒ'
                | 'ò'
                | 'ū'
                | 'ú'
                | 'ǔ'
                | 'ù'
                | 'ǖ'
                | 'ǘ'
                | 'ǚ'
                | 'ǜ'
                | 'ü'
                | 'ń'
                | 'ň'
                | 'ǹ'
                | 'ḿ'
        )
}

fn sanitize_wake_tokens(raw: &str) -> Option<String> {
    let mut tokens = Vec::new();
    for token in raw.split_whitespace() {
        if !token.chars().all(is_wake_token_char) {
            return None;
        }
        tokens.push(token);
    }
    if tokens.is_empty() {
        return None;
    }
    tokens.truncate(MAX_WAKE_TOKENS);
    Some(tokens.join(" "))
}

/// Custom chatbox text is shown as-is: keep the user's line breaks and spaces,
/// but cap it at four lines / 160 characters; long lines scroll in the chatbox
/// VRChat's 144-character limit.
pub fn sanitize_custom_text(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let normalized: String = normalized
        .chars()
        .filter(|ch| *ch == '\n' || (!ch.is_control() && *ch != '\t'))
        .collect();
    let normalized = normalized.trim_end_matches('\n');
    let mut lines: Vec<&str> = normalized
        .split('\n')
        .take(VRC_OSC_CUSTOM_MAX_LINES)
        .collect();
    while lines.len() > 1 && lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    let mut text = lines.join("\n");
    if text.chars().count() > VRC_OSC_CUSTOM_MAX_CHARS {
        text = text.chars().take(VRC_OSC_CUSTOM_MAX_CHARS).collect();
    }
    text
}

/// Accept plain host names and IP addresses, but tolerate a pasted URL or an
/// `address:port` pair so the field stays forgiving. A port typed into the
/// address field is not split off here; the separate port field stays the
/// source of truth.
fn sanitize_osc_host(raw: &str) -> String {
    let mut value = raw.trim();
    for prefix in ["osc://", "udp://", "https://", "http://"] {
        if let Some(rest) = value.strip_prefix(prefix) {
            value = rest;
        }
    }
    let value = value.trim_end_matches('/').trim();
    if value.is_empty() {
        return DEFAULT_VRC_OSC_HOST.to_string();
    }
    value.chars().take(255).collect()
}

pub fn load() -> Settings {
    let path = paths::settings_path();
    match fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<Settings>(&text) {
            Ok(mut settings) => {
                settings.sanitize();
                settings
            }
            Err(error) => {
                crate::logging::warn(&format!("settings.json 无法读取，使用默认设置: {error}"));
                Settings::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(error) => {
            crate::logging::warn(&format!("settings.json 读取失败，使用默认设置: {error}"));
            Settings::default()
        }
    }
}

pub fn save(settings: &Settings) -> Result<(), String> {
    let path = paths::settings_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            format!("无法创建设置目录，请把程序放在可写目录后重试（{error}）。")
        })?;
    }
    write_atomic(&path, settings)
}

fn write_atomic(path: &Path, settings: &Settings) -> Result<(), String> {
    let text = serde_json::to_string_pretty(settings)
        .map_err(|error| format!("设置内容无法保存，请重试（{error}）。"))?;
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, text)
        .map_err(|error| format!("设置未能写入 Data 目录，请检查写入权限后重试（{error}）。"))?;
    if fs::rename(&temp, path).is_err() {
        // Windows can refuse to replace an existing file if it is momentarily
        // open. Removing first keeps the portable contract without changing
        // where state lives.
        let _ = fs::remove_file(path);
        fs::rename(&temp, path)
            .map_err(|error| format!("设置未能保存，请检查 Data 目录权限后重试（{error}）。"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_clamps_opacity_and_normalizes_edges() {
        let mut settings = Settings {
            window_opacity: 0,
            edge_autohide_edges: vec!["LEFT".to_string(), "left".to_string(), "center".to_string()],
            ..Settings::default()
        };
        settings.sanitize();
        assert_eq!(settings.window_opacity, MIN_WINDOW_OPACITY);
        assert_eq!(settings.edge_autohide_edges, vec!["left".to_string()]);
    }

    #[test]
    fn sanitize_allows_no_edge_directions() {
        let mut settings = Settings {
            edge_autohide_edges: Vec::new(),
            ..Settings::default()
        };
        settings.sanitize();
        assert!(settings.edge_autohide_edges.is_empty());
    }

    #[test]
    fn sanitize_normalizes_vrchat_osc_fields() {
        let mut settings = Settings {
            vrchat_osc_host: "  http://192.168.1.20/  ".to_string(),
            vrchat_osc_port: 0,
            vrchat_osc_mode: "MUSIC".to_string(),
            ..Settings::default()
        };
        settings.sanitize();
        assert_eq!(settings.vrchat_osc_host, "192.168.1.20");
        assert_eq!(settings.vrchat_osc_port, DEFAULT_VRC_OSC_PORT);
        assert_eq!(settings.vrchat_osc_mode, "music");
    }

    #[test]
    fn sanitize_falls_back_for_unknown_osc_mode_and_empty_host() {
        let mut settings = Settings {
            vrchat_osc_host: "   ".to_string(),
            vrchat_osc_port: 38765,
            vrchat_osc_mode: "playlist".to_string(),
            ..Settings::default()
        };
        settings.sanitize();
        assert_eq!(settings.vrchat_osc_host, DEFAULT_VRC_OSC_HOST);
        assert_eq!(settings.vrchat_osc_port, 38765);
        assert_eq!(settings.vrchat_osc_mode, DEFAULT_VRC_OSC_MODE);
    }

    #[test]
    fn sanitize_disables_the_vr_overlay_when_screenshots_are_off() {
        let mut settings = Settings {
            replace_clipboard_with_vr: false,
            delay_vr_capture: true,
            vr_overlay_enabled: true,
            ..Settings::default()
        };
        settings.sanitize();
        assert!(!settings.delay_vr_capture);
        assert!(!settings.vr_overlay_enabled);
    }

    #[test]
    fn sanitize_keeps_the_vr_overlay_when_screenshots_are_on() {
        let mut settings = Settings {
            replace_clipboard_with_vr: true,
            vr_overlay_enabled: true,
            ..Settings::default()
        };
        settings.sanitize();
        assert!(settings.vr_overlay_enabled);
    }

    #[test]
    fn sanitize_custom_text_keeps_lines_and_limits_size() {
        assert_eq!(
            sanitize_custom_text("  第一行  \n第二行"),
            "  第一行  \n第二行"
        );
        assert_eq!(sanitize_custom_text("a\nb\nc\nd\ne"), "a\nb\nc\nd");
        assert_eq!(sanitize_custom_text("a\r\nb"), "a\nb");
        assert_eq!(sanitize_custom_text("a\n\n\n\n"), "a");
        let long = "x".repeat(200);
        assert_eq!(
            sanitize_custom_text(&long).chars().count(),
            VRC_OSC_CUSTOM_MAX_CHARS
        );
    }

    #[test]
    fn sanitize_accepts_custom_osc_mode() {
        let mut settings = Settings {
            vrchat_osc_mode: "CUSTOM".to_string(),
            ..Settings::default()
        };
        settings.sanitize();
        assert_eq!(settings.vrchat_osc_mode, "custom");
    }

    #[test]
    fn sanitize_normalizes_wake_word_and_tokens() {
        let mut settings = Settings {
            vr_overlay_wake_word: "  大肥鱼  ".to_string(),
            vr_overlay_wake_tokens: "  d   à  f éi   y ú ".to_string(),
            ..Settings::default()
        };
        settings.sanitize();
        assert_eq!(settings.vr_overlay_wake_word, "大肥鱼");
        assert_eq!(settings.vr_overlay_wake_tokens, "d à f éi y ú");
    }

    #[test]
    fn sanitize_resets_an_invalid_wake_token_list() {
        let mut settings = Settings {
            vr_overlay_wake_word: "abc".to_string(),
            vr_overlay_wake_tokens: "not-a-token".to_string(),
            ..Settings::default()
        };
        settings.sanitize();
        assert_eq!(settings.vr_overlay_wake_word, DEFAULT_WAKE_WORD);
        assert_eq!(settings.vr_overlay_wake_tokens, DEFAULT_WAKE_TOKENS);

        settings.vr_overlay_wake_word = "hey jarvis".to_string();
        settings.vr_overlay_wake_tokens = "HH EY1 ???".to_string();
        settings.sanitize();
        assert_eq!(settings.vr_overlay_wake_word, DEFAULT_WAKE_WORD);
        assert_eq!(settings.vr_overlay_wake_tokens, DEFAULT_WAKE_TOKENS);
    }

    #[test]
    fn sanitize_keeps_english_wake_word_and_arpabet_tokens() {
        let mut settings = Settings {
            vr_overlay_wake_word: "  Hey   Jarvis ".to_string(),
            vr_overlay_wake_tokens: " HH  EY1 JH AA1 R V AH0 S ".to_string(),
            ..Settings::default()
        };
        settings.sanitize();
        assert_eq!(settings.vr_overlay_wake_word, "Hey Jarvis");
        assert_eq!(settings.vr_overlay_wake_tokens, "HH EY1 JH AA1 R V AH0 S");
    }

    #[test]
    fn sanitize_keeps_mixed_chinese_and_english_wake_word() {
        let mut settings = Settings {
            vr_overlay_wake_word: "你 好 hey".to_string(),
            vr_overlay_wake_tokens: "n ǐ h ǎo HH EY1".to_string(),
            ..Settings::default()
        };
        settings.sanitize();
        assert_eq!(settings.vr_overlay_wake_word, "你好 hey");
        assert_eq!(settings.vr_overlay_wake_tokens, "n ǐ h ǎo HH EY1");
    }

    #[test]
    fn sanitize_caps_wake_units_and_token_count() {
        let mut settings = Settings {
            vr_overlay_wake_word: "one two three four five six".to_string(),
            vr_overlay_wake_tokens: (0..140)
                .map(|index| format!("AA{index}"))
                .collect::<Vec<_>>()
                .join(" "),
            ..Settings::default()
        };
        settings.sanitize();
        assert_eq!(settings.vr_overlay_wake_word, "one two three four five");
        assert_eq!(
            settings.vr_overlay_wake_tokens.split_whitespace().count(),
            MAX_WAKE_TOKENS
        );
    }

    #[test]
    fn sanitize_resets_a_mismatched_wake_pair() {
        let mut settings = Settings {
            vr_overlay_wake_word: "hey jarvis".to_string(),
            vr_overlay_wake_tokens: "d à f éi y ú".to_string(),
            ..Settings::default()
        };
        settings.sanitize();
        assert_eq!(settings.vr_overlay_wake_word, DEFAULT_WAKE_WORD);
        assert_eq!(settings.vr_overlay_wake_tokens, DEFAULT_WAKE_TOKENS);
    }

    #[test]
    fn sanitize_rejects_unsafe_avatar_names() {
        let mut settings = Settings {
            vr_overlay_avatar: "../secret.png".to_string(),
            ..Settings::default()
        };
        settings.sanitize();
        assert!(settings.vr_overlay_avatar.is_empty());
        settings.vr_overlay_avatar = "avatar-0123456789abcdef.webp".to_string();
        settings.sanitize();
        assert_eq!(settings.vr_overlay_avatar, "avatar-0123456789abcdef.webp");
    }
}
