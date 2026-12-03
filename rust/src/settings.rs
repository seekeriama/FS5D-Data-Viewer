//! Settings: one JSON text value per setting.
//! Windows: HKEY_CURRENT_USER\Software\FS5D_Viewer (the same key and format as the Python version,
//! so both versions share data folder, image folders, presets ...). Elsewhere: ~/.config/fs5d_viewer/settings.json.

use serde_json::{Map, Value};

pub const REG_KEY: &str = r"Software\FS5D_Viewer";

pub struct Settings {
    pub v: Map<String, Value>,
}

impl Settings {
    pub fn load() -> Settings {
        let mut s = Settings { v: load_all() };
        // Older Python versions kept settings in %LOCALAPPDATA%\FS5D_Viewer\settings.json.
        // Copy whatever the registry does not have yet (feature name lists, symbols, ...).
        #[cfg(windows)]
        if let Some(old) = std::env::var_os("LOCALAPPDATA")
            .map(|d| std::path::PathBuf::from(d).join("FS5D_Viewer").join("settings.json"))
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.as_object().cloned())
        {
            for (k, v) in old {
                if !s.v.contains_key(&k) && !v.is_null() {
                    s.set(&k, v);
                }
            }
        }
        s
    }
    pub fn get(&self, k: &str) -> Option<&Value> {
        self.v.get(k).filter(|x| !x.is_null())
    }
    pub fn str(&self, k: &str) -> Option<String> {
        self.get(k).and_then(|x| x.as_str()).map(|s| s.to_string())
    }
    pub fn bool(&self, k: &str) -> bool {
        self.get(k).and_then(|x| x.as_bool()).unwrap_or(false)
    }
    pub fn str_list(&self, k: &str) -> Vec<String> {
        self.get(k)
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|s| s.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default()
    }
    pub fn set(&mut self, k: &str, val: Value) {
        if val.is_null() {
            self.v.remove(k);
        } else {
            self.v.insert(k.to_string(), val.clone());
        }
        save_one(k, &val, &self.v);
    }
    pub fn store_location(&self) -> String {
        #[cfg(windows)]
        {
            format!("HKEY_CURRENT_USER\\{}", REG_KEY)
        }
        #[cfg(not(windows))]
        {
            json_path().display().to_string()
        }
    }
}

#[cfg(windows)]
fn load_all() -> Map<String, Value> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let mut m = Map::new();
    if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(REG_KEY) {
        for (name, _) in k.enum_values().flatten() {
            if let Ok(s) = k.get_value::<String, _>(&name) {
                if let Ok(v) = serde_json::from_str::<Value>(&s) {
                    m.insert(name, v);
                }
            }
        }
    }
    m
}

#[cfg(windows)]
fn save_one(k: &str, val: &Value, _all: &Map<String, Value>) {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    if let Ok((key, _)) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(REG_KEY) {
        if val.is_null() {
            let _ = key.delete_value(k);
        } else {
            let _ = key.set_value(k, &val.to_string());
        }
    }
}

#[cfg(not(windows))]
fn json_path() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    base.join("fs5d_viewer").join("settings.json")
}

#[cfg(not(windows))]
fn load_all() -> Map<String, Value> {
    std::fs::read_to_string(json_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn save_one(_k: &str, _val: &Value, all: &Map<String, Value>) {
    let p = json_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&p, serde_json::to_string_pretty(&Value::Object(all.clone())).unwrap_or_default());
}
