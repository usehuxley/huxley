//! Bitbucket Cloud: the `src` API (a form that changes several files in
//! one commit) and pull requests. Bitbucket doesn't list files' blob
//! hashes, so the files about to be written are read and hashed here.

use reqwest::{Method, StatusCode, Url};
use serde_json::{Value, json};

use super::{Change, Commit, Files, Outcome, Remote, blob_sha, parts};

/// `/2.0/repositories/{workspace}/{repo}/…`.
pub(super) fn repo(r: &Remote<'_>, rest: &[&str]) -> Outcome<Url> {
    let p = parts(r.repository);
    let mut segments = vec![
        "2.0",
        "repositories",
        p[0],
        p.get(1).copied().unwrap_or_default(),
    ];
    segments.extend_from_slice(rest);
    r.url(&segments)
}

/// The repository on the website: `https://bitbucket.org/{workspace}/{repo}`.
fn site(r: &Remote<'_>) -> String {
    let api = r.api_url.trim_end_matches('/');
    let web = api.replacen("://api.", "://", 1);
    format!("{web}/{}", r.repository)
}

pub(super) async fn head(r: &Remote<'_>, branch: &str) -> Outcome<Option<String>> {
    let url = repo(r, &["refs", "branches", branch])?;
    let response = r.send(r.request(Method::GET, url)).await?;
    if response.status() == StatusCode::NOT_FOUND {
        r.exists(repo(r, &[])?).await?;
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(r
            .failed(&format!("reading the branch {branch}"), response)
            .await);
    }
    let body: Value = response.json().await.map_err(|e| e.to_string())?;
    body["target"]["hash"]
        .as_str()
        .map(|s| Some(s.to_owned()))
        .ok_or_else(|| format!("Bitbucket didn't say which commit {branch} is at"))
}

/// `…/src/{commit}/{path}`, a trailing slash for a folder's listing.
fn src(r: &Remote<'_>, commit: &str, path: &str, folder: bool) -> Outcome<Url> {
    let mut segments = vec!["src", commit];
    segments.extend(path.split('/').filter(|s| !s.is_empty()));
    if folder {
        segments.push("");
    }
    repo(r, &segments)
}

pub(super) async fn files(
    r: &Remote<'_>,
    commit: &str,
    folder: &str,
    wanted: &[&str],
) -> Outcome<Files> {
    let mut out = Files::new();
    let mut url = src(r, commit, folder, true)?;
    url.query_pairs_mut()
        .append_pair("max_depth", "30")
        .append_pair("pagelen", "100");
    for _ in 0..1000 {
        let response = r.send(r.request(Method::GET, url.clone())).await?;
        // A folder that isn't there yet.
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(out);
        }
        if !response.status().is_success() {
            return Err(r.failed("listing the repository's files", response).await);
        }
        let body: Value = response.json().await.map_err(|e| e.to_string())?;
        for entry in body["values"].as_array().into_iter().flatten() {
            if entry["type"] == "commit_file"
                && let Some(path) = entry["path"].as_str()
            {
                out.insert(path.to_owned(), String::new());
            }
        }
        match body["next"].as_str().and_then(|n| Url::parse(n).ok()) {
            Some(next) => url = next,
            None => break,
        }
    }
    for path in wanted {
        if out.contains_key(*path) {
            let text = r
                .ok(
                    &format!("reading {path}"),
                    r.request(Method::GET, src(r, commit, path, false)?),
                )
                .await?
                .text()
                .await
                .map_err(|e| e.to_string())?;
            out.insert((*path).to_owned(), blob_sha(&text));
        }
    }
    Ok(out)
}

/// `pairs` as a form body.
fn form(pairs: &[(&str, &str)]) -> String {
    let mut url = Url::parse("form:x").expect("a URL");
    url.query_pairs_mut().extend_pairs(pairs);
    url.query().unwrap_or_default().to_owned()
}

pub(super) async fn commit(
    r: &Remote<'_>,
    branch: &str,
    parent: &str,
    changes: &[Change],
    message: &str,
) -> Outcome<Commit> {
    let mut pairs = vec![
        ("message", message),
        ("branch", branch),
        ("parents", parent),
    ];
    for change in changes {
        match change {
            Change::Write { path, content } => pairs.push((path, content)),
            Change::Delete { path } => pairs.push(("files", path)),
        }
    }
    let response = r
        .ok(
            "committing",
            r.request(Method::POST, repo(r, &["src"])?)
                .header(
                    reqwest::header::CONTENT_TYPE,
                    "application/x-www-form-urlencoded",
                )
                .body(form(&pairs)),
        )
        .await?;
    let sha = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|l| l.to_str().ok())
        .and_then(|l| l.trim_end_matches('/').rsplit('/').next())
        .unwrap_or_default()
        .to_owned();
    Ok(Commit {
        url: (!sha.is_empty()).then(|| format!("{}/commits/{sha}", site(r))),
        sha,
    })
}

pub(super) async fn reset_branch(r: &Remote<'_>, branch: &str, sha: &str) -> Outcome<()> {
    let response = r
        .send(r.request(Method::DELETE, repo(r, &["refs", "branches", branch])?))
        .await?;
    if !response.status().is_success() && response.status() != StatusCode::NOT_FOUND {
        return Err(r
            .failed(&format!("starting {branch} again"), response)
            .await);
    }
    r.ok(
        &format!("making the branch {branch}"),
        r.request(Method::POST, repo(r, &["refs", "branches"])?)
            .json(&json!({ "name": branch, "target": { "hash": sha } })),
    )
    .await?;
    Ok(())
}

pub(super) async fn open_change(r: &Remote<'_>, head: &str, base: &str) -> Outcome<Option<String>> {
    let mut url = repo(r, &["pullrequests"])?;
    url.query_pairs_mut()
        .append_pair("state", "OPEN")
        .append_pair(
            "q",
            &format!("source.branch.name=\"{head}\" AND destination.branch.name=\"{base}\""),
        );
    let body = r
        .json(
            "looking for the open pull request",
            r.request(Method::GET, url),
        )
        .await?;
    Ok(body["values"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|p| p["links"]["html"]["href"].as_str())
        .map(str::to_owned))
}

pub(super) async fn create_change(
    r: &Remote<'_>,
    head: &str,
    base: &str,
    title: &str,
    body: &str,
) -> Outcome<String> {
    let created = r
        .json(
            "opening the pull request",
            r.request(Method::POST, repo(r, &["pullrequests"])?)
                .json(&json!({
                    "title": title, "description": body,
                    "source": { "branch": { "name": head } },
                    "destination": { "branch": { "name": base } },
                })),
        )
        .await?;
    Ok(created["links"]["html"]["href"]
        .as_str()
        .unwrap_or_default()
        .to_owned())
}
