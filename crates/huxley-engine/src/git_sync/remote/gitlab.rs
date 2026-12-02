//! GitLab.com and self-managed GitLab: the commits API (several files in
//! one commit) and merge requests.

use reqwest::{Method, StatusCode, Url};
use serde_json::{Value, json};

use super::{Change, Commit, Files, Outcome, Remote};

/// `/api/v4/projects/{path}/…`, the path escaped as one segment.
pub(super) fn project(r: &Remote<'_>, rest: &[&str]) -> Outcome<Url> {
    let mut segments = vec!["api", "v4", "projects", r.repository];
    segments.extend_from_slice(rest);
    r.url(&segments)
}

pub(super) async fn head(r: &Remote<'_>, branch: &str) -> Outcome<Option<String>> {
    let url = project(r, &["repository", "branches", branch])?;
    let response = r.send(r.request(Method::GET, url)).await?;
    if response.status() == StatusCode::NOT_FOUND {
        r.exists(project(r, &[])?).await?;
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
        .ok_or_else(|| format!("GitLab didn't say which commit {branch} is at"))
}

pub(super) async fn files(r: &Remote<'_>, commit: &str, folder: &str) -> Outcome<Files> {
    let mut out = Files::new();
    let mut page = 1_u32;
    loop {
        let mut url = project(r, &["repository", "tree"])?;
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("ref", commit)
                .append_pair("recursive", "true")
                .append_pair("per_page", "100")
                .append_pair("page", &page.to_string());
            if !folder.is_empty() {
                q.append_pair("path", folder);
            }
        }
        let response = r.send(r.request(Method::GET, url)).await?;
        // A folder that isn't there yet.
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(out);
        }
        if !response.status().is_success() {
            return Err(r.failed("listing the repository's files", response).await);
        }
        let next = response
            .headers()
            .get("x-next-page")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u32>().ok());
        let body: Value = response.json().await.map_err(|e| e.to_string())?;
        for entry in body.as_array().into_iter().flatten() {
            if entry["type"] == "blob"
                && let (Some(path), Some(sha)) = (entry["path"].as_str(), entry["id"].as_str())
            {
                out.insert(path.to_owned(), sha.to_owned());
            }
        }
        match next {
            Some(n) if n > page && page < 1000 => page = n,
            _ => return Ok(out),
        }
    }
}

pub(super) async fn commit(
    r: &Remote<'_>,
    branch: &str,
    changes: &[Change],
    existing: &Files,
    message: &str,
) -> Outcome<Commit> {
    let actions: Vec<Value> = changes
        .iter()
        .map(|c| match c {
            Change::Write { path, content } => json!({
                "action": if existing.contains_key(path) { "update" } else { "create" },
                "file_path": path,
                "content": content,
            }),
            Change::Delete { path } => json!({ "action": "delete", "file_path": path }),
        })
        .collect();
    let body = r
        .json(
            "committing",
            r.request(Method::POST, project(r, &["repository", "commits"])?)
                .json(&json!({ "branch": branch, "commit_message": message, "actions": actions })),
        )
        .await?;
    Ok(Commit {
        sha: body["id"].as_str().unwrap_or_default().to_owned(),
        url: body["web_url"].as_str().map(str::to_owned),
    })
}

pub(super) async fn reset_branch(r: &Remote<'_>, branch: &str, sha: &str) -> Outcome<()> {
    let response = r
        .send(r.request(
            Method::DELETE,
            project(r, &["repository", "branches", branch])?,
        ))
        .await?;
    if !response.status().is_success() && response.status() != StatusCode::NOT_FOUND {
        return Err(r
            .failed(&format!("starting {branch} again"), response)
            .await);
    }
    let mut url = project(r, &["repository", "branches"])?;
    url.query_pairs_mut()
        .append_pair("branch", branch)
        .append_pair("ref", sha);
    r.json(
        &format!("making the branch {branch}"),
        r.request(Method::POST, url),
    )
    .await?;
    Ok(())
}

pub(super) async fn open_change(r: &Remote<'_>, head: &str, base: &str) -> Outcome<Option<String>> {
    let mut url = project(r, &["merge_requests"])?;
    url.query_pairs_mut()
        .append_pair("state", "opened")
        .append_pair("source_branch", head)
        .append_pair("target_branch", base);
    let body = r
        .json(
            "looking for the open merge request",
            r.request(Method::GET, url),
        )
        .await?;
    Ok(body
        .as_array()
        .and_then(|a| a.first())
        .and_then(|c| c["web_url"].as_str())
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
            "opening the merge request",
            r.request(Method::POST, project(r, &["merge_requests"])?).json(&json!({
                "title": title, "source_branch": head, "target_branch": base, "description": body,
            })),
        )
        .await?;
    Ok(created["web_url"].as_str().unwrap_or_default().to_owned())
}
