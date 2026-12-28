//! HTTPS transport for document images and user-approved theme fonts.
//! Use a separate executor so slow hosts don't occupy GPUI's worker pool.
use crate::ui::HTTP_RUNTIME as RUNTIME;
use alula_platform::i18n::tr;
use alula_platform::tf;
use anyhow::{Result, anyhow, ensure};
use reqwest::{Client, Url, dns, header, redirect};
use std::{
    net::IpAddr,
    path::PathBuf,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::{sync::Semaphore, time::timeout};

const LIMIT: usize = 16 * 1024 * 1024;
static SLOTS: Semaphore = Semaphore::const_new(4);
pub(super) fn is_web(raw: &str) -> bool {
    raw.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
    })
}

pub(in crate::ui::live_markdown) fn validate(url: &Url) -> Result<()> {
    ensure!(
        url.scheme() == "https" && url.port().is_none(),
        tr("网络图片仅支持标准 HTTPS 地址")
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        tr("图片地址不能包含登录信息")
    );
    let domain = url.domain().unwrap_or_default().trim_end_matches('.');
    ensure!(
        domain.contains('.') && !domain.ends_with(".local") && !domain.ends_with(".localhost"),
        tr("请使用公网图片域名")
    );
    Ok(())
}

fn public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            !v.is_private()
                && !v.is_link_local()
                && !v.is_loopback()
                && !v.is_documentation()
                && !matches!(
                    v.octets(),
                    [0 | 224..=255, ..]
                        | [100, 64..=127, ..]
                        | [192, 0, 0, _]
                        | [192, 88, 99, _]
                        | [198, 18..=19, ..]
                )
        }
        IpAddr::V6(v) => {
            matches!(v.segments()[0], 0x2000..=0x3fff)
                && !matches!(
                    v.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, ..]
                )
        }
    }
}

// Filter the addresses used by the connector itself, avoiding a second lookup.
struct PublicDns;
impl dns::Resolve for PublicDns {
    fn resolve(&self, name: dns::Name) -> dns::Resolving {
        Box::pin(async move {
            let resolved = tokio::net::lookup_host((name.as_str().to_owned(), 0)).await?;
            let mut usable = resolved.filter(|a| public(a.ip())).peekable();
            if usable.peek().is_none() {
                return Err(tr("没有可用的公网地址").into());
            }
            Ok(Box::new(usable) as dns::Addrs)
        })
    }
}

static CLIENT: LazyLock<reqwest::Result<Client>> = LazyLock::new(|| {
    // Use the system HTTPS proxy when configured. CONNECT sends the domain
    // to the proxy. PublicDns continues to filter direct connections, including
    // synthetic addresses used by proxy DNS (198.18.0.0/15).
    Client::builder()
        .https_only(true)
        .referer(false)
        .redirect_policy(redirect::Policy::none())
        .dns_resolver(Arc::new(PublicDns))
        .user_agent("Alula")
        .connect_timeout(Duration::from_secs(5))
        .build()
});

// Validate once, use the same parsed address for consent and download.
pub(in crate::ui) fn font_url(raw: &str) -> Option<Url> {
    if raw.len() > 2048 || raw.contains(char::is_control) {
        return None;
    }
    let mut url = Url::parse(raw).ok()?;
    validate(&url).ok()?;
    url.set_fragment(None);
    Some(url)
}

// Direct connections keep the public-address restriction in force regardless
// of the system image proxy. Never redirect to an unapproved host.
pub(in crate::ui) async fn theme_font(url: Url) -> Result<Vec<u8>> {
    static FONTS: LazyLock<reqwest::Result<Client>> = LazyLock::new(|| {
        Client::builder()
            .https_only(true)
            .no_proxy()
            .referer(false)
            .redirect_policy(redirect::Policy::none())
            .dns_resolver(Arc::new(PublicDns))
            .build()
    });
    validate(&url)?;
    RUNTIME
        .as_ref()
        .map_err(|_| anyhow!(tr("无法加载字体")))?
        .spawn(async move {
            timeout(Duration::from_secs(6), async move {
                let mut response = FONTS
                    .as_ref()
                    .map_err(|_| anyhow!(tr("无法初始化 HTTPS")))?
                    .get(url)
                    .send()
                    .await?;
                ensure!(response.status().is_success(), tr("网络字体不可用"));
                ensure!(
                    response.content_length().is_none_or(|n| n <= LIMIT as u64),
                    tr("字体文件过大")
                );
                let mut bytes = Vec::new();
                while let Some(chunk) = response.chunk().await? {
                    ensure!(bytes.len() + chunk.len() <= LIMIT, tr("字体文件过大"));
                    bytes.extend_from_slice(&chunk);
                }
                Ok::<_, anyhow::Error>(bytes)
            })
            .await?
        })
        .await?
}

pub(super) async fn fetch(raw: Arc<str>) -> Result<(PathBuf, Vec<u8>)> {
    let url = Url::parse(&raw).map_err(|_| anyhow!(tr("网络图片地址无效")))?;
    validate(&url)?;
    let runtime = RUNTIME
        .as_ref()
        .map_err(|_| anyhow!(tr("网络图片加载器不可用")))?;
    runtime
        .spawn(async move {
            let _permit = SLOTS.acquire().await?;
            timeout(Duration::from_secs(15), download(url))
                .await
                .map_err(|_| anyhow!(tr("网络图片加载超时")))?
        })
        .await
        .map_err(|_| anyhow!(tr("网络图片加载失败")))?
}

async fn request(url: &Url) -> Result<reqwest::Response> {
    let client = CLIENT
        .as_ref()
        .map_err(|_| anyhow!(tr("无法初始化 HTTPS")))?;
    client
        .get(url.clone())
        .header(header::ACCEPT, "image/*")
        .send()
        .await
        .map_err(|err| {
            // Avoid exposing signed URLs or query parameters in the document.
            if err.is_timeout() {
                anyhow!(tr("连接图片服务器超时"))
            } else if err.is_connect() {
                anyhow!(tr("无法连接图片服务器，请检查网络和系统代理"))
            } else {
                anyhow!(tr("网络图片请求失败"))
            }
        })
}

async fn download(mut url: Url) -> Result<(PathBuf, Vec<u8>)> {
    // Only the opt-in end-to-end test may use the real transport. Keep
    // offline fixtures independent of the host's SystemConfiguration service.
    #[cfg(test)]
    let live = std::env::var("ALULA_TEST_IMAGE_URL")
        .ok()
        .and_then(|raw| Url::parse(&raw).ok())
        .as_ref()
        == Some(&url);
    for _ in 0..=4 {
        #[cfg(not(test))]
        let mut response = request(&url).await?;
        #[cfg(test)]
        let mut response = if live {
            request(&url).await?
        } else {
            tests::respond(&url)
        };
        let status = response.status();
        if status.is_redirection() {
            url = response
                .headers()
                .get(header::LOCATION)
                .and_then(|h| h.to_str().ok())
                .and_then(|s| url.join(s).ok())
                .ok_or_else(|| anyhow!(tr("图片跳转地址无效")))?;
            validate(&url)?;
            continue;
        }
        ensure!(
            status.is_success(),
            tf!(
                "图片服务器返回 {}",
                "Image server returned {}",
                status.as_u16()
            )
        );
        let mime = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        ensure!(
            mime.is_empty() || mime.starts_with("image/") || mime == "application/octet-stream",
            tr("链接未返回图片")
        );
        let svg = mime == "image/svg+xml" || url.path().to_ascii_lowercase().ends_with(".svg");
        let limit = if svg { 1024 * 1024 } else { LIMIT };
        let message = if svg {
            tr("SVG 超过 1 MiB")
        } else {
            tr("网络图片超过 16 MiB")
        };
        ensure!(
            response.content_length().unwrap_or(0) <= limit as u64,
            message
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| anyhow!(tr("网络图片传输中断")))?
        {
            ensure!(chunk.len() <= limit - bytes.len(), message);
            bytes.extend_from_slice(&chunk);
        }
        #[cfg(test)]
        if live {
            eprintln!("Image response: {status}, {mime}, {} bytes", bytes.len());
        }
        return Ok((PathBuf::from(if svg { "image.svg" } else { "" }), bytes));
    }
    anyhow::bail!(tr("图片跳转次数过多"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Keep the real URL checks, redirect loop, body reader and decoder.
    // Normal tests do not depend on the network.
    pub(super) fn respond(url: &Url) -> reqwest::Response {
        assert_eq!(url.domain(), Some("images.example.test"));
        let response = http::Response::builder();
        let reply = match url.path() {
            "/redirect.jpg" => response
                .status(302)
                .header("location", "/photo.jpg")
                .body(vec![]),
            "/photo.jpg" => {
                let mut data = std::io::Cursor::new(vec![]);
                image::RgbImage::new(132, 66)
                    .write_to(&mut data, image::ImageFormat::Jpeg)
                    .unwrap();
                response
                    .header("content-type", "image/jpeg")
                    .body(data.into_inner())
            }
            "/loop" => response
                .status(301)
                .header("location", "/loop")
                .body(vec![]),
            "/denied" => response
                .status(302)
                .header("location", "https://localhost/a")
                .body(vec![]),
            "/html" => response.header("content-type", "text/html").body(vec![]),
            "/large" => response
                .header("content-type", "image/svg+xml")
                .body(vec![0; 1024 * 1024 + 1]),
            _ => response.status(404).body(vec![]),
        };
        reply.unwrap().into()
    }

    #[test]
    fn alula_embed_https_policy() {
        for s in [
            "https://127.0.0.1/a",
            "https://[::1]/",
            "http://example.org",
            "https://user@example.org",
            "https://printer.local",
            "https://test.example:8080/",
        ] {
            assert!(validate(&Url::parse(s).unwrap()).is_err(), "{s}");
        }
        for s in [
            "127.0.0.1",
            "169.254.0.1",
            "100.64.0.1",
            "198.18.0.1",
            "198.19.255.254",
            "10.0.0.1",
            "192.168.1.1",
            "224.0.0.1",
            "::ffff:127.0.0.1",
            "fc00::1",
            "fe80::1",
            "::1",
        ] {
            assert!(!public(s.parse().unwrap()), "{s}");
        }
        assert!(public("1.1.1.1".parse().unwrap()));
        for (path, reason) in [
            ("loop", "跳转次数"),
            ("denied", "公网图片域名"),
            ("large", "超过"),
            ("html", "未返回图片"),
            ("missing", "404"),
        ] {
            let url = format!("https://images.example.test/{path}");
            let err = RUNTIME
                .as_ref()
                .unwrap()
                .block_on(fetch(url.into()))
                .unwrap_err();
            assert!(err.to_string().contains(reason), "{err}");
        }
    }
}
