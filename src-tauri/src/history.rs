//! Translation history persisted as a small JSON file next to the config.

use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

pub const MAX_HISTORY: usize = 200;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub source_text: String,
    pub translated_text: String,
    pub detected_lang: String,
    pub target_lang: String,
    pub engine: String,
    /// Unix timestamp in milliseconds.
    pub created_at: u64,
}

pub fn load(path: &Path) -> Vec<HistoryEntry> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| {
            serde_json::from_str::<Vec<HistoryEntry>>(s.trim_start_matches('\u{feff}')).ok()
        })
        .map(|mut entries| {
            entries.truncate(MAX_HISTORY);
            entries
        })
        .unwrap_or_default()
}

pub fn save(path: &Path, entries: &[HistoryEntry]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("无法创建配置目录：{e}"))?;
    }
    let json = serde_json::to_string_pretty(entries).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| format!("无法写入历史记录：{e}"))
}

/// Insert a new entry at the top. An older entry with the same source text is
/// replaced (so re-translating the same text doesn't pile up duplicates).
pub fn add(entries: &mut Vec<HistoryEntry>, entry: HistoryEntry) {
    entries.retain(|e| e.source_text != entry.source_text);
    entries.insert(0, entry);
    entries.truncate(MAX_HISTORY);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, source: &str, target: &str, created_at: u64) -> HistoryEntry {
        HistoryEntry {
            id: id.into(),
            source_text: source.into(),
            translated_text: target.into(),
            detected_lang: "en".into(),
            target_lang: "zh-CN".into(),
            engine: "Google".into(),
            created_at,
        }
    }

    #[test]
    fn add_puts_newest_first() {
        let mut entries = Vec::new();
        add(&mut entries, entry("1", "one", "一", 1));
        add(&mut entries, entry("2", "two", "二", 2));
        assert_eq!(entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["2", "1"]);
    }

    #[test]
    fn add_dedupes_by_source_text() {
        let mut entries = Vec::new();
        add(&mut entries, entry("1", "hello", "你好", 1));
        add(&mut entries, entry("2", "world", "世界", 2));
        add(&mut entries, entry("3", "hello", "你好呀", 3));
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, "3");
        assert_eq!(entries[0].translated_text, "你好呀");
        assert_eq!(entries[1].id, "2");
    }

    #[test]
    fn add_caps_the_list() {
        let mut entries = Vec::new();
        for i in 0..(MAX_HISTORY + 15) {
            add(&mut entries, entry(&i.to_string(), &format!("src-{i}"), "t", i as u64));
        }
        assert_eq!(entries.len(), MAX_HISTORY);
        assert_eq!(entries[0].source_text, format!("src-{}", MAX_HISTORY + 14));
    }

    #[test]
    fn serializes_with_camel_case_fields() {
        let json = serde_json::to_string(&entry("1", "hello", "你好", 1700000000000)).unwrap();
        assert!(json.contains("\"sourceText\":\"hello\""));
        assert!(json.contains("\"translatedText\":\"你好\""));
        assert!(json.contains("\"createdAt\":1700000000000"));
        let back: HistoryEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(back.source_text, "hello");
    }

    #[test]
    fn roundtrip_through_file() {
        let dir = std::env::temp_dir().join(format!("qt-history-test-{}", std::process::id()));
        let path = dir.join("history.json");
        let items = vec![entry("1", "hello", "你好", 1), entry("2", "bye", "再见", 2)];
        save(&path, &items).unwrap();
        assert_eq!(load(&path), items);
        let _ = fs::remove_dir_all(&dir);
    }
}
