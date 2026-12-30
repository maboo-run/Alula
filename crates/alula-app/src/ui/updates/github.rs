//! The release workflow publishes vX.Y.Z tags with a platform archive and a
//! sha256sum sidecar. Never use server-provided file names as local paths.
use super::RELEASES;
use alula_platform::i18n::tr;
use alula_platform::tf;
use anyhow::{Context as _, Result, anyhow, ensure};
use reqwest::{Client, Url, header, redirect};
use sha2::{Digest, Sha256};
use std::{io::Write, path::Path, time::Duration};

mod notes;
pub(in crate::ui) use notes::releases;

#[derive(Clone, Debug)]
pub(in crate::ui) struct Release {
    pub version: String,
    pub date: String,
    pub body: String,
}

#[derive(Clone, Debug)]
pub(in crate::ui) struct Feed {
    pub releases: Vec<Release>,
    pub recent_only: bool,
}

const MAX_SIZE: usize = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Version(u32, u32, u32);

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

impl Version {
    pub(super) fn parse(text: &str) -> Result<Self> {
        let mut parts = text.split('.');
        let mut next = || {
            parts
                .next()
                .and_then(|n| n.parse().ok())
                .context(tr("版本号无效"))
        };
        let version = Self(next()?, next()?, next()?);
        ensure!(version.to_string() == text, tr("仅支持正式版本号"));
        Ok(version)
    }

    pub(super) fn page(self) -> String {
        format!("{RELEASES}/tag/v{self}")
    }

    pub(super) fn filename(self) -> Option<String> {
        let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => "macOS-arm64.dmg",
            ("windows", "x86_64") => "Windows-x64.zip",
            ("linux", "x86_64") => "Linux-x86_64.tar.gz",
            _ => return None,
        };
        Some(format!("Alula-{self}-{platform}"))
    }
}

fn client(redirects: redirect::Policy, seconds: u64) -> Result<Client> {
    Client::builder()
        .user_agent(concat!("Alula/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .referer(false)
        .redirect_policy(redirects)
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(seconds))
        .build()
        .context(tr("无法初始化更新服务"))
}

fn release_version(location: &str) -> Result<Version> {
    let tag = location
        .strip_prefix(&format!("{RELEASES}/tag/v"))
        .context(tr("未找到正式版本"))?;
    Version::parse(tag)
}

async fn latest() -> Result<Version> {
    // GitHub redirects /latest to the stable release. Inspect the redirect
    // without downloading HTML or consuming the shared REST API quota.
    let response = client(redirect::Policy::none(), 12)?
        .head(format!("{RELEASES}/latest"))
        .send()
        .await
        .context(tr("无法连接 GitHub，请检查网络后重试"))?;
    ensure!(
        response.status().is_redirection(),
        tf!(
            "无法获取最新版本（{}）",
            "Can’t get latest version ({})",
            response.status()
        )
    );
    release_version(
        response
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .context(tr("未找到正式版本"))?,
    )
}

pub(super) async fn check() -> Result<Option<Version>> {
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let version = latest().await?;
    Ok((version > current).then_some(version))
}

fn asset_host(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && matches!(
            url.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
        )
}

async fn asset(client: &Client, url: &str) -> Result<reqwest::Response> {
    let response = client
        .get(url)
        .send()
        .await
        .context(tr("无法连接 GitHub 下载服务"))?;
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        tf!(
            "无法获取安装包或校验文件（{}）",
            "Can’t fetch installer or checksum ({})",
            response.status()
        )
    );
    Ok(response)
}

fn checksum(bytes: &[u8], name: &str) -> Result<String> {
    let text = std::str::from_utf8(bytes).context(tr("校验文件无效"))?;
    let mut fields = text.split_whitespace();
    let hash = fields.next().unwrap_or_default();
    ensure!(
        hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && fields.next() == Some(name)
            && fields.next().is_none(),
        tr("校验文件与安装包不匹配")
    );
    Ok(hash.to_ascii_lowercase())
}

pub(super) async fn download(version: Version, path: &Path) -> Result<()> {
    let name = version.filename().context(tr("此平台请前往发布页下载"))?;
    let suffix = if name.ends_with(".tar.gz") {
        ".tar.gz"
    } else if name.ends_with(".dmg") {
        ".dmg"
    } else {
        ".zip"
    };
    ensure!(
        path.file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.ends_with(suffix)),
        tf!("请保留 {suffix} 文件扩展名", "Keep the {suffix} extension")
    );
    ensure!(!path.try_exists()?, tr("文件已存在，请选择其他文件名"));
    let url = format!("{RELEASES}/download/v{version}/{name}");
    let client = client(
        redirect::Policy::custom(|attempt| {
            if attempt.previous().len() <= 3 && asset_host(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }),
        300,
    )?;
    let mut sidecar = asset(&client, &format!("{url}.sha256")).await?;
    let mut bytes = Vec::new();
    while let Some(chunk) = sidecar.chunk().await.context(tr("读取校验文件失败"))? {
        ensure!(bytes.len() + chunk.len() <= 1024, tr("校验文件过大"));
        bytes.extend_from_slice(&chunk);
    }
    let expected = checksum(&bytes, &name)?;
    let response = asset(&client, &url).await?;
    save_verified(response, path, &expected).await
}

async fn save_verified(mut response: reqwest::Response, path: &Path, expected: &str) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context(tr("请选择保存目录"))?)
        .context(tr("无法写入所选目录"))?;
    let mut digest = Sha256::new();
    let mut size = 0;
    while let Some(chunk) = response.chunk().await.context(tr("下载中断，请重试"))? {
        size += chunk.len();
        ensure!(size <= MAX_SIZE, tr("安装包超过 256 MiB"));
        digest.update(&chunk);
        temp.write_all(&chunk).context(tr("写入安装包失败"))?;
    }
    ensure!(
        size > 0 && format!("{:x}", digest.finalize()) == expected,
        tr("SHA-256 校验失败，已丢弃下载文件")
    );
    temp.as_file().sync_all().context(tr("无法写入磁盘"))?;
    temp.persist_noclobber(path).map_err(|e| {
        anyhow!(tf!(
            "无法保存安装包 · {}",
            "Can’t save installer · {}",
            e.error
        ))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_release_tags_only_and_numeric_order() {
        let v = |tag: &str| release_version(&format!("{RELEASES}/tag/{tag}"));
        assert!(v("v0.4.10").unwrap() > v("v0.4.9").unwrap());
        assert!(v("v1.0.0").unwrap() > v("v0.99.99").unwrap());
        for tag in [
            "v1.0",
            "v01.2.3",
            "v1.2.3-beta",
            "v0.4.7?tag",
            "v1.2.3/extra",
            "v+1.0.0",
            "v1.2.3.4",
        ] {
            assert!(v(tag).is_err(), "{tag}");
        }
        assert!(release_version("https://github.com/other/Alula/releases/tag/v1.2.3").is_err());
        assert_eq!(
            v("v0.4.6").unwrap().page(),
            format!("{RELEASES}/tag/v0.4.6")
        );
    }

    #[test]
    fn allow_only_expected_download_hosts_and_checksum_file() {
        for raw in [
            "http://release-assets.githubusercontent.com/path",
            "https://release-assets.githubusercontent.com.example.org/file",
            "https://example.org/",
            "https://user@objects.githubusercontent.com/",
            "https://objects.githubusercontent.com:8080/a",
        ] {
            assert!(!asset_host(&Url::parse(raw).unwrap()));
        }
        assert!(asset_host(
            &Url::parse("https://release-assets.githubusercontent.com/path?q=1").unwrap()
        ));
        let line = format!("{}  Alula.dmg\n", "a".repeat(64));
        assert!(checksum(line.as_bytes(), "Alula.dmg").is_ok());
        assert!(checksum(line.as_bytes(), "Other.dmg").is_err());
        assert!(checksum(line.repeat(2).as_bytes(), "Alula.dmg").is_err());
        assert!(checksum(b"abc Alula.dmg", "Alula.dmg").is_err());
    }

    #[test]
    fn checksum_failure_leaves_no_file_and_success_never_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("Alula.dmg");
        let reply = || http::Response::new(b"test archive".to_vec()).into();
        let valid = format!("{:x}", Sha256::digest(b"test archive"));
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                assert!(
                    save_verified(reply(), &path, &"0".repeat(64))
                        .await
                        .is_err()
                );
                assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
                save_verified(reply(), &path, &valid).await.unwrap();
                assert_eq!(std::fs::read(&path).unwrap(), b"test archive");
                std::fs::write(&path, "existing").unwrap();
                assert!(save_verified(reply(), &path, &valid).await.is_err());
                assert_eq!(std::fs::read(&path).unwrap(), b"existing");
            });
    }

    #[test]
    #[ignore = "downloads the current public Alula release from GitHub"]
    fn live_release_and_verified_download() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        crate::ui::HTTP_RUNTIME.as_ref().unwrap().block_on(async {
            let v = latest().await?;
            let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
            assert_eq!(check().await?, (v > current).then_some(v));
            let name = v.filename().unwrap();
            let path = tmp.path().join(&name);
            download(v, &path).await?;
            println!(
                "{name} · {} bytes · SHA-256 verified",
                path.metadata()?.len()
            );
            Ok(())
        })
    }
}
