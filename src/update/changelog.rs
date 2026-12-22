//! Published release notes, fetched separately from installable update metadata.
use std::time::Duration;

use serde::Deserialize;

const API: &str = "https://api.github.com/repos/HexCore99/hexnotch/releases";
const PAGE_SIZE: u32 = 10;
pub(crate) const HISTORY_URL: &str = "https://github.com/HexCore99/hexnotch/releases";

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ReleaseNotes {
    pub id: u64,
    #[serde(rename = "tag_name")]
    pub tag: String,
    #[serde(default)]
    pub body: Option<String>,
    pub published_at: Option<String>,
    pub prerelease: bool,
    draft: bool,
}

impl ReleaseNotes {
    pub fn date(&self) -> String {
        self.published_at
            .as_deref()
            .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
            .map(|date| date.format("%b %-d, %Y").to_string())
            .unwrap_or_else(|| "Date unavailable".to_owned())
    }

    pub fn url(&self) -> String {
        let mut url = url::Url::parse(&format!("{HISTORY_URL}/tag/")).unwrap();
        url.path_segments_mut()
            .unwrap()
            .pop_if_empty()
            .push(&self.tag);
        url.into()
    }

    pub fn installed(&self) -> bool {
        self.tag.strip_prefix('v').unwrap_or(&self.tag) == super::CURRENT_VERSION
    }
}

pub(crate) struct Page {
    pub releases: Vec<ReleaseNotes>,
    pub has_more: bool,
}

pub(crate) fn fetch(page: u32) -> Result<Page, String> {
    let mut response = super::agent(Duration::from_secs(20), 0)
        .get(format!("{API}?per_page={PAGE_SIZE}&page={}", page.max(1)))
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|error| match error {
            ureq::Error::StatusCode(403 | 429) => {
                "GitHub is limiting requests. Try again later.".to_owned()
            }
            _ => "Couldn’t load the change log. Check your connection and try again.".to_owned(),
        })?;
    let has_more = response
        .headers()
        .get("link")
        .and_then(|header| header.to_str().ok())
        .is_some_and(has_next_page);
    let bytes = response
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_to_vec()
        .map_err(|_| "Couldn’t read the change log. Try again.".to_owned())?;
    parse_page(&bytes, has_more).map_err(str::to_owned)
}

fn has_next_page(header: &str) -> bool {
    header.split(',').any(|link| {
        link.split(';')
            .skip(1)
            .any(|attribute| attribute.trim() == "rel=\"next\"")
    })
}

fn parse_page(bytes: &[u8], has_more: bool) -> Result<Page, &'static str> {
    let releases: Vec<ReleaseNotes> = serde_json::from_slice(bytes)
        .map_err(|_| "GitHub returned an unreadable change log. Try again.")?;
    Ok(Page {
        releases: releases
            .into_iter()
            .filter(|release| !release.draft)
            .collect(),
        has_more,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_includes_installed_older_and_prerelease_versions_without_assets() {
        let history = r####"[
            {"id":1,"tag_name":"vCURRENT_VERSION","body":"### Fixed\n- A bug","published_at":"2026-12-21T17:43:10Z","prerelease":false,"draft":false},
            {"id":2,"tag_name":"v1.5.1","body":null,"published_at":null,"prerelease":false,"draft":false},
            {"id":3,"tag_name":"v1.8.0-beta.1","published_at":null,"prerelease":true,"draft":false},
            {"id":4,"tag_name":"v2.0.0","published_at":null,"prerelease":false,"draft":true}
        ]"####.replace("CURRENT_VERSION", crate::update::CURRENT_VERSION);
        let page = parse_page(history.as_bytes(), true).unwrap();
        assert_eq!(page.releases.len(), 3);
        assert_eq!(page.releases[0].date(), "Dec 21, 2026");
        assert!(page.releases[0].installed());
        assert!(page.releases[1].body.is_none());
        assert!(page.releases[2].prerelease);
        assert!(page.has_more);
        assert!(parse_page(b"invalid", false).is_err());
    }

    #[test]
    fn pagination_uses_next_relation_and_release_links_stay_on_github() {
        assert!(has_next_page(
            "<https://api.github.com/releases?page=2>; rel=\"next\", <https://api.github.com/releases?page=4>; rel=\"last\""
        ));
        assert!(!has_next_page(
            "<https://api.github.com/releases?page=1>; rel=\"prev\""
        ));
        let mut note = parse_page(br####"[{"id":1,"tag_name":"v1.7.0","published_at":null,"prerelease":false,"draft":false}]"####, false).unwrap().releases.remove(0);
        note.tag = "v1.7.0/extra?query=bad#fragment".into();
        let url = url::Url::parse(&note.url()).unwrap();
        assert_eq!(url.host_str(), Some("github.com"));
        assert!(url.query().is_none());
        assert!(url.fragment().is_none());
        assert!(url.path().contains("%2F"));
    }
}
