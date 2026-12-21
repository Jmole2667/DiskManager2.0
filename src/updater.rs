// The stable GitHub release channel is the sole update source.
// An unsigned installer is trusted through HTTPS, repository ownership and the
// GitHub-provided SHA-256 asset digest, not an independent publisher signature.
use reqwest::{blocking::Client, redirect::Policy};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{error::Error, fs, io::{Read, Write}, path::PathBuf, process::Command, time::Duration};
use tempfile::TempDir;

const API: &str = "https://api.github.com/repos/Jmole2667/DiskManager2.0/releases/latest";
const DOWNLOAD: &str = "https://github.com/Jmole2667/DiskManager2.0/releases/download";
const NAME: &str = "DiskForge-Setup.exe";
const MAX_BYTES: u64 = 150 * 1024 * 1024;
const MAX_METADATA: u64 = 1024 * 1024;
pub const INTERVAL: Duration = Duration::from_secs(15 * 60);

#[link(name = "shell32")]
extern "system" { fn IsUserAnAdmin() -> i32; }

pub fn installed_dir() -> Option<PathBuf> {
    if unsafe { IsUserAnAdmin() } != 0 { return None; }
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("MoleDisk");
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    if exe == dir.join("moledisk.exe").canonicalize().ok()?
        && dir.join("unins000.exe").is_file() { Some(dir) } else { None }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}
pub struct Pending {
    pub version: Version,
    dir: TempDir,
    digest: String,
    size: u64,
}
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

fn newer_tag(tag: &str, current: &str) -> Option<Version> {
    let version = Version::parse(tag.strip_prefix('v')?).ok()?;
    if !version.pre.is_empty() || !version.build.is_empty() { return None; }
    (version > Version::parse(current).ok()?).then_some(version)
}
fn valid_digest(digest: &str) -> bool {
    digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
}
fn trusted_url(url: &reqwest::Url) -> bool {
    url.scheme() == "https" && url.port().is_none() && url.username().is_empty()
        && url.password().is_none() && matches!(url.host_str(), Some(
            "github.com" | "api.github.com" | "release-assets.githubusercontent.com"
            | "objects.githubusercontent.com" | "github-releases.githubusercontent.com"))
}
fn matches_file(path: &std::path::Path, digest: &str, size: u64) -> Result<()> {
    let mut file = fs::File::open(path)?;
    if file.metadata()?.len() != size { return Err("Installer size mismatch".into()); }
    let mut hash = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 { break; }
        hash.update(&buf[..n]);
    }
    if !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(digest) {
        return Err("Installer SHA-256 mismatch".into());
    }
    Ok(())
}
pub fn check() -> Result<Option<Pending>> {
    let client = Client::builder()
        .user_agent(concat!("DiskForge/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 || !trusted_url(attempt.url()) {
                attempt.error("Untrusted release redirect")
            } else { attempt.follow() }
        })).build()?;
    let response = client.get(API).header("Accept", "application/vnd.github+json").send()?;
    if response.status() == reqwest::StatusCode::NOT_FOUND { return Ok(None); }
    let response = response.error_for_status()?;
    let mut data = Vec::new();
    response.take(MAX_METADATA + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_METADATA { return Err("Release metadata too large".into()); }
    let release: Release = serde_json::from_slice(&data)?;
    if release.draft || release.prerelease { return Ok(None); }
    let Some(version) = newer_tag(&release.tag_name, env!("CARGO_PKG_VERSION")) else { return Ok(None); };
    let asset = release.assets.iter().find(|a| a.name == NAME).ok_or("Release does not contain the installer")?;
    let expected = format!("{}/{}/{}", DOWNLOAD, release.tag_name, NAME);
    if asset.browser_download_url != expected || asset.size == 0 || asset.size > MAX_BYTES {
        return Err("Unexpected installer URL or size".into());
    }
    let digest = asset.digest.as_deref().and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| valid_digest(s)).ok_or("Release does not contain a valid SHA-256 digest")?;
    let dir = tempfile::Builder::new().prefix("moledisk-update-").tempdir()?;
    let path = dir.path().join(NAME);
    let mut response = client.get(expected).send()?.error_for_status()?.take(asset.size + 1);
    let mut file = fs::OpenOptions::new().create_new(true).write(true).open(&path)?;
    let copied = std::io::copy(&mut response, &mut file)?;
    file.flush()?;
    file.sync_all()?;
    drop(file);
    if copied != asset.size { return Err("Download size mismatch".into()); }
    matches_file(&path, digest, asset.size)?;
    Ok(Some(Pending { version, dir, digest: digest.to_owned(), size: asset.size }))
}
impl Pending {
    pub fn launch(self) -> Result<()> {
        let installed = installed_dir().ok_or("Updates require a standard-user installed copy")?;
        let path = self.dir.path().join(NAME);
        matches_file(&path, &self.digest, self.size)?;
        Command::new(&path)
            .args(["/SP-", "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART",
                   "/CLOSEAPPLICATIONS", "/NORESTARTAPPLICATIONS", "/MOLEDISKUPDATE=1"])
            .arg(format!("/DIR={}", installed.display()))
            .arg(format!("/LOG={}", installed.join("update.log").display()))
            .spawn()?;
        // Inno Setup needs the file after this process exits. It remains in
        // the user's temporary folder and can be cleaned by Windows.
        let _ = self.dir.keep();
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn only_stable_new_versions() {
        assert!(newer_tag("v0.2.0", "0.1.0").is_some());
        for tag in ["0.2.0", "v0.1.0", "v0.0.9", "v1.0.0-rc.1", "v1.0.0+build", "v../../evil"] {
            assert!(newer_tag(tag, "0.1.0").is_none(), "{tag}");
        }
    }
    #[test] fn reject_untrusted_redirects() {
        for url in ["http://github.com", "https://github.com.evil.example", "https://evil.example", "https://github.com:8443"] {
            assert!(!trusted_url(&reqwest::Url::parse(url).unwrap()));
        }
        assert!(trusted_url(&reqwest::Url::parse("https://release-assets.githubusercontent.com/a").unwrap()));
    }
    #[test] fn rejects_modified_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("setup.exe");
        fs::write(&path, b"test").unwrap();
        let digest = format!("{:x}", Sha256::digest(b"test"));
        assert!(matches_file(&path, &digest, 4).is_ok());
        fs::write(&path, b"evil").unwrap();
        assert!(matches_file(&path, &digest, 4).is_err());
    }
}
