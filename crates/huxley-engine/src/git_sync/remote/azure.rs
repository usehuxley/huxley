//! Azure DevOps Services and Server: Azure Repos' pushes API (several
//! files in one commit, on top of a given commit) and pull requests. The
//! repository is `organization/project/repository` (on Server, the
//! collection takes the organization's place).

use reqwest::{Method, StatusCode, Url};
use serde_json::{Value, json};

use super::{Change, Commit, Files, Outcome, Remote, parts};

const API_VERSION: &str = "7.1";
const NO_COMMIT: &str = "0000000000000000000000000000000000000000";

/// `/{organization}/{project}/_apis/git/repositories/{repo}/…?…&api-version`.
pub(super) fn repo(r: &Remote<'_>, rest: &[&str], query: &[(&str, &str)]) -> Outcome<Url> {
    let p = parts(r.repository);
    if p.len() != 3 {
        return Err("the repository should be organization/project/repository".to_owned());
    }
    let mut segments = vec![p[0], p[1], "_apis", "git", "repositories", p[2]];
    segments.extend_from_slice(rest);
    let mut url = r.url(&segments)?;
    url.query_pairs_mut()
        .extend_pairs(query)
        .append_pair("api-version", API_VERSION);
    Ok(url)
}

/// The repository on the website: `…/{organization}/{project}/_git/{repo}`.
fn site(r: &Remote<'_>) -> Outcome<Url> {
    let p = parts(r.repository);
    r.url(&[p[0], p[1], "_git", p.get(2).copied().unwrap_or_default()])
}

fn web(r: &Remote<'_>, rest: &[&str]) -> Option<String> {
    let mut url = site(r).ok()?;
    url.path_segments_mut().ok()?.extend(rest);
    Some(url.to_string())
}

pub(super) async fn head(r: &Remote<'_>, branch: &str) -> Outcome<Option<String>> {
    let filter = format!("heads/{branch}");
    let body = r
        .json(
            &format!("reading the branch {branch}"),
            r.request(Method::GET, repo(r, &["refs"], &[("filter", &filter)])?),
        )
        .await?;
    // The filter matches by prefix: main also finds main-old.
    let name = format!("refs/heads/{branch}");
    Ok(body["value"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|v| v["name"] == name.as_str())
        .and_then(|v| v["objectId"].as_str())
        .map(str::to_owned))
}

pub(super) async fn files(r: &Remote<'_>, commit: &str, folder: &str) -> Outcome<Files> {
    let scope = format!("/{folder}");
    let url = repo(
        r,
        &["items"],
        &[
            ("scopePath", &scope),
            ("recursionLevel", "Full"),
            ("versionDescriptor.version", commit),
            ("versionDescriptor.versionType", "commit"),
        ],
    )?;
    let response = r.send(r.request(Method::GET, url)).await?;
    // A folder that isn't there yet.
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(Files::new());
    }
    if !response.status().is_success() {
        return Err(r.failed("listing the repository's files", response).await);
    }
    let body: Value = response.json().await.map_err(|e| e.to_string())?;
    Ok(body["value"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["gitObjectType"] == "blob")
        .filter_map(|v| {
            Some((
                v["path"].as_str()?.trim_start_matches('/').to_owned(),
                v["objectId"].as_str()?.to_owned(),
            ))
        })
        .collect())
}

pub(super) async fn commit(
    r: &Remote<'_>,
    branch: &str,
    parent: &str,
    changes: &[Change],
    existing: &Files,
    message: &str,
) -> Outcome<Commit> {
    let changes: Vec<Value> = changes
        .iter()
        .map(|c| match c {
            Change::Write { path, content } => json!({
                "changeType": if existing.contains_key(path) { "edit" } else { "add" },
                "item": { "path": format!("/{path}") },
                "newContent": { "content": content, "contentType": "rawtext" },
            }),
            Change::Delete { path } => json!({
                "changeType": "delete", "item": { "path": format!("/{path}") },
            }),
        })
        .collect();
    // Pushed on top of `parent`: if the branch moved meanwhile, it's
    // refused and the next pass retries.
    let body = r
        .json(
            "committing",
            r.request(Method::POST, repo(r, &["pushes"], &[])?).json(&json!({
                "refUpdates": [{ "name": format!("refs/heads/{branch}"), "oldObjectId": parent }],
                "commits": [{ "comment": message, "changes": changes }],
            })),
        )
        .await?;
    let sha = body["commits"][0]["commitId"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    Ok(Commit {
        url: web(r, &["commit", &sha]),
        sha,
    })
}

pub(super) async fn reset_branch(r: &Remote<'_>, branch: &str, sha: &str) -> Outcome<()> {
    let old = head(r, branch)
        .await?
        .unwrap_or_else(|| NO_COMMIT.to_owned());
    let body = r
        .json(
            &format!("starting {branch} again"),
            r.request(Method::POST, repo(r, &["refs"], &[])?)
                .json(&json!([{
                    "name": format!("refs/heads/{branch}"), "oldObjectId": old, "newObjectId": sha,
                }])),
        )
        .await?;
    let update = &body["value"][0];
    if update["success"] == false {
        return Err(format!(
            "Azure DevOps didn't move {branch}: {}",
            update["updateStatus"].as_str().unwrap_or("refused")
        ));
    }
    Ok(())
}

fn change_url(r: &Remote<'_>, pull: &Value) -> Option<String> {
    let id = pull["pullRequestId"].as_i64()?;
    web(r, &["pullrequest", &id.to_string()])
}

pub(super) async fn open_change(r: &Remote<'_>, head: &str, base: &str) -> Outcome<Option<String>> {
    let source = format!("refs/heads/{head}");
    let target = format!("refs/heads/{base}");
    let url = repo(
        r,
        &["pullrequests"],
        &[
            ("searchCriteria.sourceRefName", &source),
            ("searchCriteria.targetRefName", &target),
            ("searchCriteria.status", "active"),
        ],
    )?;
    let body = r
        .json(
            "looking for the open pull request",
            r.request(Method::GET, url),
        )
        .await?;
    Ok(body["value"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|p| change_url(r, p)))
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
            r.request(Method::POST, repo(r, &["pullrequests"], &[])?)
                .json(&json!({
                    "sourceRefName": format!("refs/heads/{head}"),
                    "targetRefName": format!("refs/heads/{base}"),
                    "title": title, "description": body,
                })),
        )
        .await?;
    Ok(change_url(r, &created).unwrap_or_default())
}
