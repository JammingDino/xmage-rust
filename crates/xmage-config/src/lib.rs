//! Shared `config.toml` loader. Looks for `config.local.toml`, then
//! `config.toml`, in the current directory and each parent up to the
//! workspace root, so every binary sees the same settings.

use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server: Server,
    pub client: Client,
    pub mage: Mage,
    pub plugins: Plugins,
    pub cards: Cards,
    /// Directory the config file was loaded from; relative paths resolve here.
    #[serde(skip)]
    pub root: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Server {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Client {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Mage {
    pub checkout: String,
    pub repo: String,
    pub branch: String,
    pub maven: String,
    pub java_home: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Plugins {
    pub dir: String,
}

/// Card data for the client: the index written by `xmage-sync cards`, the
/// Java client's per-set image zips, and the XMage card db the index comes from.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Cards {
    pub index: String,
    pub images: String,
    pub db: String,
}

impl Default for Cards {
    fn default() -> Self {
        Cards {
            index: "data/cards.idx".into(),
            images: "../xmage/mage-client/plugins/images".into(),
            db: "../xmage/mage-server/db/cards.h2.mv.db".into(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            server: Server::default(),
            client: Client::default(),
            mage: Mage::default(),
            plugins: Plugins::default(),
            cards: Cards::default(),
            root: std::env::current_dir().unwrap_or_default(),
        }
    }
}
impl Default for Server {
    fn default() -> Self {
        Server { host: "localhost".into(), port: 17171 }
    }
}
impl Default for Client {
    fn default() -> Self {
        Client { username: "rustplayer".into(), password: String::new() }
    }
}
impl Default for Mage {
    fn default() -> Self {
        Mage {
            checkout: "vendor/mage".into(),
            repo: "https://github.com/magefree/mage.git".into(),
            branch: "master".into(),
            maven: String::new(),
            java_home: String::new(),
        }
    }
}
impl Default for Plugins {
    fn default() -> Self {
        Plugins { dir: "plugins".into() }
    }
}

impl Config {
    /// Load from the nearest directory containing `config.local.toml` or
    /// `config.toml`: first the current directory and its parents, then the
    /// executable's directory and its parents (so a double-clicked exe still
    /// finds the workspace config). Relative paths in the file (plugins,
    /// checkout) resolve against the directory the file was found in.
    pub fn load() -> Self {
        let mut starts = Vec::new();
        if let Ok(cwd) = std::env::current_dir() {
            starts.push(cwd);
        }
        if let Some(exe_dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
            starts.push(exe_dir);
        }
        for s in &starts {
            if let Some(c) = Self::find_from(s) {
                return c;
            }
        }
        Config::default()
    }

    pub fn load_from(start: &Path) -> Self {
        Self::find_from(start).unwrap_or_default()
    }

    /// The config in `start` or its nearest parent, if any.
    pub fn find_from(start: &Path) -> Option<Self> {
        let mut dir = Some(start);
        while let Some(d) = dir {
            for name in ["config.local.toml", "config.toml"] {
                let p = d.join(name);
                if let Ok(text) = std::fs::read_to_string(&p) {
                    match toml::from_str::<Config>(&text) {
                        Ok(mut c) => {
                            c.root = d.to_path_buf();
                            return Some(c);
                        }
                        Err(e) => eprintln!("warning: {}: {e}", p.display()),
                    }
                }
            }
            dir = d.parent();
        }
        None
    }

    /// Resolve a configured path relative to the config file's directory.
    pub fn path(&self, p: &str) -> PathBuf {
        let pb = PathBuf::from(p);
        if pb.is_absolute() { pb } else { self.root.join(pb) }
    }

    pub fn checkout_dir(&self) -> PathBuf {
        self.path(&self.mage.checkout)
    }

    pub fn plugins_dir(&self) -> PathBuf {
        self.path(&self.plugins.dir)
    }

    pub fn cards_index(&self) -> PathBuf {
        self.path(&self.cards.index)
    }

    pub fn card_images_dir(&self) -> PathBuf {
        self.path(&self.cards.images)
    }

    pub fn cards_db(&self) -> PathBuf {
        self.path(&self.cards.db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_config_in_parent_and_resolves_paths_there() {
        let base = std::env::temp_dir().join(format!("xmage-config-test-{}", std::process::id()));
        let deep = base.join("target").join("release");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(base.join("config.toml"), "[server]\nport = 1234\n[plugins]\ndir = \"plug\"\n").unwrap();
        let c = Config::find_from(&deep).expect("found");
        assert_eq!(c.server.port, 1234);
        assert_eq!(c.plugins_dir(), base.join("plug"));
        assert!(Config::find_from(&std::path::PathBuf::from("Z:\\definitely\\missing")).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }
}
