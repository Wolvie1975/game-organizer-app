//! HTTP client for the `mediaorgd` API. Errors are plain strings so they can
//! travel in (cloneable) UI messages.

use std::time::Duration;

use mediaorg_api::{
    ActivityEntry, DriveCandidate, DriveInfo, GameDetail, GameKind, GamePage, GameShelves,
    GameSort, GameSource, GameStorage, PathMapSuggestion, PlexStatus, PlexTestRequest,
    PlexTestResult, PlexTokenRequest, ProblemKind, ProblemList, ReportFormat, ReportKind,
    ScanStarted, ScanStopped, Settings, Status, TitleDetail, TitleKind, TitlePage,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

pub type Res<T> = Result<T, String>;

#[derive(Debug, Clone)]
pub struct Client {
    base: String,
    token: String,
    http: reqwest::Client,
}

/// A file downloaded from the service (report or backup).
#[derive(Debug, Clone)]
pub struct Download {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Library query, mirrors `GET /titles`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TitlesQuery {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<TitleKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drive: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub problems: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial: Option<String>,
    pub page: u32,
    pub per_page: u32,
}

/// Games query, mirrors `GET /games`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GamesQuery {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<GameSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<GameKind>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub problems: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<GameSort>,
    pub page: u32,
    pub per_page: u32,
}

impl Client {
    pub fn new(base: &str, token: &str) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_default();
        Self {
            base: base.trim_end_matches('/').to_string(),
            token: token.to_string(),
            http,
        }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// True when the service runs on this machine, so its paths are local.
    pub fn is_local(&self) -> bool {
        let host = self.base.split("://").nth(1).unwrap_or(&self.base);
        let host = host.split(['/', ':']).next().unwrap_or("");
        let host = if self.base.contains("://[") {
            "[::1]"
        } else {
            host
        };
        matches!(host, "localhost" | "127.0.0.1" | "[::1]")
    }

    async fn send<T: DeserializeOwned>(&self, req: reqwest::RequestBuilder) -> Res<T> {
        let res = req
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(describe)?;
        let status = res.status();
        if status.is_success() {
            let bytes = res.bytes().await.map_err(describe)?;
            let bytes = if bytes.is_empty() {
                &b"null"[..]
            } else {
                &bytes[..]
            };
            serde_json::from_slice(bytes)
                .map_err(|e| format!("unexpected reply from the service: {e}"))
        } else {
            let body: Option<mediaorg_api::ApiError> = res.json().await.ok();
            Err(match (status.as_u16(), body) {
                (401, _) => "the service rejected the token; check it in Settings".into(),
                (_, Some(e)) => e.error,
                (code, None) => format!("the service answered {code}"),
            })
        }
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Res<T> {
        self.send(self.http.get(format!("{}{path}", self.base)))
            .await
    }

    async fn post<T: DeserializeOwned>(&self, path: &str) -> Res<T> {
        self.send(self.http.post(format!("{}{path}", self.base)))
            .await
    }

    pub async fn status(self) -> Res<Status> {
        self.get("/status").await
    }

    pub async fn drives(self) -> Res<Vec<DriveInfo>> {
        self.get("/drives").await
    }

    pub async fn titles(self, q: TitlesQuery) -> Res<TitlePage> {
        self.send(self.http.get(format!("{}/titles", self.base)).query(&q))
            .await
    }

    pub async fn title(self, title_id: String) -> Res<TitleDetail> {
        self.get(&format!("/titles/{}", encode(&title_id))).await
    }

    pub async fn problems(
        self,
        kind: Option<ProblemKind>,
        include_dismissed: bool,
    ) -> Res<ProblemList> {
        let mut req = self.http.get(format!("{}/problems", self.base));
        if let Some(k) = kind {
            req = req.query(&[("kind", k.as_str())]);
        }
        if include_dismissed {
            req = req.query(&[("include_dismissed", "true")]);
        }
        self.send(req).await
    }

    pub async fn dismiss(self, id: i64) -> Res<()> {
        self.post::<serde_json::Value>(&format!("/problems/{id}/dismiss"))
            .await
            .map(|_| ())
    }

    pub async fn activity(self, limit: u32) -> Res<Vec<ActivityEntry>> {
        self.get(&format!("/activity?limit={limit}")).await
    }

    pub async fn scan(self) -> Res<ScanStarted> {
        self.post("/scan").await
    }

    pub async fn stop_scan(self) -> Res<ScanStopped> {
        self.post("/scan/stop").await
    }

    pub async fn detect(self) -> Res<Vec<DriveCandidate>> {
        self.post("/drives/detect").await
    }

    pub async fn settings(self) -> Res<Settings> {
        self.get("/settings").await
    }

    pub async fn save_settings(self, s: Settings) -> Res<Settings> {
        self.send(self.http.put(format!("{}/settings", self.base)).json(&s))
            .await
    }

    pub async fn plex_status(self) -> Res<PlexStatus> {
        self.get("/plex/status").await
    }

    pub async fn plex_test(self, req: PlexTestRequest) -> Res<PlexTestResult> {
        self.send(
            self.http
                .post(format!("{}/plex/test", self.base))
                .json(&req),
        )
        .await
    }

    pub async fn plex_token(self, token: String) -> Res<()> {
        self.send::<serde_json::Value>(
            self.http
                .put(format!("{}/plex/token", self.base))
                .json(&PlexTokenRequest { token }),
        )
        .await
        .map(|_| ())
    }

    pub async fn plex_sync(self) -> Res<PlexStatus> {
        // A sync reads every library, so give it longer than other calls.
        self.send(
            self.http
                .post(format!("{}/plex/sync", self.base))
                .timeout(Duration::from_secs(600)),
        )
        .await
    }

    pub async fn plex_suggest(self) -> Res<Vec<PathMapSuggestion>> {
        self.get("/plex/path-map/suggest").await
    }

    async fn download(self, req: reqwest::RequestBuilder, fallback: &str) -> Res<Download> {
        let res = req
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(describe)?;
        let status = res.status();
        if !status.is_success() {
            let body: Option<mediaorg_api::ApiError> = res.json().await.ok();
            return Err(body.map_or_else(|| format!("the service answered {status}"), |e| e.error));
        }
        let name = res
            .headers()
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .and_then(attachment_name)
            .unwrap_or_else(|| fallback.to_string());
        let bytes = res.bytes().await.map_err(describe)?.to_vec();
        Ok(Download { name, bytes })
    }

    pub async fn report(
        self,
        kind: ReportKind,
        format: ReportFormat,
        problem_kind: Option<ProblemKind>,
    ) -> Res<Download> {
        let mut req = self
            .http
            .get(format!("{}/reports/{}", self.base, kind.as_str()))
            .timeout(Duration::from_secs(120))
            .query(&[("format", format.as_str())]);
        if let Some(k) = problem_kind {
            req = req.query(&[("problem_kind", k.as_str())]);
        }
        let fallback = format!("mediaorg-{}.{}", kind.as_str(), format.as_str());
        self.download(req, &fallback).await
    }

    pub async fn backup(self) -> Res<Download> {
        let req = self
            .http
            .get(format!("{}/catalog/backup", self.base))
            .timeout(Duration::from_secs(300));
        self.download(req, "mediaorg-catalog.db").await
    }

    /// Poster JPEG; `None` when the title has none.
    pub async fn poster(self, title_id: String) -> Res<Option<Vec<u8>>> {
        let res = self
            .http
            .get(format!("{}/posters/{}", self.base, encode(&title_id)))
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(describe)?;
        match res.status().as_u16() {
            200 => Ok(Some(res.bytes().await.map_err(describe)?.to_vec())),
            404 => Ok(None),
            code => Err(format!("poster: the service answered {code}")),
        }
    }

    pub async fn games(self, q: GamesQuery) -> Res<GamePage> {
        let req = self.http.get(format!("{}/games", self.base)).query(&q);
        self.send(req).await
    }

    pub async fn game_detail(self, id: i64) -> Res<GameDetail> {
        self.get(&format!("/games/{id}")).await
    }

    pub async fn games_shelves(self) -> Res<GameShelves> {
        self.get("/games/shelves").await
    }

    pub async fn games_storage(self) -> Res<GameStorage> {
        self.get("/games/storage").await
    }

    pub async fn game_cover(self, id: i64) -> Res<Option<Vec<u8>>> {
        let res = self
            .http
            .get(format!("{}/games/covers/{id}", self.base))
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(describe)?;
        match res.status().as_u16() {
            200 => Ok(Some(res.bytes().await.map_err(describe)?.to_vec())),
            404 => Ok(None),
            code => Err(format!("cover: the service answered {code}")),
        }
    }
}

/// `attachment; filename="x.csv"` -> `x.csv` (path parts removed).
fn attachment_name(header: &str) -> Option<String> {
    let name = header.split("filename=").nth(1)?.trim().trim_matches('"');
    let name = name.rsplit(['/', '\\']).next()?.trim();
    (!name.is_empty() && name != ".." && name != ".").then(|| name.to_string())
}

/// Percent-encode a path segment (title ids are ASCII-safe except for
/// unusual characters in titles).
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn describe(e: reqwest::Error) -> String {
    if e.is_connect() {
        "cannot reach the service (is mediaorgd running, and is the address right?)".into()
    } else if e.is_timeout() {
        "the service did not answer in time".into()
    } else {
        format!("request failed: {e}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_detection() {
        assert!(Client::new("http://localhost:8740", "t").is_local());
        assert!(Client::new("http://127.0.0.1:8740/", "t").is_local());
        assert!(Client::new("http://[::1]:8740", "t").is_local());
        assert!(!Client::new("http://plexbox:8740", "t").is_local());
        assert!(!Client::new("http://192.168.1.10:8740", "t").is_local());
    }

    #[test]
    fn attachment_names() {
        assert_eq!(
            attachment_name("attachment; filename=\"mediaorg-duplicates-2026-12-05.csv\"")
                .as_deref(),
            Some("mediaorg-duplicates-2026-12-05.csv")
        );
        assert_eq!(
            attachment_name("attachment; filename=\"../../etc/passwd\"").as_deref(),
            Some("passwd")
        );
        assert_eq!(attachment_name("attachment; filename=\"..\""), None);
        assert_eq!(attachment_name("inline"), None);
    }

    #[test]
    fn encodes_segments() {
        assert_eq!(encode("m-amélie-2001"), "m-am%C3%A9lie-2001");
        assert_eq!(encode("s-law-and-order"), "s-law-and-order");
    }

    #[test]
    fn query_string() {
        let q = TitlesQuery {
            q: Some("alien".into()),
            page: 2,
            per_page: 60,
            ..Default::default()
        };
        let url = reqwest::Client::new()
            .get("http://x/titles")
            .query(&q)
            .build()
            .unwrap()
            .url()
            .to_string();
        assert_eq!(url, "http://x/titles?q=alien&page=2&per_page=60");
    }

    #[test]
    fn games_query_string() {
        let q = GamesQuery {
            q: Some("hades".into()),
            source: Some(GameSource::Steam),
            sort: Some(GameSort::Size),
            page: 1,
            per_page: 60,
            ..Default::default()
        };
        let url = reqwest::Client::new()
            .get("http://x/games")
            .query(&q)
            .build()
            .unwrap()
            .url()
            .to_string();
        assert_eq!(
            url,
            "http://x/games?q=hades&source=steam&sort=size&page=1&per_page=60"
        );
    }
}
