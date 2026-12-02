//! GitHub and GitHub Enterprise Server: the Git data API (refs, trees,
//! commits) and pull requests.

use reqwest::{Method, StatusCode, Url};
use serde_json::{Value, json};

use super::{Change, Commit, Files, Outcome, Remote, parts};

/// `/repos/{owner}/{repo}/…`.
pub(super) fn repo(r: &Remote<'_>, rest: &[&str]) -> Outcome<Url> {
    let p = parts(r.repository);
    let mut segments = vec!["repos", p[0], p.get(1).copied().unwrap_or_default()];
    segments.extend_from_slice(rest);
    r.url(&segments)
}

/// `/repos/{owner}/{repo}/git/refs/heads/{branch}` (`ref` for reading).
fn head_ref(r: &Remote<'_>, read: bool, branch: &str) -> Outcome<Url> {
    let mut segments = vec!["git", if read { "ref" } else { "refs" }, "heads"];
    segments.extend(branch.split('/'));
    repo(r, &segments)
}

pub(super) async fn head(r: &Remote<'_>, branch: &str) -> Outcome<Option<String>> {
    let response = r
        .send(r.request(Method::GET, head_ref(r, true, branch)?))
        .await?;
    if response.status() == StatusCode::NOT_FOUND {
        // GitHub answers 404 for an unknown repository too.
        r.exists(repo(r, &[])?).await?;
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(r
            .failed(&format!("reading the branch {branch}"), response)
            .await);
    }
    let body: Value = response.json().await.map_err(|e| e.to_string())?;
    body["object"]["sha"]
        .as_str()
        .map(|s| Some(s.to_owned()))
        .ok_or_else(|| format!("GitHub didn't say which commit {branch} is at"))
}

pub(super) async fn files(r: &Remote<'_>, commit: &str) -> Outcome<Files> {
    let mut url = repo(r, &["git", "trees", commit])?;
    url.query_pairs_mut().append_pair("recursive", "1");
    let body = r
        .json(
            "listing the repository's files",
            r.request(Method::GET, url),
        )
        .await?;
    if body["truncated"].as_bool() == Some(true) {
        return Err("the repository has too many files for GitHub to list at once; use a smaller repository for Huxley's files".to_owned());
    }
    Ok(body["tree"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["type"] == "blob")
        .filter_map(|e| {
            Some((
                e["path"].as_str()?.to_owned(),
                e["sha"].as_str()?.to_owned(),
            ))
        })
        .collect())
}

pub(super) async fn commit(
    r: &Remote<'_>,
    branch: &str,
    parent: &str,
    changes: &[Change],
    message: &str,
) -> Outcome<Commit> {
    let base = r
        .json(
            "reading the branch's commit",
            r.request(Method::GET, repo(r, &["git", "commits", parent])?),
        )
        .await?;
    let base_tree = base["tree"]["sha"]
        .as_str()
        .ok_or("GitHub didn't say which tree the commit has")?;
    let entries: Vec<Value> = changes
        .iter()
        .map(|c| match c {
            Change::Write { path, content } => {
                json!({ "path": path, "mode": "100644", "type": "blob", "content": content })
            }
            Change::Delete { path } => {
                json!({ "path": path, "mode": "100644", "type": "blob", "sha": null })
            }
        })
        .collect();
    let tree = r
        .json(
            "writing the files",
            r.request(Method::POST, repo(r, &["git", "trees"])?)
                .json(&json!({ "base_tree": base_tree, "tree": entries })),
        )
        .await?;
    let commit = r
        .json(
            "committing",
            r.request(Method::POST, repo(r, &["git", "commits"])?)
                .json(&json!({ "message": message, "tree": tree["sha"], "parents": [parent] })),
        )
        .await?;
    let sha = commit["sha"]
        .as_str()
        .ok_or("GitHub didn't say what the commit is")?
        .to_owned();
    // Not forced: if the branch moved meanwhile, the next pass retries.
    r.ok(
        &format!("moving {branch} to the commit"),
        r.request(Method::PATCH, head_ref(r, false, branch)?)
            .json(&json!({ "sha": sha, "force": false })),
    )
    .await?;
    Ok(Commit {
        url: commit["html_url"].as_str().map(str::to_owned),
        sha,
    })
}

pub(super) async fn reset_branch(r: &Remote<'_>, branch: &str, sha: &str) -> Outcome<()> {
    let response = r
        .send(
            r.request(Method::POST, repo(r, &["git", "refs"])?)
                .json(&json!({ "ref": format!("refs/heads/{branch}"), "sha": sha })),
        )
        .await?;
    if response.status().is_success() {
        return Ok(());
    }
    if response.status() != StatusCode::UNPROCESSABLE_ENTITY {
        return Err(r
            .failed(&format!("making the branch {branch}"), response)
            .await);
    }
    r.ok(
        &format!("starting {branch} again"),
        r.request(Method::PATCH, head_ref(r, false, branch)?)
            .json(&json!({ "sha": sha, "force": true })),
    )
    .await?;
    Ok(())
}

pub(super) async fn open_change(r: &Remote<'_>, head: &str, base: &str) -> Outcome<Option<String>> {
    let owner = parts(r.repository)[0];
    let mut url = repo(r, &["pulls"])?;
    url.query_pairs_mut()
        .append_pair("state", "open")
        .append_pair("head", &format!("{owner}:{head}"))
        .append_pair("base", base);
    let body = r
        .json(
            "looking for the open pull request",
            r.request(Method::GET, url),
        )
        .await?;
    Ok(body
        .as_array()
        .and_then(|a| a.first())
        .and_then(|c| c["html_url"].as_str())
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
