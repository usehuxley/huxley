//! Working a story together: comments (with replies and `@mentions`, who
//! are notified), a checklist of tasks, and links to other stories (blocks,
//! relates to, duplicates).

use huxley_core::RequestContext;
use huxley_db::audit::AuditRecord;
use huxley_db::outbox::{self, DomainEvent};
use huxley_notify::{Notice, kinds};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::config::audit;
use crate::stories::{self, check_people};
use crate::{DevError, DevResult, invalid};

/// A story's organization, reference and title (in scope).
async fn story_of(conn: &mut PgConnection, id: Uuid) -> DevResult<(Uuid, String, String)> {
    sqlx::query_as("SELECT org_id, 'DEV-' || number, title FROM dev_stories WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(DevError::NotFound)
}

// ---------- comments ----------

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DevComment)]
pub struct Comment {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub author_user_id: Option<Uuid>,
    pub author_name: Option<String>,
    /// Markdown.
    pub body: String,
    /// The body as HTML.
    #[sqlx(skip)]
    pub body_html: String,
    pub mentions: Vec<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub edited_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DevCommentInput)]
pub struct CommentInput {
    /// Markdown, up to 10,000 characters.
    pub body: String,
    /// Reply to this comment.
    #[serde(default)]
    pub parent_id: Option<Uuid>,
    /// People to tell.
    #[serde(default)]
    pub mentions: Vec<Uuid>,
}

/// A story's comments, oldest first (replies after their comment).
pub async fn comments(conn: &mut PgConnection, story: Uuid) -> DevResult<Vec<Comment>> {
    let mut all: Vec<Comment> = sqlx::query_as(
        "SELECT c.id, c.parent_id, c.author_user_id, u.display_name AS author_name, c.body, \
                c.mentions, c.created_at, c.edited_at \
           FROM dev_story_comments c LEFT JOIN users u ON u.id = c.author_user_id \
          WHERE c.story_id = $1 ORDER BY c.created_at, c.id",
    )
    .bind(story)
    .fetch_all(conn)
    .await?;
    for c in &mut all {
        c.body_html = huxley_knowledge::markdown::render(&c.body);
    }
    Ok(all)
}

/// Comments on a story, telling those mentioned (`dev.mentioned`).
pub async fn comment(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    story: Uuid,
    input: &CommentInput,
) -> DevResult<Comment> {
    let (org, reference, title) = story_of(conn, story).await?;
    let body = input.body.trim();
    if body.is_empty() || body.chars().count() > 10_000 {
        return invalid("body", "1 to 10,000 characters");
    }
    if let Some(parent) = input.parent_id {
        let top: Option<Option<Uuid>> = sqlx::query_scalar(
            "SELECT parent_id FROM dev_story_comments WHERE id = $1 AND story_id = $2",
        )
        .bind(parent)
        .bind(story)
        .fetch_optional(&mut *conn)
        .await?;
        match top {
            None => return invalid("parentId", "not a comment on this story"),
            Some(Some(_)) => return invalid("parentId", "reply to the comment, not to a reply"),
            Some(None) => {}
        }
    }
    let mut mentions = input.mentions.clone();
    mentions.sort_unstable();
    mentions.dedup();
    check_people(conn, "mentions", &mentions).await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO dev_story_comments (id, org_id, story_id, parent_id, author_user_id, body, mentions) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(org)
    .bind(story)
    .bind(input.parent_id)
    .bind(ctx.actor.id())
    .bind(body)
    .bind(&mentions)
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE dev_stories SET updated_at = now() WHERE id = $1")
        .bind(story)
        .execute(&mut *conn)
        .await?;
    let link = format!("/dev/stories/{story}#comment-{id}");
    let author: String = match ctx.actor.id() {
        Some(a) => sqlx::query_scalar("SELECT display_name FROM users WHERE id = $1")
            .bind(a)
            .fetch_optional(&mut *conn)
            .await?
            .unwrap_or_else(|| "Someone".into()),
        None => "Someone".into(),
    };
    let notice_title = format!("{author} mentioned you on {reference}");
    for who in mentions.iter().filter(|m| Some(**m) != ctx.actor.id()) {
        huxley_notify::notify(
            conn,
            Notice {
                user_id: *who,
                kind: kinds::DEV_MENTIONED,
                title: &notice_title,
                body: &title,
                link: Some(&link),
            },
        )
        .await
        .map_err(|e| DevError::Sqlx(sqlx::Error::Protocol(e.to_string())))?;
    }
    outbox::emit(
        conn,
        DomainEvent {
            event_type: "story.commented",
            org_id: Some(org),
            subject_type: "dev_story",
            subject_id: story,
            payload: json!({ "reference": reference, "title": title, "commentId": id,
                             "body": body, "mentions": mentions, "actorId": ctx.actor.id() }),
        },
    )
    .await?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.story.commented")
            .org(org)
            .target("dev_story", story)
            .details(json!({ "reference": reference, "comment": id })),
    )
    .await?;
    let all = comments(conn, story).await?;
    all.into_iter()
        .find(|c| c.id == id)
        .ok_or(DevError::NotFound)
}

/// Deletes your own comment (and its replies).
pub async fn delete_comment(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    story: Uuid,
    id: Uuid,
) -> DevResult<()> {
    let author: Option<Option<Uuid>> = sqlx::query_scalar(
        "SELECT author_user_id FROM dev_story_comments WHERE id = $1 AND story_id = $2",
    )
    .bind(id)
    .bind(story)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(author) = author else {
        return Err(DevError::NotFound);
    };
    if author != ctx.actor.id() {
        return Err(DevError::Forbidden(
            "You can only delete your own comments.".into(),
        ));
    }
    sqlx::query("DELETE FROM dev_story_comments WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

// ---------- tasks ----------

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DevTask)]
pub struct Task {
    pub id: Uuid,
    pub text: String,
    pub done: bool,
    pub position: i32,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DevTaskInput)]
pub struct TaskInput {
    pub text: String,
    #[serde(default)]
    pub done: bool,
}

pub async fn tasks(conn: &mut PgConnection, story: Uuid) -> DevResult<Vec<Task>> {
    Ok(sqlx::query_as(
        "SELECT id, text, done, position FROM dev_story_tasks WHERE story_id = $1 \
          ORDER BY position, id",
    )
    .bind(story)
    .fetch_all(conn)
    .await?)
}

fn task_text(input: &TaskInput) -> DevResult<&str> {
    let t = input.text.trim();
    if t.is_empty() || t.chars().count() > 500 {
        return invalid("text", "1 to 500 characters");
    }
    Ok(t)
}

/// Adds a task at the end of the checklist.
pub async fn add_task(conn: &mut PgConnection, story: Uuid, input: &TaskInput) -> DevResult<Task> {
    let (org, ..) = story_of(conn, story).await?;
    let text = task_text(input)?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM dev_story_tasks WHERE story_id = $1")
        .bind(story)
        .fetch_one(&mut *conn)
        .await?;
    if count >= 100 {
        return invalid("text", "a story has up to 100 tasks");
    }
    Ok(sqlx::query_as(
        "INSERT INTO dev_story_tasks (id, org_id, story_id, text, done, position) \
         VALUES ($1, $2, $3, $4, $5, \
                 (SELECT coalesce(max(position), 0) + 1 FROM dev_story_tasks WHERE story_id = $3)) \
         RETURNING id, text, done, position",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(story)
    .bind(text)
    .bind(input.done)
    .fetch_one(conn)
    .await?)
}

/// Changes a task's text or ticks it.
pub async fn update_task(
    conn: &mut PgConnection,
    story: Uuid,
    id: Uuid,
    input: &TaskInput,
) -> DevResult<Task> {
    let text = task_text(input)?;
    sqlx::query_as(
        "UPDATE dev_story_tasks SET text = $3, done = $4 WHERE id = $1 AND story_id = $2 \
         RETURNING id, text, done, position",
    )
    .bind(id)
    .bind(story)
    .bind(text)
    .bind(input.done)
    .fetch_optional(conn)
    .await?
    .ok_or(DevError::NotFound)
}

pub async fn delete_task(conn: &mut PgConnection, story: Uuid, id: Uuid) -> DevResult<()> {
    let gone = sqlx::query("DELETE FROM dev_story_tasks WHERE id = $1 AND story_id = $2")
        .bind(id)
        .bind(story)
        .execute(conn)
        .await?;
    if gone.rows_affected() == 0 {
        return Err(DevError::NotFound);
    }
    Ok(())
}

// ---------- links ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "dev_link_verb", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
#[schema(as = DevLinkVerb)]
pub enum Verb {
    Blocks,
    RelatesTo,
    Duplicates,
}

/// A link as one story sees it.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DevStoryLink)]
pub struct Link {
    pub id: Uuid,
    /// From this story's side: `blocks`, `blocked_by`, `relates_to`,
    /// `duplicates` or `duplicated_by`.
    pub relation: String,
    pub story_id: Uuid,
    pub reference: String,
    pub title: String,
    pub state_name: String,
    pub done: bool,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DevStoryLinkInput)]
pub struct LinkInput {
    pub verb: Verb,
    /// The other story: its id, or its reference (`DEV-12` or `12`).
    pub story: String,
}

/// A story's links to stories the caller can see.
pub async fn links(conn: &mut PgConnection, story: Uuid) -> DevResult<Vec<Link>> {
    Ok(sqlx::query_as(
        "SELECT l.id, \
                CASE WHEN l.subject_id = $1 THEN l.verb::text \
                     WHEN l.verb = 'blocks' THEN 'blocked_by' \
                     WHEN l.verb = 'duplicates' THEN 'duplicated_by' ELSE 'relates_to' END AS relation, \
                o.id AS story_id, 'DEV-' || o.number AS reference, o.title, st.name AS state_name, \
                st.category = 'done' AS done \
           FROM dev_story_links l \
           JOIN dev_stories o ON o.id = CASE WHEN l.subject_id = $1 THEN l.object_id ELSE l.subject_id END \
           JOIN dev_states st ON st.id = o.state_id \
          WHERE l.subject_id = $1 OR l.object_id = $1 \
          ORDER BY relation, o.number",
    )
    .bind(story)
    .fetch_all(conn)
    .await?)
}

/// Links `story` to another (`story <verb> other`).
pub async fn link(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    story: Uuid,
    input: &LinkInput,
) -> DevResult<Vec<Link>> {
    let (org, reference, _) = story_of(conn, story).await?;
    let other = match input.story.trim().parse::<Uuid>() {
        Ok(id) => Some(id),
        Err(_) => match stories::number_of(&input.story) {
            Some(n) => stories::by_number(conn, n).await?,
            None => None,
        },
    };
    let Some(other) = other else {
        return invalid("story", "no such story");
    };
    let (_, other_ref, _) = story_of(conn, other)
        .await
        .map_err(|_| DevError::Invalid("story", "no such story".into()))?;
    if other == story {
        return invalid("story", "a story can't be linked to itself");
    }
    let made = sqlx::query(
        "INSERT INTO dev_story_links (id, org_id, subject_id, verb, object_id, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(story)
    .bind(input.verb)
    .bind(other)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    if made.rows_affected() > 0 {
        audit(
            conn,
            ctx,
            AuditRecord::new("dev.story.linked")
                .org(org)
                .target("dev_story", story)
                .details(json!({ "reference": reference, "verb": input.verb, "other": other_ref })),
        )
        .await?;
    }
    links(conn, story).await
}

/// Removes a link from either story.
pub async fn unlink(conn: &mut PgConnection, story: Uuid, id: Uuid) -> DevResult<()> {
    let gone = sqlx::query(
        "DELETE FROM dev_story_links WHERE id = $1 AND (subject_id = $2 OR object_id = $2)",
    )
    .bind(id)
    .bind(story)
    .execute(conn)
    .await?;
    if gone.rows_affected() == 0 {
        return Err(DevError::NotFound);
    }
    Ok(())
}
