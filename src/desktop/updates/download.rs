//! A download is a file for the user to inspect, never an instruction to run it.
use super::{Download, PROJECT, Target};
use reqwest::{StatusCode, Url, redirect};
use ring::digest::{Context, SHA256};
use std::{io, path::PathBuf, time::Duration};
use tempfile::NamedTempFile;
use tokio::io::{AsyncWriteExt, BufWriter};

const MAX_BYTES: u64 = 256 * 1024 * 1024;
const INVALID: &str = "Could not verify the download. Open Releases in your browser.";
const NETWORK: &str = "Download failed. Retry or open Releases in your browser.";
const FOLDER: &str =
    "Cannot save here. Choose a different folder or open Releases in your browser.";
const EXISTS: &str = "This file already exists. Choose a different folder.";

// Validate the complete initial URL and filename together. Never take a path
// from a redirect, Content-Disposition, or any other response header.
fn validate(download: &Download, target: Target) -> Option<[u8; 32]> {
    let (tag, name) = download
        .url
        .strip_prefix(&format!("https://github.com/{PROJECT}/releases/download/v"))?
        .split_once('/')?;
    let version = semver::Version::parse(tag).ok()?;
    let suffix = name.strip_prefix(&format!("DataStudio-{version}-"))?;
    let compatible = target.packages().iter().any(|&(_, s)| s == suffix)
        || (matches!(target, Target::Windows) && suffix == "windows-x64.exe");
    if !compatible
        || !version.build.is_empty()
        || name != download.name
        || name.len() > 240
        || !(1..=MAX_BYTES).contains(&download.size)
    {
        return None;
    }
    download.digest
}

fn asset_redirect(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("release-assets.githubusercontent.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

#[cfg(target_os = "macos")]
fn mark(file: &NamedTempFile) -> io::Result<()> {
    use rustix::fs::{XattrFlags, fsetxattr};
    use std::time::{SystemTime, UNIX_EPOCH};
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let value = format!("0081;{:x};DataStudio;", now.as_secs());
    fsetxattr(
        file.as_file(),
        "com.apple.quarantine",
        value.as_bytes(),
        XattrFlags::empty(),
    )?;
    Ok(())
}

#[cfg(windows)]
fn mark(file: &NamedTempFile) -> io::Result<()> {
    use std::io::Write;
    let mut path = file.path().as_os_str().to_owned();
    path.push(":Zone.Identifier");
    let mut zone = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    zone.write_all(b"[ZoneTransfer]\r\nZoneId=3\r\n")?;
    zone.sync_all()
}

fn publish(
    file: NamedTempFile,
    destination: PathBuf,
    remaining: u64,
    hash: Context,
    expected: [u8; 32],
) -> Result<PathBuf, &'static str> {
    if remaining != 0 || hash.finish().as_ref() != expected {
        return Err(INVALID);
    }
    #[cfg(any(target_os = "macos", windows))]
    mark(&file).map_err(
        |_| "Could not mark this download for safety checks. Open Releases in your browser.",
    )?;
    file.persist_noclobber(&destination).map_err(|e| {
        if e.error.kind() == io::ErrorKind::AlreadyExists {
            EXISTS
        } else {
            FOLDER
        }
    })?;
    Ok(destination)
}

pub(in crate::desktop) async fn save(
    download: Download,
    directory: PathBuf,
) -> Result<PathBuf, &'static str> {
    let expected = validate(&download, Target::current().ok_or(INVALID)?).ok_or(INVALID)?;
    if !directory.is_absolute()
        || !tokio::fs::symlink_metadata(&directory)
            .await
            .map_err(|_| FOLDER)?
            .is_dir()
    {
        return Err(FOLDER);
    }
    let directory = tokio::fs::canonicalize(directory)
        .await
        .map_err(|_| FOLDER)?;
    let destination = directory.join(&download.name);
    match tokio::fs::symlink_metadata(&destination).await {
        Ok(_) => return Err(EXISTS),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err(FOLDER),
    }
    let client = reqwest::Client::builder()
        .https_only(true)
        .referer(false)
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() == 1 && asset_redirect(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .timeout(Duration::from_secs(300))
        .user_agent(concat!("DataStudio/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| NETWORK)?;
    let mut response = client.get(download.url).send().await.map_err(|_| NETWORK)?;
    if response.status() != StatusCode::OK {
        return Err(NETWORK);
    }
    if response
        .content_length()
        .is_some_and(|n| n != download.size)
    {
        return Err(INVALID);
    }
    // Keep the temporary name private and on the destination volume. Both
    // guards stay owned by this future through every cancellable operation.
    let mut builder = tempfile::Builder::new();
    builder.prefix(".datastudio-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let staging = builder.tempdir_in(directory).map_err(|_| FOLDER)?;
    let file = NamedTempFile::new_in(staging.path()).map_err(|_| FOLDER)?;
    let handle = file.as_file().try_clone().map_err(|_| FOLDER)?;
    let mut writer = BufWriter::with_capacity(128 * 1024, tokio::fs::File::from_std(handle));
    let mut hash = Context::new(&SHA256);
    let mut remaining = download.size;
    while let Some(bytes) = response.chunk().await.map_err(|_| NETWORK)? {
        remaining = remaining.checked_sub(bytes.len() as u64).ok_or(INVALID)?;
        hash.update(&bytes);
        writer.write_all(&bytes).await.map_err(|_| FOLDER)?;
    }
    writer.flush().await.map_err(|_| FOLDER)?;
    writer.get_ref().sync_all().await.map_err(|_| FOLDER)?;
    drop(writer);
    // No detached rename job can publish a file after cancellation.
    publish(file, destination, remaining, hash, expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn only_the_exact_release_asset_and_its_cdn_are_allowed() {
        let name = "DataStudio-1.2.3-preview.1-macos-arm64.dmg";
        let mut asset = Download {
            name: name.into(),
            url: format!("https://github.com/{PROJECT}/releases/download/v1.2.3-preview.1/{name}"),
            size: 12,
            digest: Some([7; 32]),
            label: "DMG",
        };
        let valid = |item: &Download| validate(item, Target::MacArm);
        assert_eq!(valid(&asset), Some([7; 32]));
        assert_eq!(validate(&asset, Target::MacIntel), None);
        for bad in [
            asset.url.replace("github.com", "github.com.example.org"),
            asset.url.replace("https:", "http:"),
            asset.url.replace("/v1.", "/v2."),
        ] {
            assert_eq!(
                valid(&Download {
                    url: bad,
                    ..asset.clone()
                }),
                None
            );
        }
        for size in [0, MAX_BYTES + 1] {
            assert_eq!(
                valid(&Download {
                    size,
                    ..asset.clone()
                }),
                None
            );
        }
        asset.name = "../bad.exe".into();
        assert_eq!(valid(&asset), None);
        let allowed = |s| asset_redirect(&Url::parse(s).unwrap());
        assert!(allowed(
            "https://release-assets.githubusercontent.com/file?signature=value"
        ));
        assert!(!allowed(
            "https://release-assets.githubusercontent.com.evil.test/file"
        ));
        assert!(!allowed(
            "https://x@release-assets.githubusercontent.com/file"
        ));
        assert!(!allowed(
            "https://release-assets.githubusercontent.com:8080/file"
        ));
        assert!(!allowed("http://release-assets.githubusercontent.com/file"));
    }

    #[test]
    fn only_verified_complete_bytes_can_be_saved_and_never_replace_a_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("release.dmg");
        let save_fixture = |remaining, digest| {
            let mut file = NamedTempFile::new_in(directory.path()).unwrap();
            let mut hash = Context::new(&SHA256);
            for chunk in [b"abc", b"def"] {
                hash.update(chunk);
                file.write_all(chunk).unwrap();
            }
            publish(file, path.clone(), remaining, hash, digest)
        };
        let valid = ring::digest::digest(&SHA256, b"abcdef")
            .as_ref()
            .try_into()
            .unwrap();
        assert_eq!(save_fixture(1, valid), Err(INVALID));
        assert_eq!(save_fixture(0, [0; 32]), Err(INVALID));
        assert_eq!(directory.path().read_dir().unwrap().count(), 0);
        assert_eq!(save_fixture(0, valid), Ok(path.clone()));
        #[cfg(target_os = "macos")]
        assert!(rustix::fs::getxattr_query(&path, "com.apple.quarantine").unwrap() > 0);
        #[cfg(windows)]
        assert!(
            std::fs::read_to_string(path.with_file_name("release.dmg:Zone.Identifier"))
                .unwrap()
                .contains("ZoneId=3")
        );
        std::fs::write(&path, b"existing").unwrap();
        assert_eq!(save_fixture(0, valid), Err(EXISTS));
        assert_eq!(std::fs::read(path).unwrap(), b"existing");
    }
}
