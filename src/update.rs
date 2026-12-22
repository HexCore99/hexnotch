pub(crate) mod changelog;
mod install;

use std::{
    io::{self, Read, Write},
    time::Duration,
};

use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub use install::{PortableInstall, confirm_startup};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_URL: &str = "https://github.com/HexCore99/hexnotch/releases/latest";
const RELEASE_API: &str = "https://api.github.com/repos/HexCore99/hexnotch/releases/latest";
const DOWNLOAD_ROOT: &str = "https://github.com/HexCore99/hexnotch/releases/download";
const MAX_ASSET_SIZE: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    pub size: u64,
    digest: String,
    url: String,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

pub(crate) fn agent(timeout: Duration, redirects: u32) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(redirects)
        .timeout_global(Some(timeout))
        .timeout_connect(Some(Duration::from_secs(10)))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .user_agent(concat!("hexnotch/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

pub fn check() -> Result<Option<Release>, String> {
    let mut response = agent(Duration::from_secs(20), 0)
        .get(RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|error| format!("Couldn’t check GitHub for updates. {error}"))?;
    if response.status() != 200 {
        return Err(format!("GitHub returned HTTP {}.", response.status()));
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()
        .map_err(|error| format!("Couldn’t read the latest release. {error}"))?;
    let release = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Couldn’t read the latest release. {error}"))?;
    select_release(release, &Version::parse(CURRENT_VERSION).unwrap()).map_err(str::to_owned)
}

fn select_release(
    release: GitHubRelease,
    current: &Version,
) -> Result<Option<Release>, &'static str> {
    if release.draft || release.prerelease || release.tag_name.starts_with("build-") {
        return Ok(None);
    }
    let version = release
        .tag_name
        .strip_prefix('v')
        .and_then(|tag| Version::parse(tag).ok())
        .ok_or("The latest GitHub release has an invalid version tag.")?;
    if !version.pre.is_empty() || !version.build.is_empty() || version <= *current {
        return Ok(None);
    }
    let name = format!("hexnotch-v{version}-windows-x64.exe");
    let url = format!("{DOWNLOAD_ROOT}/v{version}/{name}");
    let asset = release
        .assets
        .into_iter()
        .find(|asset| asset.name == name)
        .filter(|asset| {
            asset.browser_download_url == url && (1..=MAX_ASSET_SIZE).contains(&asset.size)
        })
        .ok_or("The latest release has no usable Windows x64 download.")?;
    let digest = asset
        .digest
        .as_deref()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("The latest release has no valid SHA-256 digest.")?;
    Ok(Some(Release {
        version,
        size: asset.size,
        digest: digest.to_ascii_lowercase(),
        url,
    }))
}

impl Release {
    fn download(&self, output: &mut impl Write, progress: impl FnMut(u64)) -> Result<(), String> {
        let mut response = agent(Duration::from_secs(15 * 60), 5)
            .get(&self.url)
            .header("Accept", "application/octet-stream")
            .call()
            .map_err(|error| format!("Couldn’t download the update. {error}"))?;
        if response.status() != 200 {
            return Err(format!(
                "GitHub returned HTTP {} for the download.",
                response.status()
            ));
        }
        self.write_verified(response.body_mut().as_reader(), output, progress)
            .map_err(|error| format!("Couldn’t verify the update download. {error}"))
    }

    fn write_verified(
        &self,
        mut input: impl Read,
        output: &mut impl Write,
        mut progress: impl FnMut(u64),
    ) -> io::Result<()> {
        let mut hash = Sha256::new();
        let mut received = 0;
        let mut buffer = [0; 64 * 1024];
        loop {
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            received += count as u64;
            if received > self.size {
                return Err(io::Error::other("The download exceeded the expected size."));
            }
            hash.update(&buffer[..count]);
            output.write_all(&buffer[..count])?;
            progress(received);
        }
        if received != self.size || format!("{:x}", hash.finalize()) != self.digest {
            return Err(io::Error::other(
                "The download size or SHA-256 digest didn’t match.",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn github_release(tag: &str) -> GitHubRelease {
        let name = format!("hexnotch-{tag}-windows-x64.exe");
        GitHubRelease {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            assets: vec![GitHubAsset {
                browser_download_url: format!("{DOWNLOAD_ROOT}/{tag}/{name}"),
                name,
                size: 3,
                digest: Some(format!("sha256:{:x}", Sha256::digest(b"new"))),
            }],
        }
    }

    #[test]
    fn only_newer_stable_versions_are_offered() {
        let current = Version::new(0, 2, 9);
        for tag in ["v0.2.8", "v0.2.9", "v0.3.0-beta.1", "build-abcdef"] {
            assert!(
                select_release(github_release(tag), &current)
                    .unwrap()
                    .is_none()
            );
        }
        let mut draft = github_release("v0.3.0");
        draft.draft = true;
        assert!(select_release(draft, &current).unwrap().is_none());
        let mut prerelease = github_release("v0.3.0");
        prerelease.prerelease = true;
        assert!(select_release(prerelease, &current).unwrap().is_none());
        assert!(
            select_release(github_release("v0.2.10"), &current)
                .unwrap()
                .is_some()
        );
        assert!(select_release(github_release("oops"), &current).is_err());
    }

    #[test]
    fn requires_the_official_asset_and_digest() {
        let current = Version::new(0, 2, 1);
        let mut release = github_release("v0.3.0");
        release.assets[0].digest = None;
        assert!(select_release(release, &current).is_err());
        let mut release = github_release("v0.3.0");
        release.assets[0].browser_download_url = "https://example.com/update.exe".into();
        assert!(select_release(release, &current).is_err());
        let mut release = github_release("v0.3.0");
        release.assets.clear();
        assert!(select_release(release, &current).is_err());
    }

    #[test]
    fn verifies_size_integrity_and_read_errors() {
        let release = select_release(github_release("v0.3.0"), &Version::new(0, 2, 1))
            .unwrap()
            .unwrap();
        let mut output = Vec::new();
        let mut received = 0;
        release
            .write_verified(&b"new"[..], &mut output, |bytes| received = bytes)
            .unwrap();
        assert_eq!(output, b"new");
        assert_eq!(received, 3);
        for invalid in [&b"no"[..], &b"old"[..], &b"long"[..]] {
            assert!(
                release
                    .write_verified(invalid, &mut io::sink(), |_| {})
                    .is_err()
            );
        }
        let error = io::Error::new(io::ErrorKind::ConnectionReset, "interrupted");
        assert_eq!(
            release
                .write_verified(
                    io::repeat(0).take(1).chain(ErrorReader(error)),
                    &mut io::sink(),
                    |_| {}
                )
                .unwrap_err()
                .kind(),
            io::ErrorKind::ConnectionReset
        );
    }

    struct ErrorReader(io::Error);

    impl Read for ErrorReader {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(self.0.kind(), "interrupted"))
        }
    }
}
