pub(super) mod download;

use semver::Version;
use serde::Deserialize;
use std::time::Duration;

const PROJECT: &str = "ThantThureinHtut/Database-Studio";
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Clone, Copy)]
pub(super) enum Target {
    MacArm,
    MacIntel,
    Windows,
    Linux,
}

impl Target {
    pub(super) fn current() -> Option<Self> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => Some(Self::MacArm),
            ("macos", "x86_64") => Some(Self::MacIntel),
            ("windows", "x86_64") => Some(Self::Windows),
            ("linux", "x86_64") => Some(Self::Linux),
            _ => None,
        }
    }

    fn packages(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::MacArm => &[("Download DMG", "macos-arm64.dmg")],
            Self::MacIntel => &[("Download DMG", "macos-x86_64.dmg")],
            Self::Windows => &[
                ("Download Setup", "windows-x64-setup.exe"),
                ("Download Portable", "windows-x64-portable.zip"),
            ],
            Self::Linux => &[
                ("Download AppImage", "linux-x86_64.AppImage"),
                ("Download Ubuntu DEB", "ubuntu-amd64.deb"),
            ],
        }
    }
}

#[derive(Debug)]
pub(super) struct Update {
    pub version: Version,
    pub downloads: Vec<Download>,
    pub notes_url: String,
}

#[derive(Clone, Debug)]
pub(super) struct Download {
    pub name: String,
    pub size: u64,
    pub digest: Option<[u8; 32]>,
    pub label: &'static str,
    pub url: String,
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
    state: String,
    size: u64,
    digest: Option<String>,
}

fn github_sha256(digest: &str) -> Option<[u8; 32]> {
    let hex = digest.strip_prefix("sha256:")?;
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; 32];
    for (byte, pair) in bytes.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(bytes)
}

fn releases_from_response(body: &[u8], stable: bool) -> serde_json::Result<Vec<Release>> {
    if stable {
        serde_json::from_slice(body).map(|release| vec![release])
    } else {
        serde_json::from_slice(body)
    }
}

fn find_update(installed: &Version, target: Target, releases: Vec<Release>) -> Option<Update> {
    releases
        .into_iter()
        .filter_map(|release| {
            let version = Version::parse(release.tag_name.strip_prefix('v')?).ok()?;
            if release.tag_name.len() > 80
                || release.draft
                || !version.build.is_empty()
                || release.prerelease == version.pre.is_empty()
                || (installed.pre.is_empty() && release.prerelease)
                || !version.cmp_precedence(installed).is_gt()
            {
                return None;
            }

            let uploaded = |name: &str| {
                release
                    .assets
                    .iter()
                    .find(|asset| asset.name == name && asset.state == "uploaded" && asset.size > 0)
            };
            uploaded("SHA256SUMS")?;
            let downloads = target
                .packages()
                .iter()
                .map(|&(label, suffix)| {
                    let mut name = format!("DataStudio-{version}-{suffix}");
                    if suffix == "windows-x64-portable.zip" && uploaded(&name).is_none() {
                        name = format!("DataStudio-{version}-windows-x64.exe");
                    }
                    let asset = uploaded(&name)?;
                    Some(Download {
                        size: asset.size,
                        digest: asset.digest.as_deref().and_then(github_sha256),
                        label,
                        url: format!(
                            "https://github.com/{PROJECT}/releases/download/v{version}/{name}"
                        ),
                        name,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            let notes_url = format!("https://github.com/{PROJECT}/releases/tag/v{version}");
            Some(Update {
                version,
                downloads,
                notes_url,
            })
        })
        .max_by(|a, b| a.version.cmp_precedence(&b.version))
}

pub(super) async fn check(target: Target) -> anyhow::Result<Option<Update>> {
    let installed = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(REQUEST_TIMEOUT)
        .user_agent(concat!("DataStudio/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let stable = installed.pre.is_empty();
    let suffix = if stable { "/latest" } else { "?per_page=20" };
    let mut response = client
        .get(format!(
            "https://api.github.com/repos/{PROJECT}/releases{suffix}"
        ))
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await?;
    if stable && response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    response.error_for_status_ref()?;
    anyhow::ensure!(
        response.status().is_success(),
        "Unexpected release response"
    );
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        anyhow::ensure!(
            chunk.len() <= MAX_RESPONSE_BYTES - body.len(),
            "Release response exceeded the size limit"
        );
        body.extend_from_slice(&chunk);
    }
    Ok(find_update(
        &installed,
        target,
        releases_from_response(&body, stable)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, prerelease: bool, target: Target) -> Release {
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease,
            assets: std::iter::once("SHA256SUMS".to_owned())
                .chain(target.packages().iter().map(|(_, suffix)| {
                    format!("DataStudio-{}-{suffix}", tag.trim_start_matches('v'))
                }))
                .map(|name| Asset {
                    name,
                    state: "uploaded".into(),
                    size: 100,
                    digest: None,
                })
                .collect(),
        }
    }

    #[test]
    fn github_returns_one_stable_release_and_a_list_for_preview_clients() {
        let object = serde_json::json!({
            "tag_name": "v2.1.0", "draft": false, "prerelease": false,
            "assets": [
                {"name": "SHA256SUMS", "state": "uploaded", "size": 72},
                {"name": "DataStudio-2.1.0-macos-x86_64.dmg", "state": "uploaded", "size": 1024,
                 "digest": format!("sha256:{}", "ab".repeat(32))}
            ]
        });
        for (stable, json) in [(true, object.clone()), (false, serde_json::json!([object]))] {
            let payload = serde_json::to_vec(&json).unwrap();
            let list = releases_from_response(&payload, stable).unwrap();
            let update = find_update(&Version::new(2, 0, 0), Target::MacIntel, list).unwrap();
            assert_eq!(update.downloads[0].digest, Some([0xab; 32]));
            assert_eq!(update.downloads[0].size, 1024);
            assert_eq!(
                update.downloads[0].name,
                "DataStudio-2.1.0-macos-x86_64.dmg"
            );
            assert!(releases_from_response(&payload, !stable).is_err());
        }
        assert!(github_sha256("sha256:00").is_none());
        assert!(github_sha256(&format!("sha256:{}", "xx".repeat(32))).is_none());
    }

    #[test]
    fn stable_build_chooses_highest_stable_release_with_compatible_packages() {
        let target = Target::Windows;
        let mut incomplete = release("v2.3.0", false, target);
        incomplete.assets.pop();
        let mut draft = release("v2.4.0", false, target);
        draft.draft = true;
        let mut without_checksum = release("v2.2.0", false, target);
        without_checksum.assets[0].state = "new".into();
        let update = find_update(
            &Version::parse("2.0.0").unwrap(),
            target,
            vec![
                release("v3.0.0-preview.7", true, target),
                release("v2.0.0", false, target),
                release("v2.0.1", false, target),
                draft,
                incomplete,
                without_checksum,
                release("v2.1.0", false, Target::MacArm),
                release("v2.1.0", false, target),
            ],
        )
        .unwrap();
        assert_eq!(update.version.to_string(), "2.1.0");
        assert_eq!(update.downloads.len(), 2);
        assert_eq!(
            update.downloads[1].url,
            "https://github.com/ThantThureinHtut/Database-Studio/releases/download/v2.1.0/DataStudio-2.1.0-windows-x64-portable.zip"
        );
    }

    #[test]
    fn windows_update_can_still_offer_the_legacy_portable_executable() {
        let mut legacy = release("v2.1.0", false, Target::Windows);
        legacy.assets.last_mut().unwrap().name = "DataStudio-2.1.0-windows-x64.exe".into();
        let update = find_update(&Version::new(2, 0, 0), Target::Windows, vec![legacy]).unwrap();
        assert!(update.downloads[1].url.ends_with("-windows-x64.exe"));
    }

    #[test]
    fn preview_can_offer_a_stable_release_without_using_remote_urls() {
        let release: Release = serde_json::from_value(serde_json::json!({
            "tag_name": "v1.2.3",
            "draft": false,
            "prerelease": false,
            "html_url": "https://example.test/untrusted-release",
            "assets": [
                {"name": "SHA256SUMS", "state": "uploaded", "size": 100},
                {"name": "DataStudio-1.2.3-macos-arm64.dmg", "state": "uploaded", "size": 100,
                 "browser_download_url": "https://example.test/untrusted-download"}
            ]
        }))
        .unwrap();
        let update = find_update(
            &Version::parse("1.2.3-preview.1").unwrap(),
            Target::MacArm,
            vec![release],
        )
        .unwrap();
        assert_eq!(
            update.notes_url,
            "https://github.com/ThantThureinHtut/Database-Studio/releases/tag/v1.2.3"
        );
        assert_eq!(
            update.downloads[0].url,
            "https://github.com/ThantThureinHtut/Database-Studio/releases/download/v1.2.3/DataStudio-1.2.3-macos-arm64.dmg"
        );
    }

    #[test]
    fn preview_build_orders_prereleases_numerically_and_ignores_invalid_tags() {
        let target = Target::Linux;
        let installed = Version::parse("2.0.0-preview.2").unwrap();
        let update = find_update(
            &installed,
            target,
            vec![
                release("v9.0.0-preview.1", false, target),
                release("v9.0.0+example", false, target),
                release("v9.0.0/elsewhere", false, target),
                release("v2.0.0-preview.10", true, target),
                release("v2.0.0-preview.9", true, target),
            ],
        )
        .unwrap();
        assert_eq!(update.version.to_string(), "2.0.0-preview.10");
        assert_eq!(update.downloads.len(), 2);
    }
}
