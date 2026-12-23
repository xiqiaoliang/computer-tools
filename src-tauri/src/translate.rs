//! Free, key-less translation providers with chunking and automatic fallback.
//!
//! Primary: Google web endpoint (clients5.google.com, `dict-chrome-ex` client).
//! Fallback: MyMemory's public API (anonymous quota, max 500 chars per request).

use serde::Serialize;
use std::time::Duration;

pub const SUPPORTED_TARGETS: [&str; 9] = ["auto", "zh-CN", "en", "ja", "ko", "fr", "de", "es", "ru"];

pub const MAX_INPUT_CHARS: usize = 5000;
const GOOGLE_CHUNK: usize = 1500;
const MYMEMORY_CHUNK: usize = 480;

const GOOGLE_URL: &str = "https://clients5.google.com/translate_a/t";
const MYMEMORY_URL: &str = "https://api.mymemory.translated.net/get";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationResult {
    pub text: String,
    pub detected_lang: String,
    pub target_lang: String,
    pub engine: String,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
struct RawResult {
    text: String,
    detected: String,
    engine: &'static str,
}

pub async fn translate(
    client: &reqwest::Client,
    input: &str,
    configured_target: &str,
    target_override: Option<&str>,
) -> Result<TranslationResult, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("没有可翻译的文字".into());
    }
    let (text, truncated) = truncate_chars(trimmed, MAX_INPUT_CHARS);

    let requested = match target_override {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => configured_target.to_string(),
    };
    let requested = if SUPPORTED_TARGETS.contains(&requested.as_str()) {
        requested
    } else {
        "auto".to_string()
    };

    let mut target = if requested == "auto" {
        (if looks_chinese(&text) { "en" } else { "zh-CN" }).to_string()
    } else {
        requested
    };

    let mut raw = request_with_fallback(client, &text, &target).await?;

    // If the detected source language equals the target (e.g. the user picked a fixed
    // target language but typed in that language), translate the other way instead.
    if same_lang(&raw.detected, &target) {
        let alt = if is_chinese_code(&target) { "en" } else { "zh-CN" }.to_string();
        if let Ok(r2) = request_with_fallback(client, &text, &alt).await {
            target = alt;
            raw = r2;
        }
    }

    Ok(TranslationResult {
        text: raw.text,
        detected_lang: raw.detected,
        target_lang: target,
        engine: raw.engine.to_string(),
        truncated,
    })
}

async fn request_with_fallback(
    client: &reqwest::Client,
    text: &str,
    target: &str,
) -> Result<RawResult, String> {
    // Debug hook: QT_FORCE_ENGINE=google|mymemory pins the engine order.
    let force = std::env::var("QT_FORCE_ENGINE")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut errors: Vec<String> = Vec::new();
    let run_google = force.is_empty() || force == "google";
    let run_mymemory = force.is_empty() || force == "mymemory";

    if run_google {
        match google_translate(client, text, target).await {
            Ok(r) => return Ok(r),
            Err(e) => {
                eprintln!("[translate] google failed: {e}");
                errors.push(format!("Google：{e}"));
            }
        }
    }
    if run_mymemory {
        match mymemory_translate(client, text, target).await {
            Ok(r) => return Ok(r),
            Err(e) => {
                eprintln!("[translate] mymemory failed: {e}");
                errors.push(format!("MyMemory：{e}"));
            }
        }
    }
    if errors.is_empty() {
        Err("翻译失败，请稍后重试".into())
    } else {
        Err(format!("翻译失败，请检查网络后重试（{}）", errors.join("；")))
    }
}

// ---------------------------------------------------------------------------
// Google
// ---------------------------------------------------------------------------

async fn google_translate(
    client: &reqwest::Client,
    text: &str,
    target: &str,
) -> Result<RawResult, String> {
    let chunks = chunk_text(text, GOOGLE_CHUNK);
    let mut out = String::new();
    let mut detected = String::new();

    for chunk in &chunks {
        let (translated, lang) = google_once(client, &chunk.text, target).await?;
        if detected.is_empty() {
            detected = lang;
        }
        out.push_str(translated.trim());
        out.push_str(&chunk.sep);
    }

    if out.trim().is_empty() {
        return Err("返回内容为空".into());
    }
    Ok(RawResult { text: out.trim_end().to_string(), detected, engine: "Google" })
}

async fn google_once(
    client: &reqwest::Client,
    text: &str,
    target: &str,
) -> Result<(String, String), String> {
    let resp = client
        .get(GOOGLE_URL)
        .query(&[
            ("client", "dict-chrome-ex"),
            ("sl", "auto"),
            ("tl", target),
            ("q", text),
        ])
        .timeout(Duration::from_millis(6000))
        .send()
        .await
        .map_err(|e| describe(&e))?;

    if !resp.status().is_success() {
        return Err(format!("服务返回 HTTP {}", resp.status().as_u16()));
    }
    let body = resp.text().await.map_err(|e| describe(&e))?;
    parse_google(&body)
}

/// Google responds with `[["译文", "en"]]` (one pair, possibly several pairs).
fn parse_google(body: &str) -> Result<(String, String), String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|_| "返回格式无法解析".to_string())?;
    let outer = value.as_array().ok_or_else(|| "返回格式无法解析".to_string())?;

    let mut parts: Vec<String> = Vec::new();
    let mut detected = String::new();
    for item in outer {
        let Some(pair) = item.as_array() else { continue };
        if let Some(part) = pair.first().and_then(|v| v.as_str()) {
            parts.push(part.to_string());
        }
        if detected.is_empty() {
            if let Some(lang) = pair.get(1).and_then(|v| v.as_str()) {
                detected = lang.to_string();
            }
        }
    }
    if parts.is_empty() {
        return Err("返回格式无法解析".into());
    }
    Ok((parts.join(""), detected))
}

// ---------------------------------------------------------------------------
// MyMemory
// ---------------------------------------------------------------------------

async fn mymemory_translate(
    client: &reqwest::Client,
    text: &str,
    target: &str,
) -> Result<RawResult, String> {
    let chunks = chunk_text(text, MYMEMORY_CHUNK);
    let mut out = String::new();
    let mut detected = String::new();

    for chunk in &chunks {
        let (translated, lang) = mymemory_once(client, &chunk.text, target).await?;
        if detected.is_empty() {
            detected = lang;
        }
        out.push_str(translated.trim());
        out.push_str(&chunk.sep);
    }

    if out.trim().is_empty() {
        return Err("返回内容为空".into());
    }
    if detected.is_empty() {
        detected = if looks_chinese(text) { "zh-CN" } else { "auto" }.to_string();
    }
    Ok(RawResult { text: out.trim_end().to_string(), detected, engine: "MyMemory" })
}

async fn mymemory_once(
    client: &reqwest::Client,
    text: &str,
    target: &str,
) -> Result<(String, String), String> {
    let pair = format!("autodetect|{target}");
    let resp = client
        .get(MYMEMORY_URL)
        .query(&[("q", text), ("langpair", pair.as_str())])
        .timeout(Duration::from_millis(8000))
        .send()
        .await
        .map_err(|e| describe(&e))?;

    if !resp.status().is_success() {
        return Err(format!("服务返回 HTTP {}", resp.status().as_u16()));
    }
    let value: serde_json::Value = resp.json().await.map_err(|e| describe(&e))?;
    parse_mymemory(&value)
}

fn parse_mymemory(value: &serde_json::Value) -> Result<(String, String), String> {
    let status = value
        .get("responseStatus")
        .map(|v| match v {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .unwrap_or_default();
    if !status.is_empty() && status != "200" {
        let details = value
            .get("responseDetails")
            .and_then(|v| v.as_str())
            .unwrap_or("请求被拒绝");
        return Err(details.to_string());
    }

    let translated = value
        .pointer("/responseData/translatedText")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "返回格式无法解析".to_string())?;

    let upper = translated.to_ascii_uppercase();
    if upper.starts_with("MYMEMORY WARNING")
        || upper.starts_with("QUERY LENGTH LIMIT")
        || upper.starts_with("PLEASE SELECT TWO DISTINCT LANGUAGES")
    {
        return Err("免费额度已用完或请求被拒绝".into());
    }

    let detected = value
        .pointer("/responseData/detectedLanguage")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    Ok((decode_entities(translated), detected))
}

fn decode_entities(input: &str) -> String {
    let mut out = input
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ");
    out = out.replace("&amp;", "&");
    out
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn describe(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "请求超时".into()
    } else if e.is_connect() {
        "网络连接失败".into()
    } else if e.is_decode() {
        "返回内容无法解析".into()
    } else {
        "网络请求失败".into()
    }
}

fn truncate_chars(text: &str, max: usize) -> (String, bool) {
    if text.chars().count() <= max {
        return (text.to_string(), false);
    }
    let cut: String = text.chars().take(max).collect();
    (cut, true)
}

pub fn is_chinese_code(lang: &str) -> bool {
    lang.to_ascii_lowercase().starts_with("zh")
}

fn base_lang(lang: &str) -> String {
    lang.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase()
}

fn same_lang(a: &str, b: &str) -> bool {
    let (a, b) = (base_lang(a), base_lang(b));
    !a.is_empty() && !b.is_empty() && a == b
}

/// Heuristic used only to pick the default direction when the target is "auto".
fn looks_chinese(text: &str) -> bool {
    let mut cjk = 0usize;
    let mut latin = 0usize;
    let mut kana_or_hangul = 0usize;
    for c in text.chars() {
        let cp = c as u32;
        if (0x3040..=0x30FF).contains(&cp) || (0xAC00..=0xD7AF).contains(&cp) {
            kana_or_hangul += 1;
        } else if (0x4E00..=0x9FFF).contains(&cp) || (0x3400..=0x4DBF).contains(&cp) {
            cjk += 1;
        } else if c.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    kana_or_hangul == 0 && cjk > 0 && cjk * 2 >= latin
}

// ---------------------------------------------------------------------------
// Chunking: split long text into provider-sized requests without losing layout
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Piece {
    /// Separator that precedes this piece ("" for the very first piece).
    sep: String,
    text: String,
}

#[derive(Debug, Clone)]
struct Chunk {
    text: String,
    /// Separator placed after this chunk's translation (newline, blank line or space).
    sep: String,
}

fn chunk_text(text: &str, limit: usize) -> Vec<Chunk> {
    let pieces = build_pieces(text, limit);
    pack_pieces(pieces, limit)
}

fn build_pieces(text: &str, limit: usize) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut first_line = true;
    let mut blank_pending = false;

    for raw_line in text.split('\n') {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty() {
            if !first_line {
                blank_pending = true;
            }
            continue;
        }
        let sep_to_line = if first_line {
            String::new()
        } else if blank_pending {
            "\n\n".to_string()
        } else {
            "\n".to_string()
        };
        blank_pending = false;

        for (i, (piece_text, joiner)) in split_line(line, limit).into_iter().enumerate() {
            let sep = if i == 0 { sep_to_line.clone() } else { joiner.to_string() };
            pieces.push(Piece { sep, text: piece_text });
        }
        first_line = false;
    }
    pieces
}

/// Splits one line into pieces of at most `limit` chars. The second tuple element is
/// the separator that should appear before that piece when it follows another piece
/// of the same line.
fn split_line(line: &str, limit: usize) -> Vec<(String, &'static str)> {
    let mut out: Vec<(String, &'static str)> = Vec::new();
    let mut rest = line.trim();
    let mut joiner: &'static str = "";

    while !rest.is_empty() {
        if rest.chars().count() <= limit {
            out.push((rest.to_string(), joiner));
            break;
        }
        // Byte index right after the limit-th character.
        let hard_end = rest
            .char_indices()
            .nth(limit)
            .map(|(i, _)| i)
            .unwrap_or(rest.len());
        let window = &rest[..hard_end];
        let min_ok = hard_end * 3 / 10;

        let mut best_sentence: Option<usize> = None;
        for (i, c) in window.char_indices() {
            if matches!(c, '。' | '！' | '？' | '；' | '.' | '!' | '?' | ';') {
                let end = i + c.len_utf8();
                if end >= min_ok {
                    best_sentence = Some(end);
                }
            }
        }

        let (piece_end, next_start, next_joiner) = if let Some(end) = best_sentence {
            let piece = &rest[..end];
            let j = if piece.ends_with(['。', '！', '？', '；']) { "" } else { " " };
            (end, end, j)
        } else if let Some(ws) = window.rfind(char::is_whitespace) {
            if ws >= min_ok {
                (ws, ws, " ")
            } else {
                (hard_end, hard_end, "")
            }
        } else {
            (hard_end, hard_end, "")
        };

        let piece = rest[..piece_end].trim_end();
        if !piece.is_empty() {
            out.push((piece.to_string(), joiner));
        }
        joiner = next_joiner;
        rest = rest[next_start..].trim_start();
    }
    out
}

fn pack_pieces(pieces: Vec<Piece>, limit: usize) -> Vec<Chunk> {
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut current = String::new();
    let mut current_len = 0usize;

    for piece in pieces {
        let sep_len = piece.sep.chars().count();
        let text_len = piece.text.chars().count();

        if current.is_empty() {
            if let Some(last) = chunks.last_mut() {
                last.sep = piece.sep.clone();
            }
            current.push_str(&piece.text);
            current_len = text_len;
        } else if current_len + sep_len + text_len <= limit {
            current.push_str(&piece.sep);
            current.push_str(&piece.text);
            current_len += sep_len + text_len;
        } else {
            chunks.push(Chunk { text: std::mem::take(&mut current), sep: piece.sep.clone() });
            current.push_str(&piece.text);
            current_len = text_len;
        }
    }
    if !current.is_empty() {
        chunks.push(Chunk { text: current, sep: String::new() });
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_google_shape() {
        let (text, lang) = parse_google(r#"[["你好世界","en"]]"#).unwrap();
        assert_eq!(text, "你好世界");
        assert_eq!(lang, "en");
    }

    #[test]
    fn detects_chinese() {
        assert!(looks_chinese("今天天气不错"));
        assert!(looks_chinese("这个 API 有点慢"));
        assert!(!looks_chinese("hello world"));
        assert!(!looks_chinese("こんにちは世界"));
        assert!(!looks_chinese("안녕하세요"));
    }

    #[test]
    fn short_text_is_a_single_chunk() {
        let chunks = chunk_text("Hello world.\n\nSecond paragraph.", 1500);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].text, "Hello world.\n\nSecond paragraph.");
    }

    #[test]
    fn long_text_splits_and_keeps_separators() {
        let text = "First sentence here. Second sentence here. Third sentence here.";
        let chunks = chunk_text(text, 40);
        assert!(chunks.len() > 1);
        for c in &chunks {
            assert!(c.text.chars().count() <= 40, "chunk too long: {}", c.text);
        }
        let mut rebuilt = String::new();
        for c in &chunks {
            rebuilt.push_str(&c.text);
            rebuilt.push_str(&c.sep);
        }
        assert_eq!(rebuilt, text);
    }

    #[test]
    fn long_chinese_line_splits_on_sentence_marks() {
        let text = "今天天气很好。我们一起去公园散步吧！晚上再一起吃个饭。";
        let chunks = chunk_text(text, 16);
        assert!(chunks.len() > 1);
        for c in &chunks {
            assert!(c.text.chars().count() <= 16);
        }
        let mut rebuilt = String::new();
        for c in &chunks {
            rebuilt.push_str(&c.text);
            rebuilt.push_str(&c.sep);
        }
        assert_eq!(rebuilt, text);
    }

    #[test]
    fn decodes_entities() {
        assert_eq!(decode_entities("a &amp; b &#39;c&#39; &quot;d&quot;"), "a & b 'c' \"d\"");
    }

    #[test]
    fn parses_mymemory_success() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"responseData":{"translatedText":"Hello","match":0.85,"detectedLanguage":"zh-CN"},"quotaFinished":false,"responseStatus":200}"#,
        )
        .unwrap();
        let (text, lang) = parse_mymemory(&v).unwrap();
        assert_eq!(text, "Hello");
        assert_eq!(lang, "zh-CN");
    }

    #[test]
    fn parses_mymemory_errors() {
        let too_long: serde_json::Value = serde_json::from_str(
            r#"{"responseData":{"translatedText":"QUERY LENGTH LIMIT EXCEEDED. MAX ALLOWED QUERY : 500 CHARS"},"responseStatus":"403"}"#,
        )
        .unwrap();
        assert!(parse_mymemory(&too_long).is_err());

        let quota: serde_json::Value = serde_json::from_str(
            r#"{"responseData":{"translatedText":"MYMEMORY WARNING: YOU USED ALL AVAILABLE FREE TRANSLATIONS FOR TODAY"},"responseStatus":200}"#,
        )
        .unwrap();
        assert!(parse_mymemory(&quota).is_err());
    }
}
