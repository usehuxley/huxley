//! Gitea and Forgejo (Codeberg included), which share an API: the
//! contents API changes several files in one commit (Gitea 1.20+), and
//! branches are made from a commit (Gitea 1.22+, Forgejo 7+).

use base64::Engine as _;
use reqwest::{Method, StatusCode, Url};
use serde_json::{Value, json};

use super::{Change, Commit, Files, Outcome, Remote, parts};

/// `/api/v1/repos/{owner}/{repo}/…`.
pub(super) fn repo(r: &Remote<'_>, rest: &[&str]) -> Outcome<Url> {
    let p = parts(r.repository);
    let mut segments = vec![
        "api",
        "v1",
        "repos",
        p[0],
        p.get(1).copied().unwrap_or_default(),
    ];
    segments.extend_from_slice(rest);
    r.url(&segments)
}

/// `…/branches/{branch}`, the branch's slashes kept.
fn branch_url(r: &Remote<'_>, branch: &str) -> Outcome<Url> {
    let mut segments = vec!["branches"];
    segments.extend(branch.split('/'));
    repo(r, &segments)
}

pub(super) async fn head(r: &Remote<'_>, branch: &str) -> Outcome<Option<String>> {
    let response = r
        .send(r.request(Method::GET, branch_url(r, branch)?))
        .await?;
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
    body["commit"]["id"]
        .as_str()
        .map(|s| Some(s.to_owned()))
        .ok_or_else(|| format!("{} didn't say which commit {branch} is at", r.host()))
}

pub(super) async fn files(r: &Remote<'_>, commit: &str) -> Outcome<Files> {
    let mut out = Files::new();
    // Pages hold what the server allows; total_count says when to stop.
    let mut seen = 0;
    for page in 1..=1000_u32 {
        let mut url = repo(r, &["git", "trees", commit])?;
        url.query_pairs_mut()
            .append_pair("recursive", "true")
            .append_pair("per_page", "1000")
            .append_pair("page", &page.to_string());
        let body = r
            .json(
                "listing the repository's files",
                r.request(Method::GET, url),
            )
            .await?;
        let entries = body["tree"].as_array().cloned().unwrap_or_default();
        for e in &entries {
            if e["type"] == "blob"
                && let (Some(path), Some(sha)) = (e["path"].as_str(), e["sha"].as_str())
            {
                out.insert(path.to_owned(), sha.to_owned());
            }
        }
        seen += entries.len() as u64;
        if entries.is_empty() || seen >= body["total_count"].as_u64().unwrap_or(0) {
            break;
        }
    }
    Ok(out)
}

pub(super) async fn commit(
    r: &Remote<'_>,
    branch: &str,
    changes: &[Change],
    existing: &Files,
    message: &str,
) -> Outcome<Commit> {
    let files: Vec<Value> = changes
        .iter()
        .map(|c| match c {
            Change::Write { path, content } => match existing.get(path) {
                Some(sha) => json!({
                    "operation": "update", "path": path, "sha": sha,
                    "content": base64::engine::general_purpose::STANDARD.encode(content),
                }),
                None => json!({
                    "operation": "create", "path": path,
                    "content": base64::engine::general_purpose::STANDARD.encode(content),
                }),
            },
            Change::Delete { path } => json!({
                "operation": "delete", "path": path,
                "sha": existing.get(path).cloned().unwrap_or_default(),
            }),
        })
        .collect();
    let body = r
        .json(
            "committing",
            r.request(Method::POST, repo(r, &["contents"])?)
                .json(&json!({ "branch": branch, "message": message, "files": files })),
        )
        .await?;
    Ok(Commit {
        sha: body["commit"]["sha"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        url: body["commit"]["html_url"].as_str().map(str::to_owned),
    })
}

pub(super) async fn reset_branch(r: &Remote<'_>, branch: &str, sha: &str) -> Outcome<()> {
    let response = r
        .send(r.request(Method::DELETE, branch_url(r, branch)?))
        .await?;
    if !response.status().is_success() && response.status() != StatusCode::NOT_FOUND {
        return Err(r
            .failed(&format!("starting {branch} again"), response)
            .await);
    }
    r.ok(
        &format!("making the branch {branch}"),
        r.request(Method::POST, repo(r, &["branches"])?)
            .json(&json!({ "new_branch_name": branch, "old_ref_name": sha })),
    )
    .await?;
    Ok(())
}

pub(super) async fn open_change(r: &Remote<'_>, head: &str, base: &str) -> Outcome<Option<String>> {
    let mut url = repo(r, &["pulls"])?;
    url.query_pairs_mut()
        .append_pair("state", "open")
        .append_pair("limit", "50");
    let body = r
        .json(
            "looking for the open pull request",
            r.request(Method::GET, url),
        )
        .await?;
    Ok(body
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["head"]["ref"] == head && p["base"]["ref"] == base)
        .and_then(|p| p["html_url"].as_str())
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
            r.request(Method::POST, repo(r, &["pulls"])?)
                .json(&json!({ "title": title, "head": head, "base": base, "body": body })),
        )
        .await?;
    Ok(created["html_url"].as_str().unwrap_or_default().to_owned())
}
