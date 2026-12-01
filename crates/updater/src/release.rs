use crate::archive;
use anyhow::{ensure, Context, Result};
use reqwest::Client;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

const REPO: &str = "erquren/ErGent";
const MAX_ARCHIVE: u64 = 512 << 20;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Manifest {
    pub version: String,
    pub platform: String,
    pub target: String,
    pub files: BTreeMap<String, String>,
    pub idle_update_protocol: u32,
    pub native_updater: bool,
    pub dirty: bool,
}

impl Manifest {
    pub fn load(dir: &Path) -> Result<Self> {
        Ok(serde_json::from_reader(fs::File::open(
            dir.join("manifest.json"),
        )?)?)
    }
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

pub(super) struct Candidate {
    pub directory: PathBuf,
    pub version: String,
}

pub(super) trait Releases {
    async fn stage(
        &self,
        active: &Path,
        state: &Path,
        rejected: Option<&str>,
    ) -> Result<Option<Candidate>>;
}

pub(super) struct Github;

fn newer(release: &Release, current: &str, rejected: Option<&str>) -> Result<Option<String>> {
    let Some(tag) = release.tag_name.strip_prefix('v') else {
        return Ok(None);
    };
    if release.draft || release.prerelease || rejected == Some(tag) {
        return Ok(None);
    }
    let version = Version::parse(tag)?;
    if !version.pre.is_empty() || !version.build.is_empty() || version <= Version::parse(current)? {
        return Ok(None);
    }
    Ok(Some(tag.to_owned()))
}

async fn metadata(client: &Client, url: &str) -> Result<Vec<u8>> {
    let mut response = client.get(url).send().await?.error_for_status()?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            data.len() + chunk.len() <= 4 << 20,
            "GitHub metadata too large"
        );
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

async fn download(
    client: &Client,
    url: &str,
    archive: &Path,
    asset: &Asset,
    expected: &str,
) -> Result<()> {
    ensure!(
        asset.size > 0 && asset.size <= MAX_ARCHIVE,
        "unexpected release size"
    );
    let mut response = client.get(url).send().await?.error_for_status()?;
    let mut file = fs::File::create_new(archive)?;
    let mut digest = Sha256::new();
    let mut size = 0;
    while let Some(chunk) = response.chunk().await? {
        size += chunk.len() as u64;
        ensure!(size <= asset.size, "download exceeds release size");
        digest.update(&chunk);
        file.write_all(&chunk)?;
    }
    let digest = format!("{:x}", digest.finalize());
    ensure!(
        size == asset.size && digest.eq_ignore_ascii_case(expected),
        "release digest mismatch"
    );
    Ok(())
}

struct Target {
    tag: Option<String>,
    sha256: Option<String>,
}

impl Target {
    fn new(version: Option<&str>, sha256: Option<&str>) -> Result<Self> {
        let tag = version
            .map(|v| -> Result<String> {
                let value = Version::parse(v.strip_prefix('v').unwrap_or(v))?;
                ensure!(
                    value.pre.is_empty() && value.build.is_empty(),
                    "target must be a stable version"
                );
                Ok(format!("v{value}"))
            })
            .transpose()?;
        if let Some(hash) = sha256 {
            ensure!(
                tag.is_some(),
                "ERGENT_UPDATE_SHA256 requires ERGENT_UPDATE_VERSION"
            );
            ensure!(valid_hash(hash), "expected a 64-character SHA-256");
        }
        Ok(Self {
            tag,
            sha256: sha256.map(str::to_ascii_lowercase),
        })
    }

    fn api_url(&self) -> String {
        let base = format!("https://api.github.com/repos/{REPO}/releases");
        match &self.tag {
            Some(tag) => format!("{base}/tags/{tag}"),
            None => format!("{base}/latest"),
        }
    }

    fn select(
        &self,
        release: &Release,
        current: &str,
        rejected: Option<&str>,
    ) -> Result<Option<String>> {
        ensure!(
            self.tag.as_ref().is_none_or(|tag| tag == &release.tag_name),
            "release tag differs from pinned version"
        );
        newer(release, current, rejected)
    }

    fn asset_hash<'a>(&self, asset: &'a Asset) -> Result<&'a str> {
        let hash = asset
            .digest
            .as_deref()
            .and_then(|digest| digest.strip_prefix("sha256:"))
            .filter(|h| valid_hash(h))
            .context("GitHub release has no valid SHA-256")?;
        if let Some(pin) = &self.sha256 {
            ensure!(
                pin.eq_ignore_ascii_case(hash),
                "GitHub asset differs from the pinned SHA-256"
            );
        }
        Ok(hash)
    }
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn setting(key: &str) -> Result<Option<String>> {
    std::env::var_os(key)
        .map(|value| {
            value
                .into_string()
                .map_err(|_| anyhow::anyhow!("invalid value for {key}"))
        })
        .transpose()
}

impl Releases for Github {
    async fn stage(
        &self,
        active: &Path,
        state: &Path,
        rejected: Option<&str>,
    ) -> Result<Option<Candidate>> {
        let current = Manifest::load(active)?;
        let client = Client::builder()
            .https_only(true)
            .user_agent("ErGent-native-updater")
            .timeout(Duration::from_secs(180))
            .build()?;
        let target = Target::new(
            setting("ERGENT_UPDATE_VERSION")?.as_deref(),
            setting("ERGENT_UPDATE_SHA256")?.as_deref(),
        )?;
        let release: Release =
            serde_json::from_slice(&metadata(&client, &target.api_url()).await?)?;
        let Some(version) = target.select(&release, &current.version, rejected)? else {
            return Ok(None);
        };
        let root = format!("ergent-{version}-{}", current.platform);
        let extension = if cfg!(windows) { ".zip" } else { ".tar.gz" };
        let name = format!("{root}{extension}");
        let mut assets = release
            .assets
            .iter()
            .filter(|a| a.name == name && a.state == "uploaded");
        let asset = assets.next().context("release asset missing")?;
        ensure!(assets.next().is_none(), "ambiguous release asset");
        let tmp = tempfile::tempdir_in(state)?;
        let archive = tmp.path().join(&name);
        let url = format!(
            "https://github.com/{REPO}/releases/download/{}/{name}",
            release.tag_name
        );
        download(&client, &url, &archive, asset, target.asset_hash(asset)?).await?;
        let state = state.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let bundle = tempfile::Builder::new()
                .prefix(&format!("{root}-"))
                .tempdir_in(state)?;
            let hashes = archive::unpack(&archive, bundle.path(), &root)?;
            let manifest = Manifest::load(bundle.path())?;
            ensure!(
                manifest.native_updater
                    && manifest.idle_update_protocol == 1
                    && !manifest.dirty
                    && manifest.version == version
                    && manifest.platform == current.platform
                    && manifest.target == current.target,
                "incompatible release manifest"
            );
            ensure!(hashes == manifest.files, "manifest file digest mismatch");
            for file in [
                crate::Role::Server.binary(),
                crate::Role::Agent.binary(),
                "web/index.html",
            ] {
                ensure!(hashes.contains_key(file), "missing release file {file}");
            }
            drop(tmp);
            Ok(Some(Candidate {
                directory: bundle.keep(),
                version,
            }))
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pins_bind_the_exact_tag_and_platform_archive_checksum() {
        let hash = "cd".repeat(32);
        let target = Target::new(Some("2.3.0"), Some(&hash)).unwrap();
        assert!(target.api_url().ends_with("/releases/tags/v2.3.0"));
        let other = Release {
            tag_name: "v2.4.0".into(),
            draft: false,
            prerelease: false,
            assets: vec![],
        };
        assert!(target.select(&other, "2.1.0", None).is_err());
        assert!(Target::new(None, None)
            .unwrap()
            .api_url()
            .ends_with("/releases/latest"));
        assert!(Target::new(None, Some(&hash)).is_err());
        assert!(Target::new(Some("v2.3.0-rc.1"), None).is_err());
        assert!(Target::new(Some("v2.3.0"), Some("bad")).is_err());
        let mut asset = Asset {
            name: "fixture".into(),
            state: "uploaded".into(),
            size: 42,
            digest: None,
        };
        assert!(target.asset_hash(&asset).is_err());
        asset.digest = Some(format!("sha256:{}", "ab".repeat(32)));
        assert!(target.asset_hash(&asset).is_err());
        asset.digest = Some(format!("sha256:{hash}"));
        assert_eq!(target.asset_hash(&asset).unwrap(), hash);
    }

    #[tokio::test]
    async fn downloaded_bytes_must_match_both_recorded_size_and_sha() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let bytes = b"release";
        let digest = format!("{:x}", Sha256::digest(bytes));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = [0; 1024];
                assert!(socket.read(&mut buf).await.unwrap() > 0);
                socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nrelease",
                    )
                    .await
                    .unwrap();
            }
        });
        let client = Client::builder().no_proxy().build().unwrap();
        for (size, expected, valid) in [
            (7, digest.as_str(), true),
            (7, "wrong", false),
            (9, digest.as_str(), false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let asset = Asset {
                name: "fixture".into(),
                state: "uploaded".into(),
                size,
                digest: Some(format!("sha256:{digest}")),
            };
            let result =
                download(&client, &url, &dir.path().join("archive"), &asset, expected).await;
            assert_eq!(result.is_ok(), valid);
        }
        server.await.unwrap();
    }

    #[test]
    fn only_newer_stable_versions_are_selected() {
        for (tag, draft, pre, expected) in [
            ("v2.0.0", false, false, false),
            ("2.2.0", false, false, false),
            ("v2.2.0", true, false, false),
            ("v2.2.0", false, true, false),
            ("v2.2.0-rc.1", false, false, false),
            ("v2.10.0", false, false, true),
        ] {
            let release = Release {
                tag_name: tag.into(),
                draft,
                prerelease: pre,
                assets: vec![],
            };
            assert_eq!(newer(&release, "2.1.0", None).unwrap().is_some(), expected);
            assert!(newer(&release, "2.1.0", tag.strip_prefix('v'))
                .unwrap()
                .is_none());
        }
    }
}
