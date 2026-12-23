use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

/// A hotkey stored in a frontend-friendly form, e.g. Alt + KeyT.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hotkey {
    pub modifiers: Vec<String>,
    pub code: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hotkeys {
    pub translate: Hotkey,
    pub widget: Hotkey,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            translate: Hotkey {
                modifiers: vec!["Alt".into()],
                code: "KeyT".into(),
            },
            widget: Hotkey {
                modifiers: vec!["Alt".into(), "Shift".into()],
                code: "KeyT".into(),
            },
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub hotkeys: Hotkeys,
    /// "auto" means Chinese <-> English auto detection, otherwise a language code.
    pub target_lang: String,
    pub autostart: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkeys: Hotkeys::default(),
            target_lang: "auto".into(),
            autostart: false,
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("无法创建配置目录：{e}"))?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, json).map_err(|e| format!("无法写入配置：{e}"))
    }
}
