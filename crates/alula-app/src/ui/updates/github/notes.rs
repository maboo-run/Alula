//! Read public release descriptions without checking for or downloading updates.
use super::{Feed, RELEASES, Release, Version, client, release_version};
use anyhow::{Context, Result, ensure};
use reqwest::{Response, StatusCode, header, redirect};
use std::{collections::BTreeMap, time::Duration};

const PAGE_LIMIT: usize = 10;
const BYTE_LIMIT: usize = 16 * 1024 * 1024;

impl Feed {
    /// A short Atom response says nothing about older versions. Keep them
    /// until a full response arrives, under the same limit as REST.
    pub(in crate::ui) fn retain_older(&mut self, previous: Self) {
        let Some(last) = self.releases.last() else {
            self.releases = previous.releases;
            return;
        };
        let Ok(cutoff) = Version::parse(&last.version) else {
            return;
        };
        let capacity = (PAGE_LIMIT * 100).saturating_sub(self.releases.len());
        self.releases.extend(
            previous
                .releases
                .into_iter()
                .filter(|r| Version::parse(&r.version).is_ok_and(|v| v < cutoff))
                .take(capacity),
        );
    }
}

#[derive(serde::Deserialize)]
struct Entry {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    published_at: Option<String>,
    body: Option<String>,
}

fn release(version: Version, date: Option<&str>, body: String) -> Release {
    Release {
        version: version.to_string(),
        date: date
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|time| time.date_naive().to_string())
            .unwrap_or_default(),
        body,
    }
}

async fn read(mut response: Response, limit: usize) -> Result<Vec<u8>> {
    ensure!(
        response.status() == StatusCode::OK,
        "GitHub releases returned {}",
        response.status()
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(chunk.len() <= limit - bytes.len(), "Release feed too large");
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn atom(bytes: &[u8]) -> Result<Feed> {
    let doc = roxmltree::Document::parse_with_options(
        std::str::from_utf8(bytes)?,
        roxmltree::ParsingOptions {
            nodes_limit: 8192,
            ..Default::default()
        },
    )?;
    let root = doc.root_element();
    ensure!(
        root.has_tag_name(("http://www.w3.org/2005/Atom", "feed")),
        "Expected GitHub Atom feed"
    );
    let mut entries = BTreeMap::new();
    for item in root.children().filter(|n| n.has_tag_name("entry")) {
        let Some(version) = item
            .children()
            .filter(|n| n.has_tag_name("link") && n.attribute("rel") == Some("alternate"))
            .filter_map(|link| link.attribute("href"))
            .find_map(|url| release_version(url).ok())
        else {
            continue;
        };
        let field = |name: &str| item.children().find(|n| n.has_tag_name(name))?.text();
        entries.entry(version).or_insert_with(|| {
            let date = field("published").or_else(|| field("updated"));
            release(
                version,
                date,
                field("content").unwrap_or_default().to_owned(),
            )
        });
    }
    Ok(Feed {
        releases: entries.into_values().rev().collect(),
        recent_only: true,
    })
}

async fn load<F: Future<Output = reqwest::Result<Response>>>(
    mut get: impl FnMut(String, &'static str) -> F,
) -> Result<Feed> {
    let api = async {
        let path = RELEASES
            .strip_prefix("https://github.com/")
            .context("Expected GitHub repository")?;
        let url = format!("https://api.github.com/repos/{path}?per_page=100");
        let mut entries = BTreeMap::new();
        let mut remaining = BYTE_LIMIT;
        let mut more = false;
        for page in 1..=PAGE_LIMIT {
            let url = if page == 1 {
                url.clone()
            } else {
                format!("{url}&page={page}")
            };
            let response = get(url, "application/vnd.github+json").await?;
            // Follow the pagination signal, never a URL supplied by the server.
            more = response
                .headers()
                .get_all(header::LINK)
                .iter()
                .filter_map(|h| h.to_str().ok())
                .any(|link| link.contains("rel=\"next\""));
            let bytes = read(response, remaining).await?;
            remaining -= bytes.len();
            let rows: Vec<Entry> = serde_json::from_slice(&bytes)?;
            ensure!(rows.len() <= 100, "Invalid GitHub release page");
            for row in rows {
                if row.draft || row.prerelease {
                    continue;
                }
                if let Some(version) = row
                    .tag_name
                    .strip_prefix('v')
                    .and_then(|s| Version::parse(s).ok())
                {
                    entries.entry(version).or_insert_with(|| {
                        release(
                            version,
                            row.published_at.as_deref(),
                            row.body.unwrap_or_default(),
                        )
                    });
                }
            }
            if !more {
                break;
            }
        }
        Ok::<_, anyhow::Error>(Feed {
            releases: entries.into_values().rev().collect(),
            recent_only: more,
        })
    };
    if let Ok(Ok(feed)) = tokio::time::timeout(Duration::from_secs(16), api).await {
        return Ok(feed);
    }
    // The public REST quota is shared by IP. GitHub also publishes recent
    // releases with their descriptions inline, requiring just one request.
    let response = get(format!("{RELEASES}.atom"), "application/atom+xml").await?;
    atom(&read(response, BYTE_LIMIT).await?)
}

pub(in crate::ui) async fn releases() -> Result<Feed> {
    let client = client(redirect::Policy::none(), 10)?;
    load(|url, accept| client.get(url).header(header::ACCEPT, accept).send()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;

    fn fixture(
        pages: impl IntoIterator<Item = http::Response<Vec<u8>>>,
    ) -> Result<(Feed, Vec<String>)> {
        let mut pages = pages.into_iter();
        let mut urls = Vec::new();
        let feed = crate::ui::HTTP_RUNTIME
            .as_ref()
            .unwrap()
            .block_on(load(|url, _| {
                urls.push(url);
                ready(Ok(pages.next().expect("unexpected request").into()))
            }))?;
        assert!(pages.next().is_none());
        Ok((feed, urls))
    }

    #[test]
    fn pages_sort_and_deduplicate_stable_releases() -> Result<()> {
        let first = http::Response::builder()
            .header(header::LINK, "<https://example.org/>; rel=\"next\"")
            .body(
                br#"[
                {"tag_name":"v0.4.9","draft":false,"prerelease":false,"body":"**First**"},
                {"tag_name":"v0.5.0","draft":false,"prerelease":true},
                {"tag_name":"v0.6.0","draft":true,"prerelease":false},
                {"tag_name":"v0.7.0-rc","draft":false,"prerelease":false}
            ]"#
                .to_vec(),
            )?;
        let second = http::Response::new(br#"[
            {"tag_name":"v0.4.10","draft":false,"prerelease":false,"published_at":"2026-12-01T12:34:56Z","body":null},
            {"tag_name":"v0.4.9","draft":false,"prerelease":false,"body":"duplicate"}
        ]"#.to_vec());
        let (feed, urls) = fixture([first, second])?;
        let url = "https://api.github.com/repos/maboo-run/Alula/releases?per_page=100";
        assert_eq!(urls, [url.to_owned(), format!("{url}&page=2")]);
        assert!(!feed.recent_only);
        assert_eq!(feed.releases.len(), 2);
        assert_eq!(feed.releases[0].version, "0.4.10");
        assert_eq!(feed.releases[0].date, "2026-12-01");
        assert!(feed.releases[0].body.is_empty());
        assert_eq!(feed.releases[1].body, "**First**");
        Ok(())
    }

    #[test]
    fn rate_limit_uses_recent_atom_descriptions_without_following_links() -> Result<()> {
        let quota = http::Response::builder().status(403).body(Vec::new())?;
        let xml = http::Response::new(br#"<feed xmlns="http://www.w3.org/2005/Atom">
            <entry>
                <link rel="alternate" href="https://github.com/maboo-run/Alula/releases/tag/v0.4.9"/>
                <updated>2026-12-29T12:50:39Z</updated>
                <content type="html">&lt;p&gt;Notes&lt;/p&gt;</content>
            </entry>
            <entry><link rel="alternate" href="https://example.org/tag/v0.5.0"/></entry>
        </feed>"#.to_vec());
        let (feed, urls) = fixture([quota, xml])?;
        assert_eq!(urls[1], format!("{RELEASES}.atom"));
        assert!(feed.recent_only);
        assert_eq!(feed.releases.len(), 1);
        assert_eq!(feed.releases[0].version, "0.4.9");
        assert_eq!(feed.releases[0].date, "2026-12-29");
        assert_eq!(feed.releases[0].body, "<p>Notes</p>");
        Ok(())
    }

    #[test]
    fn distinguish_empty_history_from_failed_responses() -> Result<()> {
        let reply = |bytes: &[u8]| http::Response::new(bytes.to_vec());
        let (feed, _) = fixture([reply(b"[]")])?;
        assert!(feed.releases.is_empty() && !feed.recent_only);
        assert!(fixture([reply(b"{}"), reply(b"<html/>")]).is_err());
        let large = read(reply(b"12345").into(), 4);
        assert!(
            crate::ui::HTTP_RUNTIME
                .as_ref()
                .unwrap()
                .block_on(large)
                .is_err()
        );
        Ok(())
    }

    #[test]
    #[ignore = "reads public release notes from GitHub"]
    fn live_release_notes() -> Result<()> {
        let feed = crate::ui::HTTP_RUNTIME
            .as_ref()
            .unwrap()
            .block_on(super::super::releases())?;
        assert!(
            feed.releases
                .iter()
                .any(|r| Version::parse(&r.version).is_ok() && !r.body.trim().is_empty())
        );
        println!(
            "{} releases, recent only = {}",
            feed.releases.len(),
            feed.recent_only
        );
        Ok(())
    }
}
