//! The Git hosts' REST APIs: just what Git sync needs. Reading a branch's
//! head and its files' blob hashes, committing several files at once, and
//! keeping one pull (or merge) request open.
//!
//! Errors are plain sentences for the connection's status, since they're
//! shown to whoever set it up.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::Duration;

use reqwest::{Method, RequestBuilder, Response, StatusCode, Url};
use serde_json::{Value, json};

use super::Provider;

/// A file to write or remove in a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Write { path: String, content: String },
    Delete { path: String },
}

/// A commit made.
#[derive(Debug, Clone)]
pub struct Commit {
    pub sha: String,
    pub url: Option<String>,
}

pub struct Remote<'a> {
    pub client: &'a reqwest::Client,
    pub provider: Provider,
    pub api_url: &'a str,
    pub repository: &'a str,
    pub token: &'a str,
}

type Outcome<T> = Result<T, String>;

/// Git's hash of a file's content, as trees list it.
pub fn blob_sha(content: &str) -> String {
    use sha1::{Digest, Sha1};
    let mut hasher = Sha1::new();
    hasher.update(format!("blob {}\0", content.len()).as_bytes());
    hasher.update(content.as_bytes());
    hasher
        .finalize()
        .iter()
        .fold(String::with_capacity(40), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

fn explain(e: &reqwest::Error) -> String {
    let mut message = e.to_string();
    let mut source = std::error::Error::source(e);
    while let Some(s) = source {
        message = format!("{message}: {s}");
        source = s.source();
    }
    message
}

impl Remote<'_> {
    fn host(&self) -> &'static str {
        match self.provider {
            Provider::Github => "GitHub",
            Provider::Gitlab => "GitLab",
        }
    }

    /// The API URL with `segments` appended, each encoded on its own (so a
    /// GitLab project path's slashes are escaped).
    fn url(&self, segments: &[&str]) -> Outcome<Url> {
        let mut url = Url::parse(self.api_url.trim_end_matches('/'))
            .map_err(|_| format!("the API URL {} isn't a URL", self.api_url))?;
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|()| format!("the API URL {} can't have a path", self.api_url))?;
            path.pop_if_empty();
            for s in segments {
                path.push(s);
            }
        }
        Ok(url)
    }

    /// GitHub's `/repos/{owner}/{repo}/…`.
    fn repo(&self, rest: &[&str]) -> Outcome<Url> {
        let (owner, name) = self
            .repository
            .split_once('/')
            .ok_or_else(|| "the repository should be owner/name".to_owned())?;
        let mut segments = vec!["repos", owner, name];
        segments.extend_from_slice(rest);
        self.url(&segments)
    }

    /// GitLab's `/api/v4/projects/{path}/…`.
    fn project(&self, rest: &[&str]) -> Outcome<Url> {
        let mut segments = vec!["api", "v4", "projects", self.repository];
        segments.extend_from_slice(rest);
        self.url(&segments)
    }

    fn request(&self, method: Method, url: Url) -> RequestBuilder {
        let request = self
            .client
            .request(method, url)
            .timeout(Duration::from_secs(30))
            .bearer_auth(self.token)
            .header(reqwest::header::USER_AGENT, "Huxley-Git-Sync");
        match self.provider {
            Provider::Github => request
                .header(reqwest::header::ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28"),
            Provider::Gitlab => request,
        }
    }

    async fn send(&self, request: RequestBuilder) -> Outcome<Response> {
        request
            .send()
            .await
            .map_err(|e| format!("couldn't reach {}: {}", self.host(), explain(&e)))
    }

    /// A failed response as a sentence.
    async fn failed(&self, what: &str, response: Response) -> String {
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        let detail = body["message"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                body["message"]
                    .as_object()
                    .map(|_| body["message"].to_string())
            })
            .or_else(|| body["error"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let hint = match status {
            StatusCode::UNAUTHORIZED => " The token was refused: check it hasn't expired.",
            StatusCode::FORBIDDEN => {
                " The token can't do this: it needs read and write access to the repository's contents (and pull requests, in pull request mode)."
            }
            StatusCode::NOT_FOUND => " Check the repository, and that the token can see it.",
            _ => "",
        };
        let detail: String = detail.chars().take(300).collect();
        format!(
            "{} answered {status} when {what}{}.{hint}",
            self.host(),
            if detail.is_empty() {
                String::new()
            } else {
                format!(": {detail}")
            }
        )
    }

    async fn json(&self, what: &str, request: RequestBuilder) -> Outcome<Value> {
        let response = self.send(request).await?;
        if !response.status().is_success() {
            return Err(self.failed(what, response).await);
        }
        response
            .json()
            .await
            .map_err(|e| format!("{} sent something unexpected when {what}: {e}", self.host()))
    }

    /// The commit at the tip of `branch`; `None` when there's no such branch.
    pub async fn head(&self, branch: &str) -> Outcome<Option<String>> {
        let url = match self.provider {
            Provider::Github => {
                let mut segments = vec!["git", "ref", "heads"];
                segments.extend(branch.split('/'));
                self.repo(&segments)?
            }
            Provider::Gitlab => self.project(&["repository", "branches", branch])?,
        };
        let response = self.send(self.request(Method::GET, url)).await?;
        if response.status() == StatusCode::NOT_FOUND {
            // GitHub answers 404 for an unknown repository too.
            if self.provider == Provider::Github {
                self.json(
                    "reading the repository",
                    self.request(Method::GET, self.repo(&[])?),
                )
                .await?;
            } else {
                self.json(
                    "reading the project",
                    self.request(Method::GET, self.project(&[])?),
                )
                .await?;
            }
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(self
                .failed(&format!("reading the branch {branch}"), response)
                .await);
        }
        let body: Value = response.json().await.map_err(|e| e.to_string())?;
        let sha = match self.provider {
            Provider::Github => body["object"]["sha"].as_str(),
            Provider::Gitlab => body["commit"]["id"].as_str(),
        };
        sha.map(|s| Some(s.to_owned()))
            .ok_or_else(|| format!("{} didn't say which commit {branch} is at", self.host()))
    }

    /// Each file under `folder` ('' for all) at `commit`, by path: its blob
    /// hash.
    pub async fn files(&self, commit: &str, folder: &str) -> Outcome<HashMap<String, String>> {
        let mut out = HashMap::new();
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        match self.provider {
            Provider::Github => {
                let mut url = self.repo(&["git", "trees", commit])?;
                url.query_pairs_mut().append_pair("recursive", "1");
                let body = self
                    .json(
                        "listing the repository's files",
                        self.request(Method::GET, url),
                    )
                    .await?;
                if body["truncated"].as_bool() == Some(true) {
                    return Err("the repository has too many files for GitHub to list at once; use a smaller repository for Huxley's files".to_owned());
                }
                for entry in body["tree"].as_array().into_iter().flatten() {
                    if entry["type"] == "blob"
                        && let (Some(path), Some(sha)) =
                            (entry["path"].as_str(), entry["sha"].as_str())
                        && path.starts_with(&prefix)
                    {
                        out.insert(path.to_owned(), sha.to_owned());
                    }
                }
            }
            Provider::Gitlab => {
                let mut page = 1_u32;
                loop {
                    let mut url = self.project(&["repository", "tree"])?;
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
                    let response = self.send(self.request(Method::GET, url)).await?;
                    // A folder that isn't there yet.
                    if response.status() == StatusCode::NOT_FOUND {
                        return Ok(out);
                    }
                    if !response.status().is_success() {
                        return Err(self
                            .failed("listing the repository's files", response)
                            .await);
                    }
                    let next = response
                        .headers()
                        .get("x-next-page")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse::<u32>().ok());
                    let body: Value = response.json().await.map_err(|e| e.to_string())?;
                    for entry in body.as_array().into_iter().flatten() {
                        if entry["type"] == "blob"
                            && let (Some(path), Some(sha)) =
                                (entry["path"].as_str(), entry["id"].as_str())
                        {
                            out.insert(path.to_owned(), sha.to_owned());
                        }
                    }
                    match next {
                        Some(n) if n > page && page < 1000 => page = n,
                        _ => break,
                    }
                }
            }
        }
        Ok(out)
    }

    /// Commits `changes` on top of `parent` and moves `branch` to the
    /// commit. `existing` is what [`Self::files`] listed, so GitLab knows
    /// which files are new.
    pub async fn commit(
        &self,
        branch: &str,
        parent: &str,
        changes: &[Change],
        existing: &HashMap<String, String>,
        message: &str,
    ) -> Outcome<Commit> {
        match self.provider {
            Provider::Github => self.github_commit(branch, parent, changes, message).await,
            Provider::Gitlab => {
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
                let body = self
                    .json(
                        "committing",
                        self.request(Method::POST, self.project(&["repository", "commits"])?)
                            .json(&json!({
                                "branch": branch,
                                "commit_message": message,
                                "actions": actions,
                            })),
                    )
                    .await?;
                Ok(Commit {
                    sha: body["id"].as_str().unwrap_or_default().to_owned(),
                    url: body["web_url"].as_str().map(str::to_owned),
                })
            }
        }
    }

    async fn github_commit(
        &self,
        branch: &str,
        parent: &str,
        changes: &[Change],
        message: &str,
    ) -> Outcome<Commit> {
        let base = self
            .json(
                "reading the branch's commit",
                self.request(Method::GET, self.repo(&["git", "commits", parent])?),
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
        let tree = self
            .json(
                "writing the files",
                self.request(Method::POST, self.repo(&["git", "trees"])?)
                    .json(&json!({ "base_tree": base_tree, "tree": entries })),
            )
            .await?;
        let commit = self
            .json(
                "committing",
                self.request(Method::POST, self.repo(&["git", "commits"])?)
                    .json(&json!({ "message": message, "tree": tree["sha"], "parents": [parent] })),
            )
            .await?;
        let sha = commit["sha"]
            .as_str()
            .ok_or("GitHub didn't say what the commit is")?
            .to_owned();
        let mut segments = vec!["git", "refs", "heads"];
        segments.extend(branch.split('/'));
        // Not forced: if the branch moved meanwhile, the next pass retries.
        let response = self
            .send(
                self.request(Method::PATCH, self.repo(&segments)?)
                    .json(&json!({ "sha": sha, "force": false })),
            )
            .await?;
        if !response.status().is_success() {
            return Err(self
                .failed(&format!("moving {branch} to the commit"), response)
                .await);
        }
        Ok(Commit {
            url: commit["html_url"].as_str().map(str::to_owned),
            sha,
        })
    }

    /// Points `branch` at `sha`, making it if it isn't there.
    pub async fn reset_branch(&self, branch: &str, sha: &str) -> Outcome<()> {
        match self.provider {
            Provider::Github => {
                let response = self
                    .send(
                        self.request(Method::POST, self.repo(&["git", "refs"])?)
                            .json(&json!({ "ref": format!("refs/heads/{branch}"), "sha": sha })),
                    )
                    .await?;
                if response.status().is_success() {
                    return Ok(());
                }
                if response.status() != StatusCode::UNPROCESSABLE_ENTITY {
                    return Err(self
                        .failed(&format!("making the branch {branch}"), response)
                        .await);
                }
                let mut segments = vec!["git", "refs", "heads"];
                segments.extend(branch.split('/'));
                let response = self
                    .send(
                        self.request(Method::PATCH, self.repo(&segments)?)
                            .json(&json!({ "sha": sha, "force": true })),
                    )
                    .await?;
                if !response.status().is_success() {
                    return Err(self
                        .failed(&format!("starting {branch} again"), response)
                        .await);
                }
                Ok(())
            }
            Provider::Gitlab => {
                let response = self
                    .send(self.request(
                        Method::DELETE,
                        self.project(&["repository", "branches", branch])?,
                    ))
                    .await?;
                if !response.status().is_success() && response.status() != StatusCode::NOT_FOUND {
                    return Err(self
                        .failed(&format!("starting {branch} again"), response)
                        .await);
                }
                let mut url = self.project(&["repository", "branches"])?;
                url.query_pairs_mut()
                    .append_pair("branch", branch)
                    .append_pair("ref", sha);
                self.json(
                    &format!("making the branch {branch}"),
                    self.request(Method::POST, url),
                )
                .await?;
                Ok(())
            }
        }
    }

    /// The open pull (merge) request from `head` into `base`, if any.
    pub async fn open_change(&self, head: &str, base: &str) -> Outcome<Option<String>> {
        let (url, field) = match self.provider {
            Provider::Github => {
                let owner = self.repository.split('/').next().unwrap_or_default();
                let mut url = self.repo(&["pulls"])?;
                url.query_pairs_mut()
                    .append_pair("state", "open")
                    .append_pair("head", &format!("{owner}:{head}"))
                    .append_pair("base", base);
                (url, "html_url")
            }
            Provider::Gitlab => {
                let mut url = self.project(&["merge_requests"])?;
                url.query_pairs_mut()
                    .append_pair("state", "opened")
                    .append_pair("source_branch", head)
                    .append_pair("target_branch", base);
                (url, "web_url")
            }
        };
        let body = self
            .json(
                "looking for the open pull request",
                self.request(Method::GET, url),
            )
            .await?;
        Ok(body
            .as_array()
            .and_then(|a| a.first())
            .and_then(|c| c[field].as_str())
            .map(str::to_owned))
    }

    /// Opens a pull (merge) request from `head` into `base`.
    pub async fn create_change(
        &self,
        head: &str,
        base: &str,
        title: &str,
        body: &str,
    ) -> Outcome<String> {
        let (url, payload, field) = match self.provider {
            Provider::Github => (
                self.repo(&["pulls"])?,
                json!({ "title": title, "head": head, "base": base, "body": body }),
                "html_url",
            ),
            Provider::Gitlab => (
                self.project(&["merge_requests"])?,
                json!({ "title": title, "source_branch": head, "target_branch": base, "description": body }),
                "web_url",
            ),
        };
        let created = self
            .json(
                "opening the pull request",
                self.request(Method::POST, url).json(&payload),
            )
            .await?;
        Ok(created[field].as_str().unwrap_or_default().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blob_hashes_match_git() {
        // `printf 'hello\n' | git hash-object --stdin`
        assert_eq!(
            blob_sha("hello\n"),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
        assert_eq!(blob_sha(""), "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
    }

    #[test]
    fn gitlab_project_paths_are_escaped() {
        let client = reqwest::Client::new();
        let remote = Remote {
            client: &client,
            provider: Provider::Gitlab,
            api_url: "https://gitlab.example/",
            repository: "group/sub/project",
            token: "t",
        };
        assert_eq!(
            remote
                .project(&["repository", "branches", "huxley/sync"])
                .unwrap()
                .as_str(),
            "https://gitlab.example/api/v4/projects/group%2Fsub%2Fproject/repository/branches/huxley%2Fsync"
        );
        let github = Remote {
            provider: Provider::Github,
            api_url: "https://ghe.example/api/v3",
            repository: "acme/automations",
            ..remote
        };
        assert_eq!(
            github.repo(&["git", "trees", "abc"]).unwrap().as_str(),
            "https://ghe.example/api/v3/repos/acme/automations/git/trees/abc"
        );
    }
}
