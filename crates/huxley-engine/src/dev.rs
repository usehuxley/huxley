//! The `development` module's steps (`core.story.*`): making, finding and
//! reading stories, commenting on them, moving them to another state and
//! changing their fields, for workflows such as the built-in Development
//! Git pack's "a merged pull request finishes the story" (sc-333; it was a
//! fixed rule in the Git webhook before), or "a bug ticket becomes a
//! story".

use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_dev::DevError;
use huxley_dev::collab::{self, CommentInput};
use huxley_dev::config::StateCategory;
use huxley_dev::stories::{self, Move, StoryFilter, StoryInput, StoryType};
use serde_json::{Value as Json, json};
use time::Date;
use uuid::Uuid;

use crate::Engine;
use crate::hooks::{given, parse};
use crate::triage::{id, internal};
use crate::walk::error;

fn map(e: DevError) -> Json {
    match e {
        DevError::NotFound => error("not_found", "there's no such story here"),
        DevError::Invalid(field, message) => error("input", format!("{field}: {message}")),
        DevError::VersionConflict => error("conflict", e.to_string()),
        DevError::Forbidden(m) | DevError::InUse(m) => error("conflict", m),
        other => internal(other),
    }
}

/// An id to change: left out keeps the story's, an empty string clears it.
enum IdChange {
    Keep,
    To(Option<Uuid>),
}

impl IdChange {
    const fn or(self, before: Option<Uuid>) -> Option<Uuid> {
        match self {
            Self::Keep => before,
            Self::To(id) => id,
        }
    }
}

fn clearable_id(input: &Json, key: &str) -> Result<IdChange, Json> {
    match &input[key] {
        Json::Null => Ok(IdChange::Keep),
        Json::String(s) if s.trim().is_empty() => Ok(IdChange::To(None)),
        _ => id(input, key).map(IdChange::To),
    }
}

fn ids(input: &Json, key: &str) -> Result<Option<Vec<Uuid>>, Json> {
    match &input[key] {
        Json::Null => Ok(None),
        Json::Array(items) => items
            .iter()
            .map(|v| {
                v.as_str()
                    .and_then(|s| s.trim().parse().ok())
                    .ok_or_else(|| error("input", format!("{key} is a list of ids")))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        _ => Err(error("input", format!("{key} is a list of ids"))),
    }
}

fn flag(input: &Json, key: &str) -> Result<Option<bool>, Json> {
    match &input[key] {
        Json::Null => Ok(None),
        Json::Bool(b) => Ok(Some(*b)),
        Json::String(s) if s == "true" || s == "false" => Ok(Some(s == "true")),
        _ => Err(error("input", format!("{key} is true or false"))),
    }
}

impl Engine {
    /// A transaction over the run's subtree with the story in it, and the
    /// Development module on there.
    async fn story_tx(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<(sqlx::Transaction<'static, sqlx::Postgres>, stories::Story), Json> {
        let story = id(input, "story_id")?.ok_or_else(|| error("input", "story_id is required"))?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let story = stories::get(&mut tx, story).await.map_err(map)?;
        if !self.module_on(huxley_dev::MODULE, story.org_id).await? {
            return Err(error("module_disabled", "Development is turned off"));
        }
        Ok((tx, story))
    }

    /// `core.story.move`: to `state_id`, or the first state of `category`.
    pub(crate) async fn story_move(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let state = id(input, "state_id")?;
        let category = match input["category"].as_str().map(str::trim) {
            None | Some("") => None,
            Some("unstarted") => Some(StateCategory::Unstarted),
            Some("started") => Some(StateCategory::Started),
            Some("done") => Some(StateCategory::Done),
            Some(_) => return Err(error("input", "category is unstarted, started or done")),
        };
        if state.is_some() == category.is_some() {
            return Err(error("input", "give state_id or category (one of them)"));
        }
        let (mut tx, story) = self.story_tx(org_id, input).await?;
        let state_id = match (state, category) {
            (Some(state), _) => state,
            (None, Some(category)) => sqlx::query_scalar(
                "SELECT id FROM dev_states WHERE category = $1 ORDER BY position LIMIT 1",
            )
            .bind(category)
            .fetch_optional(&mut *tx)
            .await
            .map_err(internal)?
            .ok_or_else(|| error("input", "there's no state in that category"))?,
            (None, None) => unreachable!("checked above"),
        };
        let ctx = RequestContext::system(Via::Workflow);
        let moved = if state_id == story.state_id {
            story
        } else {
            stories::move_to(
                &mut tx,
                &ctx,
                story.id,
                &Move {
                    state_id,
                    after_id: None,
                    before_id: None,
                },
            )
            .await
            .map_err(map)?
        };
        tx.commit().await.map_err(internal)?;
        Ok(json!(moved))
    }

    /// `core.story.update`: what's given replaces the story's; the rest
    /// stays.
    pub(crate) async fn story_update(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let text = |key: &str| -> Result<Option<String>, Json> {
            match &input[key] {
                Json::Null => Ok(None),
                Json::String(s) => Ok(Some(s.clone())),
                _ => Err(error("input", format!("{key} is text"))),
            }
        };
        let story_type = match input["story_type"].as_str().map(str::trim) {
            None | Some("") => None,
            Some("feature") => Some(StoryType::Feature),
            Some("bug") => Some(StoryType::Bug),
            Some("chore") => Some(StoryType::Chore),
            Some(_) => return Err(error("input", "story_type is feature, bug or chore")),
        };
        let estimate = match &input["estimate"] {
            Json::Null => None,
            Json::String(s) if s.trim().is_empty() => Some(None),
            v => Some(Some(
                v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                    .and_then(|n| i32::try_from(n).ok())
                    .ok_or_else(|| error("input", "estimate is a whole number of points"))?,
            )),
        };
        let deadline = match &input["deadline"] {
            Json::Null => None,
            Json::String(s) if s.trim().is_empty() => Some(None),
            Json::String(s) => {
                let format = time::macros::format_description!("[year]-[month]-[day]");
                Some(Some(Date::parse(s.trim(), &format).map_err(|_| {
                    error("input", "deadline is a date, YYYY-MM-DD")
                })?))
            }
            _ => return Err(error("input", "deadline is a date, YYYY-MM-DD")),
        };
        let title = text("title")?;
        let description = text("description")?;
        let owner_ids = ids(input, "owner_ids")?;
        let label_ids = ids(input, "label_ids")?;
        let epic_id = clearable_id(input, "epic_id")?;
        let iteration_id = clearable_id(input, "iteration_id")?;
        let billable = flag(input, "billable")?;
        let archived = flag(input, "archived")?;
        let (mut tx, before) = self.story_tx(org_id, input).await?;
        let change = StoryInput {
            story_type: Some(story_type.unwrap_or(before.story_type)),
            title: title.unwrap_or_else(|| before.title.clone()),
            description: description.unwrap_or_else(|| before.description.clone()),
            state_id: Some(before.state_id),
            epic_id: epic_id.or(before.epic_id),
            iteration_id: iteration_id.or(before.iteration_id),
            owner_ids: owner_ids.unwrap_or_else(|| before.owner_ids.clone()),
            label_ids: label_ids.unwrap_or_else(|| before.label_ids.clone()),
            requester_user_id: before.requester_user_id,
            estimate: estimate.unwrap_or(before.estimate),
            deadline: deadline.unwrap_or(before.deadline),
            billable: Some(billable.unwrap_or(before.billable)),
            archived: Some(archived.unwrap_or(before.archived)),
            version: Some(before.version),
        };
        let ctx = RequestContext::system(Via::Workflow);
        let updated = stories::update(&mut tx, &ctx, before.id, &change)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(updated))
    }

    /// `core.story.create`: a story at the run's organization (or `org_id`
    /// below it). Output: the story.
    pub(crate) async fn story_create(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let target = id(input, "org_id")?.unwrap_or(org_id);
        let subtree = self.subtree(org_id).await?;
        if !subtree.contains(&target) {
            return Err(error(
                "input",
                "org_id must be the run's organization or one below it",
            ));
        }
        if !self.module_on(huxley_dev::MODULE, target).await? {
            return Err(error("module_disabled", "Development is turned off"));
        }
        let wanted: StoryInput = parse(given(
            input,
            &[
                "story_type",
                "title",
                "description",
                "state_id",
                "epic_id",
                "iteration_id",
                "owner_ids",
                "label_ids",
                "estimate",
                "deadline",
                "billable",
            ],
        ))?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let story = stories::create(&mut tx, &ctx, target, &wanted)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(story))
    }

    /// `core.story.get`: a story by `story_id` or `number` (`42` or
    /// `DEV-42`), at the run's organization or below.
    pub(crate) async fn story_get(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let mut input = input.clone();
        if input["story_id"].is_null() {
            let number = match &input["number"] {
                Json::Number(n) => n.as_i64(),
                Json::String(s) => stories::number_of(s),
                _ => None,
            }
            .ok_or_else(|| error("input", "story_id or number is required"))?;
            let subtree = self.subtree(org_id).await?;
            let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
                .await
                .map_err(internal)?;
            let found = stories::by_number(&mut tx, number).await.map_err(map)?;
            tx.commit().await.map_err(internal)?;
            let found = found.ok_or_else(|| error("not_found", "there's no such story here"))?;
            input["story_id"] = json!(found);
        }
        let (tx, story) = self.story_tx(org_id, &input).await?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(story))
    }

    /// `core.story.find`: stories at the run's organization or below, by
    /// `search` (title words or a number), `org_id`, `state_id`,
    /// `epic_id`, `iteration_id`, `owner_id`, `label_id`, `story_type` and
    /// `archived`; at most `limit` (default 100, at most 500). Output: `{
    /// stories }`.
    pub(crate) async fn story_find(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        if !self.module_on(huxley_dev::MODULE, org_id).await? {
            return Err(error("module_disabled", "Development is turned off"));
        }
        let mut filter: StoryFilter = parse(given(
            input,
            &[
                "search",
                "org_id",
                "state_id",
                "epic_id",
                "iteration_id",
                "owner_id",
                "label_id",
                "story_type",
                "archived",
                "limit",
            ],
        ))?;
        filter.limit = Some(filter.limit.unwrap_or(100).clamp(1, 500));
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let found = stories::list(&mut tx, &filter).await.map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "stories": found }))
    }

    /// `core.story.comment`: a comment (`body`, markdown) on a story, as
    /// the workflow; `mentions` (user ids) are told. Output: the comment.
    pub(crate) async fn story_comment(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let wanted: CommentInput = parse(given(input, &["body", "parent_id", "mentions"]))?;
        let (mut tx, story) = self.story_tx(org_id, input).await?;
        let ctx = RequestContext::system(Via::Workflow);
        let comment = collab::comment(&mut tx, &ctx, story.id, &wanted)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(comment))
    }
}
