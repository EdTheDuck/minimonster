//! %APPDATA%\MiniMonster\config.toml

use serde::Deserialize;
use std::path::{Path, PathBuf};

const DEFAULT_TOML: &str = r#"# MiniMonster settings. Delete this file to get the defaults back.

# Screen pixels per art pixel at 100% display scaling. The pet is 64 art pixels tall.
scale = 1

# Let the pet land on window title bars and walk along them.
walk_on_windows = true

# Count Ollama and LM Studio tokens through a proxy on this machine (see README).
local_model_proxy = false

# Seconds between scans of the AI tools' log files.
poll_secs = 5

# Extra log locations, scanned on top of the defaults.
[paths]
claude_code = []        # folders holding Claude Code *.jsonl session files
codex = []              # folders holding Codex CLI rollout-*.jsonl files
gemini_telemetry = ""   # empty means %USERPROFILE%\.gemini\telemetry.log

# Ports for the local model proxy. Point your clients at `listen`;
# `upstream` is where the real server runs.
[proxy]
ollama = { listen = 11435, upstream = 11434 }
lmstudio = { listen = 1235, upstream = 1234 }
"#;

#[derive(Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub scale: u32,
    pub walk_on_windows: bool,
    pub local_model_proxy: bool,
    pub poll_secs: u64,
    pub paths: Paths,
    pub proxy: ProxyPorts,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct ProxyPorts {
    pub ollama: Ports,
    pub lmstudio: Ports,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Ports {
    pub listen: u16,
    pub upstream: u16,
}

impl Default for ProxyPorts {
    fn default() -> Self {
        ProxyPorts {
            ollama: Ports { listen: 11435, upstream: 11434 },
            lmstudio: Ports { listen: 1235, upstream: 1234 },
        }
    }
}

#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Paths {
    pub claude_code: Vec<PathBuf>,
    pub codex: Vec<PathBuf>,
    pub gemini_telemetry: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            scale: 1,
            walk_on_windows: true,
            local_model_proxy: false,
            poll_secs: 5,
            paths: Paths::default(),
            proxy: ProxyPorts::default(),
        }
    }
}

/// Writes the commented defaults on first run. A broken file is logged and left
/// alone, and the app runs on defaults.
pub fn load(path: &Path) -> Config {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text).unwrap_or_else(|e| {
            crate::log(&format!("config.toml ignored: {e}"));
            Config::default()
        }),
        Err(_) => {
            let _ = std::fs::write(path, DEFAULT_TOML);
            Config::default()
        }
    }
}

/// Rewrites one top-level `key = value` line, keeping the user's comments and layout.
pub fn save_value(path: &Path, key: &str, value: &str) {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let line = format!("{key} = {value}");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let is_key = |l: &String| l.split('=').next().is_some_and(|k| k.trim() == key);
    match lines.iter().position(is_key) {
        Some(i) => lines[i] = line,
        // Top-level keys must come before the first [table].
        None => {
            let at = lines.iter().position(|l| l.trim_start().starts_with('[')).unwrap_or(lines.len());
            lines.insert(at, line);
        }
    }
    if let Err(e) = std::fs::write(path, lines.join("\n") + "\n") {
        crate::log(&format!("saving config.toml: {e}"));
    }
}

impl Config {
    pub fn proxy_routes(&self) -> Vec<crate::proxy::Route> {
        let p = &self.proxy;
        vec![
            crate::proxy::Route { source: "ollama", listen: p.ollama.listen, upstream: p.ollama.upstream },
            crate::proxy::Route { source: "lmstudio", listen: p.lmstudio.listen, upstream: p.lmstudio.upstream },
        ]
    }

    pub fn roots(&self) -> crate::watcher::Roots {
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from);

        let mut claude = vec![home.join(".claude").join("projects")];
        claude.extend(env("CLAUDE_CONFIG_DIR").map(|d| d.join("projects")));
        claude.extend(self.paths.claude_code.iter().cloned());
        claude.sort();
        claude.dedup();

        let mut codex = vec![env("CODEX_HOME").unwrap_or_else(|| home.join(".codex")).join("sessions")];
        codex.extend(self.paths.codex.iter().cloned());
        codex.sort();
        codex.dedup();

        let gemini = if self.paths.gemini_telemetry.as_os_str().is_empty() {
            home.join(".gemini").join("telemetry.log")
        } else {
            self.paths.gemini_telemetry.clone()
        };
        crate::watcher::Roots { claude, codex, gemini }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_file_matches_default_struct() {
        assert_eq!(toml::from_str::<Config>(DEFAULT_TOML).unwrap(), Config::default());
        assert_eq!(toml::from_str::<Config>("scale = 3").unwrap().poll_secs, 5);
    }

    #[test]
    fn save_value_replaces_or_inserts_before_tables() {
        let path = std::env::temp_dir().join(format!("minimonster-cfg-{}.toml", std::process::id()));
        std::fs::write(&path, "# hi\nscale = 3\n\n[paths]\ncodex = []\n").unwrap();
        save_value(&path, "walk_on_windows", "false");
        save_value(&path, "scale", "4");
        let text = std::fs::read_to_string(&path).unwrap();
        let cfg: Config = toml::from_str(&text).unwrap();
        assert_eq!((cfg.scale, cfg.walk_on_windows), (4, false));
        assert!(text.starts_with("# hi\n"));
        std::fs::remove_file(&path).unwrap();
    }
}
