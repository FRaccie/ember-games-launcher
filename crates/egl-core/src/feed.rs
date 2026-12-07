//! GitHub's release list of a repository, asked for as rarely as the launcher can.
//!
//! The launcher reads GitHub's API without signing in, and every program on a
//! connection shares that address's limit of 60 calls an hour (a 304 to an ETag
//! counts too when not signed in). So:
//! - a list fetched less than `FRESH_SECS` ago answers without asking (opening the window again from
//!   the tray, a restart, the catalog's update), unless the player asks for a new look (Scan again);
//! - lists are kept in the launcher's data folder, so a restart starts from them;
//! - when GitHub refuses because the limit is used up, the kept list answers,
//!   marked with when it was fetched.

use crate::install::{self, InstallError};
use crate::releases::{self, GhRelease};
use reqwest::header::{HeaderMap, ACCEPT};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Every start and every opening of the window checks every game; a list this young is not asked for again.
pub const FRESH_SECS: u64 = 60 * 60;

/// A repository's releases, newest first as GitHub lists them.
#[derive(Debug, Clone)]
pub struct Listing {
    pub releases: Vec<GhRelease>,
    /// When GitHub gave the list (unix seconds).
    pub fetched: u64,
    /// Set when GitHub refused a newer look and this is the kept list.
    pub refused: Option<Refused>,
}

/// GitHub's limit for this connection is used up.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    /// When GitHub takes calls again (unix seconds), when it said.
    pub until: Option<u64>,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GitHub's hourly limit of release checks for this connection is used up")?;
        match self.until.map(|t| t.saturating_sub(install::now()).div_ceil(60)) {
            Some(m) if m > 0 => write!(f, "; it opens again in about {m} min"),
            _ => write!(f, "; try again in a few minutes"),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FeedError {
    #[error("{0}")]
    Limit(Refused),
    #[error(transparent)]
    Fetch(#[from] InstallError),
    #[error("GitHub answered oddly: {0}")]
    Odd(#[from] serde_json::Error),
}

/// What the launcher keeps of a list between starts. A file that no longer reads counts as nothing kept.
#[derive(Serialize, Deserialize)]
struct Kept {
    fetched: u64,
    releases: Vec<GhRelease>,
}

impl Kept {
    fn listing(self, refused: Option<Refused>) -> Listing {
        Listing { releases: self.releases, fetched: self.fetched, refused }
    }
}

enum Answer {
    List(String),
    Limited(Refused),
}

/// The release lists of every repository the catalog names, one look at a time per repository.
pub struct Feed {
    dir: PathBuf,
    repos: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl Feed {
    /// Lists are kept in `dir`.
    pub fn new(dir: PathBuf) -> Feed {
        Feed { dir, repos: Mutex::new(HashMap::new()) }
    }

    /// `again`: ask GitHub even when the kept list is fresh (the player asked for a new look).
    pub async fn list(&self, http: &reqwest::Client, repo: &str, again: bool) -> Result<Listing, FeedError> {
        if let Some(dir) = releases::local_dir() {
            let file = dir.join(format!("{}.json", repo.replace('/', "@")));
            if let Ok(text) = std::fs::read_to_string(&file) {
                return Ok(Listing { releases: serde_json::from_str(&text)?, fetched: install::now(), refused: None });
            }
        }
        let url = releases::api_url(repo);
        if !releases::allowed_url(&url) {
            return Err(InstallError::Host(url).into());
        }
        self.list_at(http, repo, &url, again).await
    }

    /// `list` without the host check, so tests can serve the list locally.
    async fn list_at(&self, http: &reqwest::Client, repo: &str, url: &str, again: bool) -> Result<Listing, FeedError> {
        // Two looks at one repository at once (a start checks every game while the catalog updates) make one call.
        let turn = self.repos.lock().unwrap().entry(repo.to_string()).or_default().clone();
        let _turn = turn.lock().await;
        // The catalog allows only plain owner/name, so this is one file name.
        let path = self.dir.join(format!("{}.json", repo.replace('/', "@")));
        let kept: Option<Kept> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let now = install::now();
        // A list dated ahead of the clock (the clock was moved back) is not fresh.
        let fresh = |k: &Kept| k.fetched <= now && now - k.fetched < FRESH_SECS;
        let kept = match kept {
            Some(k) if !again && fresh(&k) => return Ok(k.listing(None)),
            other => other,
        };
        let body = match ask(http, url).await? {
            Answer::List(body) => body,
            Answer::Limited(r) => {
                return match kept {
                    Some(k) => Ok(k.listing(Some(r))),
                    None => Err(FeedError::Limit(r)),
                }
            }
        };
        let got = Kept { fetched: now, releases: serde_json::from_str(&body)? };
        // A list that cannot be kept is still the answer, but every later look will ask GitHub again.
        if let Err(e) = install::write_atomic(&path, &serde_json::to_vec(&got)?) {
            eprintln!("release list of {repo} not kept in {}: {e}", path.display());
        }
        Ok(got.listing(None))
    }
}

async fn ask(http: &reqwest::Client, url: &str) -> Result<Answer, InstallError> {
    let resp = http.get(url).header(ACCEPT, "application/vnd.github+json").send().await?;
    if let Some(r) = limited(resp.status(), resp.headers()) {
        return Ok(Answer::Limited(r));
    }
    Ok(Answer::List(resp.error_for_status()?.text().await?))
}

/// GitHub's answer when the limit is used up: 429, or 403 with no calls remaining or a Retry-After.
fn limited(status: StatusCode, h: &HeaderMap) -> Option<Refused> {
    let number = |name: &str| h.get(name).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
    let retry_after = number("retry-after");
    let used_up = status == StatusCode::TOO_MANY_REQUESTS
        || (status == StatusCode::FORBIDDEN && (number("x-ratelimit-remaining") == Some(0) || retry_after.is_some()));
    used_up.then(|| Refused { until: number("x-ratelimit-reset").or(retry_after.map(|s| install::now() + s)) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{http::StatusCode as S, response::IntoResponse, routing::get, Router};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

    const LIST: &str = r#"[{"tag_name":"v1.0.0-beta.16","prerelease":true,"assets":[]}]"#;

    struct Github {
        calls: AtomicUsize,
        limited: AtomicBool,
    }

    async fn serve(gh: Arc<Github>) -> String {
        let app = Router::new().route(
            "/releases",
            get(move || {
                let gh = gh.clone();
                async move {
                    gh.calls.fetch_add(1, SeqCst);
                    if gh.limited.load(SeqCst) {
                        return (
                            S::FORBIDDEN,
                            [("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "4102444800")],
                            "",
                        )
                            .into_response();
                    }
                    (S::OK, LIST).into_response()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}/releases")
    }

    fn date(dir: &std::path::Path, fetched: u64) {
        let p = dir.join("o@r.json");
        let mut k: Kept = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        k.fetched = fetched;
        std::fs::write(&p, serde_json::to_vec(&k).unwrap()).unwrap();
    }

    #[tokio::test]
    async fn lists_are_kept_and_answer_when_github_refuses() {
        let gh = Arc::new(Github { calls: AtomicUsize::new(0), limited: AtomicBool::new(false) });
        let url = serve(gh.clone()).await;
        let t = tempfile::tempdir().unwrap();
        let http = install::client();
        let tag = |l: &Listing| l.releases[0].tag_name.clone();

        let feed = Feed::new(t.path().to_path_buf());
        let first = feed.list_at(&http, "o/r", &url, false).await.unwrap();
        assert_eq!((tag(&first), first.refused.clone()), ("v1.0.0-beta.16".into(), None));
        // Fresh: answered without asking, also by a new start that finds the kept list.
        feed.list_at(&http, "o/r", &url, false).await.unwrap();
        Feed::new(t.path().to_path_buf()).list_at(&http, "o/r", &url, false).await.unwrap();
        assert_eq!(gh.calls.load(SeqCst), 1);
        // Scan again: asked for although fresh.
        feed.list_at(&http, "o/r", &url, true).await.unwrap();
        assert_eq!(gh.calls.load(SeqCst), 2);

        // Older: asked for again. So is one dated ahead of the clock.
        date(t.path(), 0);
        let again = feed.list_at(&http, "o/r", &url, false).await.unwrap();
        assert_eq!((again.refused.is_none(), again.fetched > 0, gh.calls.load(SeqCst)), (true, true, 3));
        date(t.path(), install::now() + 86_400);
        feed.list_at(&http, "o/r", &url, false).await.unwrap();
        assert_eq!(gh.calls.load(SeqCst), 4);

        // Limit used up: the kept list answers, marked, with GitHub's reset time.
        gh.limited.store(true, SeqCst);
        date(t.path(), 0);
        let kept = feed.list_at(&http, "o/r", &url, false).await.unwrap();
        assert_eq!(
            (tag(&kept), kept.refused, kept.fetched),
            ("v1.0.0-beta.16".into(), Some(Refused { until: Some(4102444800) }), 0)
        );

        // With nothing kept, the refusal is the answer, in words.
        let empty = tempfile::tempdir().unwrap();
        let e = Feed::new(empty.path().to_path_buf()).list_at(&http, "o/r", &url, false).await.unwrap_err();
        assert!(matches!(e, FeedError::Limit(_)));
        assert!(
            e.to_string().starts_with("GitHub's hourly limit of release checks for this connection is used up"),
            "{e}"
        );
    }

    #[tokio::test]
    async fn one_look_at_a_time_per_repository() {
        let gh = Arc::new(Github { calls: AtomicUsize::new(0), limited: AtomicBool::new(false) });
        let url = serve(gh.clone()).await;
        let t = tempfile::tempdir().unwrap();
        let (feed, http) = (Feed::new(t.path().to_path_buf()), install::client());
        let (a, b, c) = tokio::join!(
            feed.list_at(&http, "o/r", &url, false),
            feed.list_at(&http, "o/r", &url, false),
            feed.list_at(&http, "o/r", &url, false)
        );
        assert!(a.is_ok() && b.is_ok() && c.is_ok());
        assert_eq!(gh.calls.load(SeqCst), 1);
    }

    #[test]
    fn limit_answers_are_told_from_other_refusals() {
        let h = |pairs: &[(&'static str, &str)]| {
            let mut m = HeaderMap::new();
            for (k, v) in pairs {
                m.insert(*k, v.parse().unwrap());
            }
            m
        };
        let reset = h(&[("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "1700000000")]);
        assert_eq!(limited(StatusCode::FORBIDDEN, &reset), Some(Refused { until: Some(1700000000) }));
        assert_eq!(limited(StatusCode::TOO_MANY_REQUESTS, &HeaderMap::new()), Some(Refused { until: None }));
        assert!(limited(StatusCode::FORBIDDEN, &h(&[("retry-after", "60")])).unwrap().until.is_some());
        // A 403 with calls left is some other refusal (a blocked repository), not the limit.
        assert_eq!(limited(StatusCode::FORBIDDEN, &h(&[("x-ratelimit-remaining", "12")])), None);
        assert_eq!(limited(StatusCode::NOT_FOUND, &reset), None);
        assert_eq!(
            Refused { until: Some(install::now() + 600) }.to_string(),
            "GitHub's hourly limit of release checks for this connection is used up; it opens again in about 10 min"
        );
    }
}
