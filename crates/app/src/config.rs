//! App settings: `~/.config/mediaorg/app.toml` (machine list, theme).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineConfig {
    pub name: String,
    pub server: String,
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default)]
    pub machine: Vec<MachineConfig>,
    /// Legacy v1 fields, migrated automatically into `machine[0]` on load.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    pub theme: ThemeChoice,
}

impl AppConfig {
    /// Migrate legacy v1 `server`/`token` fields into `machine`. Returns true if changed.
    pub fn migrate_legacy(&mut self) -> bool {
        if self.machine.is_empty()
            && let Some(server) = self.server.take().filter(|s| !s.trim().is_empty())
        {
            let token = self.token.take().unwrap_or_default();
            let name = default_machine_name(&server);
            self.machine.push(MachineConfig {
                name,
                server,
                token,
            });
            return true;
        }
        false
    }
}

pub fn default_machine_name(server: &str) -> String {
    let host = server
        .split("://")
        .nth(1)
        .unwrap_or(server)
        .split(['/', ':'])
        .next()
        .unwrap_or("")
        .trim();
    if host.is_empty() {
        return "server".into();
    }
    if matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
        return "local".into();
    }
    host.strip_suffix(".local").unwrap_or(host).to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
}

/// `$GAMEORG_APP_CONFIG` (for development and testing), else
/// `~/.config/gameorg/app.toml`.
fn path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("GAMEORG_APP_CONFIG") {
        return Some(PathBuf::from(p));
    }
    directories::ProjectDirs::from("", "", "gameorg").map(|d| d.config_dir().join("app.toml"))
}

/// The saved config, or `None` on first launch.
pub fn load() -> Option<AppConfig> {
    let text = std::fs::read_to_string(path()?).ok()?;
    let mut cfg: AppConfig = toml::from_str(&text).ok()?;
    if cfg.migrate_legacy() {
        let _ = save(&cfg);
    }
    Some(cfg)
}

pub fn save(cfg: &AppConfig) -> Result<(), String> {
    let p = path().ok_or("no config folder on this system")?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    }
    let text = toml::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    std::fs::write(&p, text).map_err(|e| format!("writing {}: {e}", p.display()))?;
    // The token grants access to the library catalog; keep it private.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_legacy_v1_config() {
        let raw = r#"
server = "http://plexbox.local:8740"
token = "secret-token-1234"
theme = "dark"
"#;
        let mut cfg: AppConfig = toml::from_str(raw).unwrap();
        assert!(cfg.migrate_legacy());
        assert_eq!(cfg.machine.len(), 1);
        assert_eq!(cfg.machine[0].name, "plexbox");
        assert_eq!(cfg.machine[0].server, "http://plexbox.local:8740");
        assert_eq!(cfg.machine[0].token, "secret-token-1234");
        assert!(cfg.server.is_none());
        assert!(cfg.token.is_none());
    }

    #[test]
    fn parses_multi_machine_config() {
        let raw = r#"
theme = "light"

[[machine]]
name = "plexbox"
server = "http://plexbox.local:8740"
token = "tok1"

[[machine]]
name = "gamerig"
server = "http://gamerig.local:8740"
token = "tok2"
"#;
        let mut cfg: AppConfig = toml::from_str(raw).unwrap();
        assert!(!cfg.migrate_legacy());
        assert_eq!(cfg.machine.len(), 2);
        assert_eq!(cfg.machine[0].name, "plexbox");
        assert_eq!(cfg.machine[1].name, "gamerig");
        assert_eq!(cfg.theme, ThemeChoice::Light);
    }
}
