//! Explicit, background release checks and verified installer downloads.

use std::fs::{self, File};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const RELEASES_URL: &str = "https://github.com/iricigor/NoteVibe/releases";
const API_URL: &str = "https://api.github.com/repos/iricigor/NoteVibe/releases/latest";
const DOWNLOAD_PREFIX: &str = "https://github.com/iricigor/NoteVibe/releases/download/";
const MAX_INSTALLER_SIZE: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Update {
    pub version: Version,
    url: String,
    digest: String,
    size: u64,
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
    browser_download_url: String,
    digest: Option<String>,
    size: u64,
}

fn available_update(json: &str, current: &str) -> Result<Option<Update>, String> {
    let release: Release = serde_json::from_str(json)
        .map_err(|error| format!("Could not read GitHub release: {error}"))?;
    let current = Version::parse(current)
        .map_err(|error| format!("Invalid installed version: {error}"))?;
    if release.draft || release.prerelease {
        return Err("GitHub did not return a stable release.".into());
    }
    let installers: Vec<_> = release.assets.into_iter().filter(|asset| {
        asset.name.starts_with("NoteVibe-") && asset.name.ends_with("-windows-x64-setup.exe")
    }).collect();
    if installers.len() != 1 {
        return Err("This release does not contain exactly one Windows x64 installer. Check the releases page.".into());
    }
    let asset = installers.into_iter().next().expect("one installer");
    let version = Version::parse(
        asset.name.strip_prefix("NoteVibe-").expect("installer prefix")
            .strip_suffix("-windows-x64-setup.exe").expect("installer suffix"),
    ).map_err(|error| format!("Invalid release version: {error}"))?;
    if !version.pre.is_empty() {
        return Err("The release installer is not a stable version.".into());
    }
    if version <= current {
        return Ok(None);
    }
    let expected_url = format!("{DOWNLOAD_PREFIX}{}/{}", release.tag_name, asset.name);
    if asset.browser_download_url != expected_url {
        return Err("The installer is not hosted in the NoteVibe GitHub release.".into());
    }
    let digest = asset.digest.and_then(|value| value.strip_prefix("sha256:").map(str::to_owned))
        .filter(|value| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("GitHub did not provide a valid installer SHA-256 checksum.")?;
    if asset.size == 0 || asset.size > MAX_INSTALLER_SIZE {
        return Err("The release installer has an invalid size.".into());
    }
    Ok(Some(Update { version, url: asset.browser_download_url, digest, size: asset.size }))
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(timeout))
        .tls_config(ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls).build())
        .build().into()
}

fn check() -> Result<Option<Update>, String> {
    let mut response = agent(Duration::from_secs(30)).get(API_URL)
        .header("User-Agent", concat!("NoteVibe/", env!("NOTEVIBE_BUILD_VERSION")))
        .header("Accept", "application/vnd.github+json")
        .call().map_err(|error| format!("Could not check GitHub releases: {error}"))?;
    let json = response.body_mut().with_config().limit(1024 * 1024).read_to_string()
        .map_err(|error| format!("Could not read GitHub releases: {error}"))?;
    available_update(&json, env!("NOTEVIBE_BUILD_VERSION"))
}

fn hex_digest(digest: &[u8]) -> String {
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(&mut output, "{byte:02x}").expect("writing to a String cannot fail");
    }
    output
}

fn copy_installer(reader: impl Read, writer: &mut impl Write, update: &Update) -> Result<(), String> {
    let mut reader = reader.take(update.size + 1);
    let mut hash = Sha256::new();
    let mut size = 0;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = reader.read(&mut buffer)
            .map_err(|error| format!("Could not download update: {error}"))?;
        if count == 0 {
            break;
        }
        size += count as u64;
        if size > update.size {
            return Err("The downloaded installer is larger than expected.".into());
        }
        writer.write_all(&buffer[..count])
            .map_err(|error| format!("Could not save update: {error}"))?;
        hash.update(&buffer[..count]);
    }
    if size != update.size || !hex_digest(&hash.finalize()).eq_ignore_ascii_case(&update.digest) {
        return Err("Installer verification failed. Nothing was installed; check again to retry.".into());
    }
    Ok(())
}

fn download(update: &Update) -> Result<PathBuf, String> {
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)
        .map_err(|error| format!("Could not create update directory: {error}"))?.as_nanos();
    let directory = std::env::temp_dir().join(format!("NoteVibe-update-{}-{timestamp}", std::process::id()));
    fs::create_dir(&directory).map_err(|error| format!("Could not create update directory: {error}"))?;
    let path = directory.join("NoteVibe-setup.exe");
    let result = (|| {
        let mut response = agent(Duration::from_secs(600)).get(&update.url)
            .header("User-Agent", "NoteVibe-updater").call()
            .map_err(|error| format!("Could not download update: {error}"))?;
        let mut file = File::create(&path).map_err(|error| format!("Could not save update: {error}"))?;
        copy_installer(response.body_mut().as_reader(), &mut file, update)?;
        file.sync_all().map_err(|error| format!("Could not save update: {error}"))?;
        Ok(path.clone())
    })();
    if result.is_err() {
        if path.exists() && let Err(error) = fs::remove_file(&path) {
            crate::startup::log(&format!("Could not remove incomplete update: {error}"));
        }
        if let Err(error) = fs::remove_dir(&directory) {
            crate::startup::log(&format!("Could not remove update directory: {error}"));
        }
    }
    result
}

pub fn launch_installer(path: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|error| format!("Could not locate NoteVibe: {error}"))?;
    let directory = exe.parent().ok_or("Could not locate NoteVibe's directory.")?;
    let mut target = std::ffi::OsString::from("/DIR=\"");
    target.push(directory);
    target.push("\" /NORESTART");
    let parameters: Vec<u16> = target.encode_wide().chain(Some(0)).collect();
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let verb: Vec<u16> = "open".encode_utf16().chain(Some(0)).collect();
    // SAFETY: All strings are terminated; optional window and directory pointers are null.
    let result = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(), verb.as_ptr(), path.as_ptr(), parameters.as_ptr(),
            std::ptr::null(), windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    } as isize;
    if result <= 32 {
        return Err(format!("Could not open update installer (ShellExecute error {result})."));
    }
    Ok(())
}

pub enum Event {
    Checked(Result<Option<Update>, String>),
    Downloaded(Result<PathBuf, String>),
}

pub fn start(ctx: &eframe::egui::Context, update: Option<Update>) -> Result<mpsc::Receiver<Event>, String> {
    let (sender, receiver) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::Builder::new().name("notevibe-updates".into()).spawn(move || {
        let event = match update {
            Some(update) => Event::Downloaded(download(&update)),
            None => Event::Checked(check()),
        };
        let _ = sender.send(event); // Closing the app abandons the result.
        ctx.request_repaint();
    }).map_err(|error| format!("Could not start update worker: {error}"))?;
    Ok(receiver)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str) -> serde_json::Value {
        let name = format!("NoteVibe-{version}-windows-x64-setup.exe");
        serde_json::json!({
            "tag_name": "build-31", "draft": false, "prerelease": false,
            "assets": [{
                "name": name, "browser_download_url": format!("{DOWNLOAD_PREFIX}build-31/{name}"),
                "digest": format!("sha256:{}", hex_digest(&Sha256::digest(b"installer"))), "size": 9
            }]
        })
    }

    #[test]
    fn compares_installer_versions_not_build_tags_or_lexical_order() {
        assert_eq!(available_update(&release("0.1.31").to_string(), "0.1.9").unwrap().unwrap().version,
            Version::new(0, 1, 31));
        for current in ["0.1.31", "0.1.32", "0.2.0"] {
            assert!(available_update(&release("0.1.31").to_string(), current).unwrap().is_none());
        }
        assert!(available_update(&release("0.1.31").to_string(), "invalid").is_err());
    }

    #[test]
    fn rejects_unusable_or_untrusted_releases() {
        for (field, value) in [
            ("browser_download_url", serde_json::json!("https://example.org/setup.exe")),
            ("digest", serde_json::Value::Null),
            ("size", serde_json::json!(0)),
        ] {
            let mut json = release("0.1.31");
            json["assets"][0][field] = value;
            assert!(available_update(&json.to_string(), "0.1.0").is_err());
        }
        for field in ["draft", "prerelease"] {
            let mut json = release("0.1.31");
            json[field] = true.into();
            assert!(available_update(&json.to_string(), "0.1.0").is_err());
        }
        let mut json = release("0.1.31");
        json["assets"] = serde_json::json!([]);
        assert!(available_update(&json.to_string(), "0.1.0").is_err());
        let mut json = release("0.1.31");
        let asset = json["assets"][0].clone();
        json["assets"].as_array_mut().unwrap().push(asset);
        assert!(available_update(&json.to_string(), "0.1.0").is_err());
        for version in ["invalid", "0.1.31-beta.1"] {
            assert!(available_update(&release(version).to_string(), "0.1.0").is_err());
        }
        assert!(available_update("not json", "0.1.0").is_err());
    }

    #[test]
    fn verifies_download_size_and_checksum_before_installing() {
        let update = available_update(&release("0.1.31").to_string(), "0.1.0").unwrap().unwrap();
        let mut output = Vec::new();
        copy_installer(&b"installer"[..], &mut output, &update).unwrap();
        assert_eq!(output, b"installer");
        for bytes in [&b"truncated"[..], &b"installer-extra"[..], &b"short"[..]] {
            assert!(copy_installer(bytes, &mut Vec::new(), &update).is_err());
        }
    }
}
