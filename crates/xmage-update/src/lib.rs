//! Self-update from the project's GitHub releases.
//!
//! The release workflow (`.github/workflows/release.yml`) publishes, for every
//! `vX.Y.Z` tag, a release with `xmage-gpui.exe` and `xmage-gpui.exe.sha256`.
//! The repo is private, so the API calls carry a read-only token baked in at
//! build time (see `build.rs`). Builds without a token never check.
//!
//! All calls block; run them off the UI thread.
//!
//! Flow: [`cleanup_old`] at startup → [`check`] → [`install`] → [`restart`] and exit.
//! Windows can't overwrite a running exe but can rename it, so `install` moves the
//! running exe to `*.exe.old`, puts the new one in its place, and the next start
//! deletes the old one.

use anyhow::{anyhow, bail, Context, Result};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `owner/name` of the GitHub repo whose releases we follow.
pub const REPO: &str = "JammingDino/xmage-rust";
/// Release asset holding the client exe.
pub const EXE_ASSET: &str = "xmage-gpui.exe";
/// Release asset holding `sha256  xmage-gpui.exe`.
pub const SHA_ASSET: &str = "xmage-gpui.exe.sha256";

const API: &str = "https://api.github.com";
static MASKED_TOKEN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/token.bin"));

/// A newer release than the running build.
#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    pub tag: String,
    /// Release notes (markdown, as written on GitHub).
    pub notes: String,
    /// Size of the exe in bytes.
    pub size: u64,
    /// GitHub release page (needs repo access to open in a browser).
    pub html_url: String,
    exe_url: String,
    sha_url: Option<String>,
}

/// This build's version: the release tag for CI builds, else the crate version.
pub fn current_version() -> Version {
    Version::parse(env!("XMAGE_BUILD_VERSION")).unwrap_or_else(|_| Version::new(0, 0, 0))
}

/// Whether update checks should run: a token is available, it's a release build
/// (or `XMAGE_UPDATE_FORCE=1`), and `XMAGE_NO_UPDATE` is not set.
pub fn enabled() -> bool {
    if std::env::var_os("XMAGE_NO_UPDATE").is_some() {
        return false;
    }
    let forced = std::env::var("XMAGE_UPDATE_FORCE").is_ok_and(|v| v == "1");
    (forced || !cfg!(debug_assertions)) && token().is_some()
}

/// The token: `XMAGE_UPDATE_TOKEN` at run time (for testing), else the baked-in one.
fn token() -> Option<String> {
    if let Ok(t) = std::env::var("XMAGE_UPDATE_TOKEN") {
        if !t.trim().is_empty() {
            return Some(t.trim().to_string());
        }
    }
    let t: Vec<u8> = MASKED_TOKEN.iter().zip(mask_key(MASKED_TOKEN.len())).map(|(b, k)| b ^ k).collect();
    String::from_utf8(t).ok().filter(|t| !t.is_empty())
}

// Keep in sync with `build.rs::mask_key`.
fn mask_key(n: usize) -> impl Iterator<Item = u8> {
    let mut s: u32 = 0x9e37_79b9;
    (0..n).map(move |_| {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        (s >> 11) as u8
    })
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        // Asset downloads redirect to a signed storage URL that must not get our token.
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(60))
        .user_agent(concat!("xmage-rust-updater/", env!("CARGO_PKG_VERSION")))
        .build()
}

fn api_get(url: &str, accept: &str) -> Result<ureq::Response> {
    let token = token().ok_or_else(|| anyhow!("no update token in this build"))?;
    match agent()
        .get(url)
        .set("Authorization", &format!("Bearer {token}"))
        .set("Accept", accept)
        .set("X-GitHub-Api-Version", "2022-11-28")
        .call()
    {
        Ok(r) => Ok(r),
        Err(ureq::Error::Status(401, _)) => bail!("the update token was rejected (expired or revoked)"),
        Err(ureq::Error::Status(code, r)) => Err(anyhow!("GitHub answered {code} {} for {url}", r.status_text())),
        Err(e) => Err(anyhow!("can't reach GitHub: {e}")),
    }
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    url: String,
    size: u64,
}

fn parse_release(json: &str) -> Result<Option<Release>> {
    let r: GhRelease = serde_json::from_str(json).context("bad release JSON")?;
    let version = Version::parse(r.tag_name.trim_start_matches('v')).with_context(|| format!("tag {:?} is not vX.Y.Z", r.tag_name))?;
    let Some(exe) = r.assets.iter().find(|a| a.name == EXE_ASSET) else {
        tracing::warn!("release {} has no {EXE_ASSET}", r.tag_name);
        return Ok(None);
    };
    Ok(Some(Release {
        version,
        tag: r.tag_name.clone(),
        notes: r.body.unwrap_or_default(),
        size: exe.size,
        html_url: r.html_url,
        exe_url: exe.url.clone(),
        sha_url: r.assets.iter().find(|a| a.name == SHA_ASSET).map(|a| a.url.clone()),
    }))
}

/// The latest published release, if it is newer than this build.
pub fn check() -> Result<Option<Release>> {
    let url = format!("{API}/repos/{REPO}/releases/latest");
    let resp = match api_get(&url, "application/vnd.github+json") {
        Ok(r) => r,
        // No release published yet.
        Err(e) if e.to_string().contains(" 404 ") => return Ok(None),
        Err(e) => return Err(e),
    };
    let body = resp.into_string().context("reading release")?;
    Ok(parse_release(&body)?.filter(|r| r.version > current_version()))
}

/// Open a release asset for reading: the API answers 302 to a signed URL,
/// which we follow without the token.
fn open_asset(url: &str) -> Result<Box<dyn Read + Send + Sync>> {
    let r = api_get(url, "application/octet-stream")?;
    if (300..400).contains(&r.status()) {
        let loc = r.header("Location").ok_or_else(|| anyhow!("redirect without Location"))?.to_string();
        let r = agent().get(&loc).call().map_err(|e| anyhow!("download failed: {e}"))?;
        return Ok(r.into_reader());
    }
    Ok(r.into_reader())
}

fn exe_paths() -> Result<(PathBuf, PathBuf, PathBuf)> {
    let exe = std::env::current_exe().context("locating the running exe")?;
    let name = exe.file_name().ok_or_else(|| anyhow!("exe has no file name"))?.to_string_lossy().to_string();
    Ok((exe.with_file_name(format!("{name}.new")), exe.with_file_name(format!("{name}.old")), exe))
}

/// Download `r`, check its size and SHA-256, and swap it in for the running exe.
/// `progress(done, total)` is called as bytes arrive. Returns the exe path to restart.
pub fn install(r: &Release, progress: &dyn Fn(u64, u64)) -> Result<PathBuf> {
    let (new, old, exe) = exe_paths()?;

    let expected = match &r.sha_url {
        Some(u) => {
            let mut s = String::new();
            open_asset(u)?.read_to_string(&mut s).context("reading checksum")?;
            Some(s.split_whitespace().next().unwrap_or_default().to_ascii_lowercase())
        }
        None => None,
    };

    let mut src = open_asset(&r.exe_url)?;
    let mut dst = std::fs::File::create(&new).with_context(|| format!("can't write {}", new.display()))?;
    let mut hash = Sha256::new();
    let (mut done, mut buf) = (0u64, vec![0u8; 64 * 1024]);
    progress(0, r.size);
    loop {
        let n = src.read(&mut buf).context("download interrupted")?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
        done += n as u64;
        progress(done, r.size);
    }
    dst.sync_all()?;
    drop(dst);

    let fail = |msg: String| {
        let _ = std::fs::remove_file(&new);
        Err(anyhow!(msg))
    };
    if done != r.size {
        return fail(format!("download was {done} bytes, expected {}", r.size));
    }
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    match expected {
        Some(e) if e != got => return fail(format!("checksum mismatch (got {got}, expected {e})")),
        None => tracing::warn!("release {} has no {SHA_ASSET}; size check only", r.tag),
        _ => {}
    }

    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).with_context(|| format!("can't move {} aside", exe.display()))?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(anyhow!("can't put the new exe in place: {e}"));
    }
    Ok(exe)
}

/// Start `exe` with this process's arguments. The caller should exit right after.
pub fn restart(exe: &Path) -> Result<()> {
    std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .spawn()
        .with_context(|| format!("can't start {}", exe.display()))?;
    Ok(())
}

/// Remove the exe an earlier update left behind (and any half-finished download).
/// Retries for a few seconds in the background, since the old process may still be exiting.
pub fn cleanup_old() {
    let Ok((new, old, _)) = exe_paths() else { return };
    let _ = std::fs::remove_file(&new);
    if !old.exists() {
        return;
    }
    let _ = std::thread::Builder::new().name("update-cleanup".into()).spawn(move || {
        for _ in 0..20 {
            if std::fs::remove_file(&old).is_ok() || !old.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_round_trips() {
        let t = b"github_pat_example";
        let m: Vec<u8> = t.iter().zip(mask_key(t.len())).map(|(b, k)| b ^ k).collect();
        assert_ne!(&m[..], &t[..]);
        let back: Vec<u8> = m.iter().zip(mask_key(m.len())).map(|(b, k)| b ^ k).collect();
        assert_eq!(&back[..], &t[..]);
    }

    #[test]
    fn parses_release() {
        let j = r#"{"tag_name":"v0.3.1","body":"notes","html_url":"https://x","assets":[
            {"name":"xmage-gpui.exe","url":"https://api/a/1","size":123},
            {"name":"xmage-gpui.exe.sha256","url":"https://api/a/2","size":80}]}"#;
        let r = parse_release(j).unwrap().unwrap();
        assert_eq!(r.version, Version::new(0, 3, 1));
        assert_eq!(r.size, 123);
        assert_eq!(r.sha_url.as_deref(), Some("https://api/a/2"));
        assert!(r.version > Version::new(0, 1, 0));
    }

    #[test]
    fn release_without_exe_is_ignored() {
        let j = r#"{"tag_name":"v9.0.0","assets":[]}"#;
        assert!(parse_release(j).unwrap().is_none());
    }

    #[test]
    fn version_is_semver() {
        let _ = current_version();
        assert!(Version::parse(env!("XMAGE_BUILD_VERSION")).is_ok());
    }
}
