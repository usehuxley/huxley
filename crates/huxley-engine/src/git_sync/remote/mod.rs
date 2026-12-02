//! The Git hosts' REST APIs: just what Git sync needs. Reading a branch's
//! head and its files' blob hashes, committing several files at once, and
//! keeping one pull (or merge) request open. One module per host; Gitea
//! and Forgejo share an API.
//!
//! Errors are plain sentences for the connection's status, since they're
//! shown to whoever set it up.

mod azure;
mod bitbucket;
mod gitea;
mod github;
mod gitlab;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::Duration;

use reqwest::{Method, RequestBuilder, Response, StatusCode, Url};
use serde_json::Value;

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

/// Files in a commit by path: their Git blob hashes. A host that doesn't
/// list hashes (Bitbucket) gives them only for the files asked about, and
/// an empty one for the rest.
pub type Files = HashMap<String, String>;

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

/// The repository's parts: `owner/name`, or Azure DevOps'
/// `organization/project/repository`.
fn parts(repository: &str) -> Vec<&str> {
    repository.split('/').collect()
}

impl Remote<'_> {
    pub(super) const fn host(&self) -> &'static str {
        match self.provider {
            Provider::Github => "GitHub",
            Provider::Gitlab => "GitLab",
            Provider::Gitea => "Gitea",
            Provider::Forgejo => "Forgejo",
            Provider::Bitbucket => "Bitbucket",
            Provider::AzureDevops => "Azure DevOps",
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

    fn request(&self, method: Method, url: Url) -> RequestBuilder {
        let request = self
            .client
            .request(method, url)
            .timeout(Duration::from_secs(30))
            .header(reqwest::header::USER_AGENT, "Huxley-Git-Sync");
        match self.provider {
            Provider::Github => request
                .bearer_auth(self.token)
                .header(reqwest::header::ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28"),
            Provider::Gitlab => request.bearer_auth(self.token),
            Provider::Gitea | Provider::Forgejo => request.header(
                reqwest::header::AUTHORIZATION,
                format!("token {}", self.token),
            ),
            // An app password is `username:password`; an access token is
            // sent as it is.
            Provider::Bitbucket => match self.token.split_once(':') {
                Some((user, password)) => request.basic_auth(user, Some(password)),
                None => request.bearer_auth(self.token),
            },
            // A personal access token goes in Basic auth with no user name.
            Provider::AzureDevops => request
                .basic_auth("", Some(self.token))
                .header(reqwest::header::ACCEPT, "application/json"),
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
            .or_else(|| body["error"]["message"].as_str().map(str::to_owned))
            .or_else(|| body["error"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let hint = match status {
            StatusCode::UNAUTHORIZED | StatusCode::NON_AUTHORITATIVE_INFORMATION => {
                " The token was refused: check it hasn't expired."
            }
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

    /// A successful response to `request`, or what went wrong. Azure DevOps
    /// answers a refused token with 203 and a sign-in page.
    async fn ok(&self, what: &str, request: RequestBuilder) -> Outcome<Response> {
        let response = self.send(request).await?;
        if !response.status().is_success()
            || response.status() == StatusCode::NON_AUTHORITATIVE_INFORMATION
        {
            return Err(self.failed(what, response).await);
        }
        Ok(response)
    }

    async fn json(&self, what: &str, request: RequestBuilder) -> Outcome<Value> {
        self.ok(what, request)
            .await?
            .json()
            .await
            .map_err(|e| format!("{} sent something unexpected when {what}: {e}", self.host()))
    }

    /// Checks the repository is there, after its branch wasn't: a missing
    /// repository is an error, a missing branch isn't.
    async fn exists(&self, url: Url) -> Outcome<()> {
        self.json("reading the repository", self.request(Method::GET, url))
            .await
            .map(|_| ())
    }

    /// The commit at the tip of `branch`; `None` when there's no such branch.
    pub async fn head(&self, branch: &str) -> Outcome<Option<String>> {
        match self.provider {
            Provider::Github => github::head(self, branch).await,
            Provider::Gitlab => gitlab::head(self, branch).await,
            Provider::Gitea | Provider::Forgejo => gitea::head(self, branch).await,
            Provider::Bitbucket => bitbucket::head(self, branch).await,
            Provider::AzureDevops => azure::head(self, branch).await,
        }
    }

    /// Each file under `folder` ('' for all) at `commit`, by path: its blob
    /// hash. `wanted` are the files about to be written, for hosts that
    /// have to read them to hash them.
    pub async fn files(&self, commit: &str, folder: &str, wanted: &[&str]) -> Outcome<Files> {
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let mut files = match self.provider {
            Provider::Github => github::files(self, commit).await?,
            Provider::Gitlab => gitlab::files(self, commit, folder).await?,
            Provider::Gitea | Provider::Forgejo => gitea::files(self, commit).await?,
            Provider::Bitbucket => bitbucket::files(self, commit, folder, wanted).await?,
            Provider::AzureDevops => azure::files(self, commit, folder).await?,
        };
        files.retain(|path, _| path.starts_with(&prefix));
        Ok(files)
    }

    /// Commits `changes` on top of `parent` and moves `branch` to the
    /// commit. `existing` is what [`Self::files`] listed, for hosts that
    /// need to know which files are new.
    pub async fn commit(
        &self,
        branch: &str,
        parent: &str,
        changes: &[Change],
        existing: &Files,
        message: &str,
    ) -> Outcome<Commit> {
        match self.provider {
            Provider::Github => github::commit(self, branch, parent, changes, message).await,
            Provider::Gitlab => gitlab::commit(self, branch, changes, existing, message).await,
            Provider::Gitea | Provider::Forgejo => {
                gitea::commit(self, branch, changes, existing, message).await
            }
            Provider::Bitbucket => bitbucket::commit(self, branch, parent, changes, message).await,
            Provider::AzureDevops => {
                azure::commit(self, branch, parent, changes, existing, message).await
            }
        }
    }

    /// Points `branch` at `sha`, making it if it isn't there.
    pub async fn reset_branch(&self, branch: &str, sha: &str) -> Outcome<()> {
        match self.provider {
            Provider::Github => github::reset_branch(self, branch, sha).await,
            Provider::Gitlab => gitlab::reset_branch(self, branch, sha).await,
            Provider::Gitea | Provider::Forgejo => gitea::reset_branch(self, branch, sha).await,
            Provider::Bitbucket => bitbucket::reset_branch(self, branch, sha).await,
            Provider::AzureDevops => azure::reset_branch(self, branch, sha).await,
        }
    }

    /// The open pull (merge) request from `head` into `base`, if any.
    pub async fn open_change(&self, head: &str, base: &str) -> Outcome<Option<String>> {
        match self.provider {
            Provider::Github => github::open_change(self, head, base).await,
            Provider::Gitlab => gitlab::open_change(self, head, base).await,
            Provider::Gitea | Provider::Forgejo => gitea::open_change(self, head, base).await,
            Provider::Bitbucket => bitbucket::open_change(self, head, base).await,
            Provider::AzureDevops => azure::open_change(self, head, base).await,
        }
    }

    /// Opens a pull (merge) request from `head` into `base`.
    pub async fn create_change(
        &self,
        head: &str,
        base: &str,
        title: &str,
        body: &str,
    ) -> Outcome<String> {
        match self.provider {
            Provider::Github => github::create_change(self, head, base, title, body).await,
            Provider::Gitlab => gitlab::create_change(self, head, base, title, body).await,
            Provider::Gitea | Provider::Forgejo => {
                gitea::create_change(self, head, base, title, body).await
            }
            Provider::Bitbucket => bitbucket::create_change(self, head, base, title, body).await,
            Provider::AzureDevops => azure::create_change(self, head, base, title, body).await,
        }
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

    fn remote<'a>(
        client: &'a reqwest::Client,
        provider: Provider,
        api: &'a str,
        repo: &'a str,
    ) -> Remote<'a> {
        Remote {
            client,
            provider,
            api_url: api,
            repository: repo,
            token: "t",
        }
    }

    #[test]
    fn repository_paths_are_escaped() {
        let client = reqwest::Client::new();
        let gitlab = remote(
            &client,
            Provider::Gitlab,
            "https://gitlab.example/",
            "group/sub/project",
        );
        assert_eq!(
            gitlab::project(&gitlab, &["repository", "branches", "huxley/sync"])
                .unwrap()
                .as_str(),
            "https://gitlab.example/api/v4/projects/group%2Fsub%2Fproject/repository/branches/huxley%2Fsync"
        );
        let github = remote(
            &client,
            Provider::Github,
            "https://ghe.example/api/v3",
            "acme/automations",
        );
        assert_eq!(
            github::repo(&github, &["git", "trees", "abc"])
                .unwrap()
                .as_str(),
            "https://ghe.example/api/v3/repos/acme/automations/git/trees/abc"
        );
        let gitea = remote(
            &client,
            Provider::Forgejo,
            "https://codeberg.org",
            "acme/automations",
        );
        assert_eq!(
            gitea::repo(&gitea, &["branches", "main"]).unwrap().as_str(),
            "https://codeberg.org/api/v1/repos/acme/automations/branches/main"
        );
        let bitbucket = remote(
            &client,
            Provider::Bitbucket,
            "https://api.bitbucket.org",
            "acme/automations",
        );
        assert_eq!(
            bitbucket::repo(&bitbucket, &["refs", "branches", "huxley/sync"])
                .unwrap()
                .as_str(),
            "https://api.bitbucket.org/2.0/repositories/acme/automations/refs/branches/huxley%2Fsync"
        );
        let azure = remote(
            &client,
            Provider::AzureDevops,
            "https://dev.azure.com",
            "acme/Ops Team/automations",
        );
        assert_eq!(
            azure::repo(&azure, &["refs"], &[("filter", "heads/main")])
                .unwrap()
                .as_str(),
            "https://dev.azure.com/acme/Ops%20Team/_apis/git/repositories/automations/refs?filter=heads%2Fmain&api-version=7.1"
        );
    }
}
