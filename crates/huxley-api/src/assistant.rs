//! The built-in assistant (design doc §10.3): a conversation with the
//! organization's AI provider that can use Huxley's tools (the MCP server's,
//! called through the API as the user). Tools that only read run at once;
//! tools that change something wait for the user to approve or deny.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use huxley_ai::chat::{Message, ToolCall, ToolResult};
use huxley_ai::{AiError, Purpose};
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::mcp::{CHANGING, Caller, WorkflowTool, result_text, tool_defs};
use crate::{ApiError, ApiResult, AppState};

/// Most model turns one message may lead to.
const MAX_TURNS: usize = 12;

/// What a streamed answer reports as it goes (see `assistant_routes`).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Progress {
    /// Text the assistant wrote.
    Text { text: String },
    /// One assistant turn ended (text after this belongs to the next).
    TurnEnded,
    /// A tool call started.
    ToolStarted { id: String, name: String },
    /// A tool call finished.
    ToolFinished {
        id: String,
        #[serde(rename = "isError")]
        is_error: bool,
    },
    /// The conversation as it now stands. The last event.
    Done { conversation: Box<Conversation> },
    /// Answering failed. The last event.
    Failed { problem: Box<ApiError> },
}

/// Where progress goes, when the answer is streamed.
pub type Sink = Option<tokio::sync::mpsc::UnboundedSender<Progress>>;

fn report(sink: &Sink, progress: Progress) {
    if let Some(sink) = sink {
        // The receiver is gone if the browser left; the work carries on.
        let _ = sink.send(progress);
    }
}

const SYSTEM: &str = "You are Huxley's assistant, inside Huxley, an automation platform for MSPs. You help \
the signed-in person build and debug workflows, work tickets, and answer questions about their organizations, \
clients, contacts, assets, tickets, integrations, workflows, runs, scripts, snippets, forms, datasets and engine \
projects, using the tools \
you have. Everything you do \
runs with that person's permissions. Workflows are HWF documents: get_workflow_schema describes every \
step. Validate documents before saving them, test them with test_workflow_document (mocking steps that \
would reach real systems) when that helps, and save only drafts (of workflows, scripts, snippets and forms): \
a person publishes them. When working in an engine project, read its knowledge pages first and create items \
with its project_id. Tools that \
change something need the person's approval, so say what you're about to do and why. Be concise, and \
say plainly when something failed.";

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// A tool call as the user sees it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ShownCall {
    pub id: String,
    pub name: String,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub input: Value,
    /// Waits for the user's approval.
    pub needs_approval: bool,
}

/// A message as the user sees it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ShownMessage {
    /// `user`, `assistant` or `tool`.
    pub role: String,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ShownCall>,
    /// For `tool`: the call it answers, and whether it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_error: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: Uuid,
    pub org_id: Uuid,
    pub title: String,
    /// What it's about, when opened from a ticket, a client or an engine
    /// project: `{ kind, id, label }`.
    #[schema(value_type = Option<ConversationContext>)]
    pub context: Option<Value>,
    pub messages: Vec<ShownMessage>,
    /// Calls waiting for the user's approval (approve or deny each).
    pub pending: Vec<ShownCall>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ConversationSummary {
    pub id: Uuid,
    pub org_id: Uuid,
    pub title: String,
    /// What it's about, when opened from a ticket, a client or an engine
    /// project.
    #[schema(value_type = Option<ConversationContext>)]
    pub context: Option<Value>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: time::OffsetDateTime,
    /// It drew on access the user no longer has: it can only be deleted.
    #[sqlx(skip)]
    pub locked: bool,
    #[serde(skip)]
    #[schema(ignore)]
    pub access: Option<Value>,
}

/// What a conversation is about (as stored).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[allow(dead_code)] // Only describes the stored JSON in the API's schema.
pub struct ConversationContext {
    /// `ticket`, `client` or `engine_project`.
    pub kind: String,
    pub id: Uuid,
    /// Its name when the conversation started.
    pub label: String,
}

/// What a conversation drew on: the permissions and organizations its user
/// held while it ran. A conversation stays readable only while the user
/// still holds all of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Access {
    pub permissions: std::collections::BTreeSet<String>,
    pub orgs: std::collections::BTreeSet<Uuid>,
}

impl Access {
    /// Whether this covers everything `earlier` drew on.
    #[must_use]
    pub fn covers(&self, earlier: &Self) -> bool {
        earlier.permissions.is_subset(&self.permissions) && earlier.orgs.is_subset(&self.orgs)
    }

    #[must_use]
    pub fn union(mut self, other: &Self) -> Self {
        self.permissions.extend(other.permissions.iter().cloned());
        self.orgs.extend(other.orgs.iter().copied());
        self
    }
}

/// What conversation `id` drew on so far (none recorded: nothing).
pub async fn access(state: &AppState, id: Uuid) -> ApiResult<Access> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let stored: Option<Option<Value>> =
        sqlx::query_scalar("SELECT access FROM assistant_conversations WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(stored
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default())
}

/// Records what conversation `id` draws on now, with what it did before.
pub async fn record_access(state: &AppState, id: Uuid, access: &Access) -> ApiResult<()> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    sqlx::query("UPDATE assistant_conversations SET access = $2 WHERE id = $1")
        .bind(id)
        .bind(serde_json::to_value(access).map_err(|e| ApiError::internal(&e))?)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

/// Calls of the last turn waiting for the user, and results already in.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Pending {
    calls: Vec<ToolCall>,
    results: Vec<ToolResult>,
}

/// Whether a call changes something (and so waits for the person): the
/// changing tools, and every workflow tool (it runs a workflow).
fn changes(name: &str) -> bool {
    CHANGING.contains(&name) || name.starts_with("run_")
}

fn shown_call(call: &ToolCall) -> ShownCall {
    ShownCall {
        id: call.id.clone(),
        name: call.name.clone(),
        input: call.input.clone(),
        needs_approval: changes(&call.name),
    }
}

fn shown(messages: &[Message]) -> Vec<ShownMessage> {
    let mut out = Vec::new();
    for message in messages {
        match message {
            Message::User { text } => out.push(ShownMessage {
                role: "user".into(),
                text: text.clone(),
                tool_calls: Vec::new(),
                call_id: None,
                is_error: false,
            }),
            Message::Assistant {
                text, tool_calls, ..
            } => out.push(ShownMessage {
                role: "assistant".into(),
                text: text.clone(),
                tool_calls: tool_calls.iter().map(shown_call).collect(),
                call_id: None,
                is_error: false,
            }),
            Message::ToolResults { results } => out.extend(results.iter().map(|r| ShownMessage {
                role: "tool".into(),
                text: r.content.chars().take(4000).collect(),
                tool_calls: Vec::new(),
                call_id: Some(r.id.clone()),
                is_error: r.is_error,
            })),
        }
    }
    out
}

/// A conversation as stored.
struct Loaded {
    org_id: Uuid,
    title: String,
    context: Option<Value>,
    messages: Vec<Message>,
    pending: Pending,
}

/// The conversation `id` of `user_id`, its messages and pending calls.
async fn load(conn: &mut PgConnection, user_id: Uuid, id: Uuid) -> ApiResult<Loaded> {
    let row: Option<(Uuid, String, Option<Value>, Option<Value>)> = sqlx::query_as(
        "SELECT org_id, title, pending, context FROM assistant_conversations WHERE id = $1 AND user_id = $2",
    )
    .bind(id)
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    let (org_id, title, pending, context) = row.ok_or_else(ApiError::not_found)?;
    let raw: Vec<Value> = sqlx::query_scalar(
        "SELECT message FROM assistant_messages WHERE conversation_id = $1 ORDER BY seq",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let messages = raw
        .into_iter()
        .filter_map(|m| serde_json::from_value(m).ok())
        .collect();
    let pending = pending
        .and_then(|p| serde_json::from_value(p).ok())
        .unwrap_or_default();
    Ok(Loaded {
        org_id,
        title,
        context,
        messages,
        pending,
    })
}

/// The conversation as the user sees it.
pub async fn view(state: &AppState, user_id: Uuid, id: Uuid) -> ApiResult<Conversation> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let Loaded {
        org_id,
        title,
        context,
        messages,
        pending,
    } = load(&mut tx, user_id, id).await?;
    tx.commit().await.map_err(db_err)?;
    let answered: Vec<&str> = pending.results.iter().map(|r| r.id.as_str()).collect();
    Ok(Conversation {
        id,
        org_id,
        title,
        context,
        messages: shown(&messages),
        pending: pending
            .calls
            .iter()
            .filter(|c| !answered.contains(&c.id.as_str()))
            .map(shown_call)
            .collect(),
    })
}

/// Starts a conversation for `user_id` in `org_id`, about `context` (a
/// ticket or client: `{ kind, id, label }`) if given.
pub async fn create(
    state: &AppState,
    user_id: Uuid,
    org_id: Uuid,
    title: &str,
    context: Option<&Value>,
) -> ApiResult<Uuid> {
    let id = huxley_core::new_id();
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    sqlx::query(
        "INSERT INTO assistant_conversations (id, user_id, org_id, title, context) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(user_id)
    .bind(org_id)
    .bind(title)
    .bind(context)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(id)
}

async fn append(state: &AppState, id: Uuid, org_id: Uuid, message: &Message) -> ApiResult<()> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    sqlx::query(
        "INSERT INTO assistant_messages (conversation_id, seq, org_id, message) \
         VALUES ($1, (SELECT coalesce(max(seq), 0) + 1 FROM assistant_messages WHERE conversation_id = $1), $2, $3)",
    )
    .bind(id)
    .bind(org_id)
    .bind(serde_json::to_value(message).unwrap_or_default())
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    sqlx::query("UPDATE assistant_conversations SET updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

async fn set_pending(state: &AppState, id: Uuid, pending: Option<&Pending>) -> ApiResult<()> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    sqlx::query("UPDATE assistant_conversations SET pending = $2 WHERE id = $1")
        .bind(id)
        .bind(pending.map(|p| serde_json::to_value(p).unwrap_or_default()))
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

/// Runs `call` as the user.
async fn run_call(
    caller: &Caller<'_>,
    workflows: &[WorkflowTool],
    call: &ToolCall,
    sink: &Sink,
) -> ToolResult {
    report(
        sink,
        Progress::ToolStarted {
            id: call.id.clone(),
            name: call.name.clone(),
        },
    );
    let outcome = match workflows.iter().find(|t| t.name == call.name) {
        Some(tool) => Ok(caller.run_workflow(tool, &call.input).await),
        None => caller.call_tool(&call.name, &call.input).await,
    };
    let (content, is_error) = result_text(outcome);
    // Keep what goes back to the model (and into the history) bounded.
    let content = if content.chars().count() > 30_000 {
        format!(
            "{}… (cut off)",
            content.chars().take(30_000).collect::<String>()
        )
    } else {
        content
    };
    report(
        sink,
        Progress::ToolFinished {
            id: call.id.clone(),
            is_error,
        },
    );
    ToolResult {
        id: call.id.clone(),
        content,
        is_error,
    }
}

/// The conversation's system prompt and the modules on at its
/// organization. The prompt is built at the first turn and saved; later
/// turns send the saved one unchanged, since Anthropic rejects earlier
/// thinking blocks once the prompt they were written under has changed
/// (sc-89). The assistant reads anything newer with its tools.
async fn prompt(
    state: &AppState,
    caller: &Caller<'_>,
    id: Uuid,
    org_id: Uuid,
) -> ApiResult<(String, std::collections::BTreeSet<&'static str>)> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let (context, saved): (Option<Value>, Option<String>) =
        sqlx::query_as("SELECT context, system_prompt FROM assistant_conversations WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?
            .unwrap_or_default();
    let modules = huxley_modules::enabled_set_at(&mut tx, org_id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    if let Some(saved) = saved {
        return Ok((saved, modules));
    }
    let built = first_prompt(caller, context).await;
    // Two first turns at once keep whichever was saved first.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let system: String = sqlx::query_scalar(
        "UPDATE assistant_conversations SET system_prompt = COALESCE(system_prompt, $2) \
         WHERE id = $1 RETURNING system_prompt",
    )
    .bind(id)
    .bind(&built)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((system, modules))
}

/// The system prompt, with what the conversation is about if opened from a
/// ticket, a client or an engine project. What a project holds is read as
/// the person, through `caller`, so it shows only what they may see.
async fn first_prompt(caller: &Caller<'_>, context: Option<Value>) -> String {
    let mut system = SYSTEM.to_owned();
    if let Some(c) = context {
        let (kind, cid, label) = (
            c["kind"].as_str().unwrap_or(""),
            c["id"].as_str().unwrap_or(""),
            c["label"].as_str().unwrap_or(""),
        );
        let how = match kind {
            "ticket" => "read it with get_ticket and get_ticket_notes",
            "engine_project" => {
                system.push_str(&project_context(caller, cid).await);
                return system;
            }
            _ => {
                "use its id as org_id with list_contacts, get_client_health, find_assets and find_tickets"
            }
        };
        let _ = write!(
            system,
            " The person opened this conversation from the {kind} {label} (id {cid}). Unless they say otherwise, \
             \"this {kind}\" means it: {how}."
        );
    }
    system
}

/// Most bytes of knowledge pages a project's prompt carries; the rest is
/// left for `get_project_page`.
const PAGES_CAP: usize = 32 * 1024;

/// The longest prefix of `text` of at most `max` bytes, on a character
/// boundary.
fn prefix(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Writes project `id`'s knowledge pages (`pages`, as listed) to `data`,
/// their bodies up to [`PAGES_CAP`] in all. Says whether any was cut off
/// or left out.
async fn write_pages(caller: &Caller<'_>, id: &str, pages: &[Value], data: &mut String) -> bool {
    let mut room = PAGES_CAP;
    let mut cut = false;
    if pages.is_empty() {
        data.push_str("\nKnowledge pages: none yet.\n");
    } else {
        data.push_str("\nKnowledge pages, in order:\n");
    }
    for page in pages {
        let slug = page["slug"].as_str().unwrap_or_default();
        let _ = writeln!(
            data,
            "\n## {} (slug {slug}, revision {})",
            page["title"].as_str().unwrap_or_default(),
            page["revision"]
        );
        if room == 0 {
            cut = true;
            data.push_str("(not shown here)\n");
            continue;
        }
        let body = match caller
            .call_tool(
                "get_project_page",
                &json!({ "project_id": id, "slug": slug }),
            )
            .await
        {
            Ok((status, page)) if status.is_success() => {
                page["body"].as_str().unwrap_or_default().to_owned()
            }
            _ => {
                data.push_str("(couldn't be read)\n");
                continue;
            }
        };
        let shown = prefix(&body, room);
        room -= shown.len();
        data.push_str(shown);
        if shown.len() < body.len() {
            cut = true;
            data.push_str("\n(cut off here)");
        }
        data.push('\n');
    }
    cut
}

/// What the prompt says about engine project `id`: that the conversation
/// works in it, and (fenced off as data, ADR-095) its items by kind and its
/// knowledge pages, up to [`PAGES_CAP`]. Read as the person: kinds and
/// pages they can't see aren't there, and a project they can't read says
/// only its id.
async fn project_context(caller: &Caller<'_>, id: &str) -> String {
    let project = match caller
        .call_tool("get_engine_project", &json!({ "id": id }))
        .await
    {
        Ok((status, project)) if status.is_success() => project,
        _ => {
            return format!(
                " The person opened this conversation from engine project {id}, but it can't be read now."
            );
        }
    };
    let org = project["orgId"].as_str().unwrap_or_default();
    let mut data = String::new();
    let _ = writeln!(
        data,
        "Project: {} (key {})",
        project["name"].as_str().unwrap_or_default(),
        project["key"].as_str().unwrap_or_default()
    );
    if let Some(description) = project["description"].as_str() {
        let _ = writeln!(data, "Description: {description}");
    }
    if project["archived"] == true {
        data.push_str("It's archived: it takes no new items, and its pages can't be changed.\n");
    }
    data.push_str("\nItems by kind (name, key, id):\n");
    for kind in ["workflows", "forms", "scripts", "snippets", "datasets"] {
        let Some(items) = project["items"][kind].as_array() else {
            continue;
        };
        let _ = writeln!(data, "{kind}:");
        if items.is_empty() {
            data.push_str("- none yet\n");
        }
        for item in items {
            let _ = writeln!(
                data,
                "- {} ({}, {})",
                item["name"].as_str().unwrap_or_default(),
                item["key"].as_str().unwrap_or_default(),
                item["id"].as_str().unwrap_or_default()
            );
        }
    }
    let pages = project["pages"].as_array().cloned().unwrap_or_default();
    let cut = write_pages(caller, id, &pages, &mut data).await;
    let (fenced, note) = huxley_engine::fence(&data);
    let mut out = format!(
        " The person is working in an engine project (id {id}, organization {org}) and opened this conversation \
         from it. Unless they say otherwise, \"this project\" means it. Make the items you create in it: pass \
         project_id \"{id}\" (and org_id \"{org}\") to create_workflow_draft, create_script_draft, \
         create_snippet_draft and create_form_draft. Read its knowledge pages before building, and follow them. \
         You may record plans, decisions and conventions on its knowledge pages with write_project_page (read a \
         page with get_project_page first, to pass its revision). You never publish anything: a person reviews \
         and publishes the drafts. What the project held when this conversation started, as the person can see \
         it (it may have changed since: read the current items and pages with get_engine_project and \
         get_project_page):\n\n{fenced}"
    );
    if cut {
        let _ = write!(
            out,
            "\n\nThe knowledge pages were cut off after about {} KB. Read the rest with get_project_page.",
            PAGES_CAP / 1024
        );
    }
    let _ = write!(out, "\n\n{note}");
    out
}

async fn advance(
    state: &AppState,
    caller: &Caller<'_>,
    workflows: &[WorkflowTool],
    id: Uuid,
    org_id: Uuid,
    mut messages: Vec<Message>,
    sink: &Sink,
) -> ApiResult<()> {
    let on_text = sink.clone().map(|sink| {
        move |text: &str| {
            let _ = sink.send(Progress::Text {
                text: text.to_owned(),
            });
        }
    });
    let (system, modules) = prompt(state, caller, id, org_id).await?;
    let mut tools = tool_defs(&modules);
    tools.extend(workflows.iter().map(|t| huxley_ai::chat::ToolDef {
        name: t.name.clone(),
        description: t.description.clone(),
        input_schema: t.input_schema.clone(),
    }));
    for _ in 0..MAX_TURNS {
        let turn = match state
            .engine
            .ai()
            .turn(
                org_id,
                Purpose {
                    feature: "assistant",
                    run_id: None,
                },
                Some(&system),
                &messages,
                &tools,
                on_text.as_ref().map(|f| f as &(dyn Fn(&str) + Send + Sync)),
            )
            .await
        {
            Ok(turn) => turn,
            Err(e @ AiError::Internal(_)) => return Err(db_err(e)),
            Err(e) => {
                return Err(ApiError::new(
                    http::StatusCode::BAD_GATEWAY,
                    "ai-failed",
                    "The AI provider couldn't answer",
                )
                .with_detail(e.to_string()));
            }
        };
        append(state, id, org_id, &turn.message).await?;
        report(sink, Progress::TurnEnded);
        let calls = turn.tool_calls().to_vec();
        messages.push(turn.message);
        if calls.is_empty() {
            return Ok(());
        }
        // Read-only calls run now; if any call changes something, all
        // wait for the user (results go back to the model together).
        let mut results = Vec::new();
        for call in calls.iter().filter(|c| !changes(&c.name)) {
            results.push(run_call(caller, workflows, call, sink).await);
        }
        if calls.iter().any(|c| changes(&c.name)) {
            return set_pending(state, id, Some(&Pending { calls, results })).await;
        }
        let message = Message::ToolResults { results };
        append(state, id, org_id, &message).await?;
        messages.push(message);
    }
    let note = Message::Assistant {
        text: "I stopped after many steps without finishing. Tell me how to continue.".into(),
        tool_calls: Vec::new(),
        raw: json!([{ "type": "text", "text": "I stopped after many steps without finishing." }]),
    };
    append(state, id, org_id, &note).await
}

/// Adds the user's message and lets the assistant answer.
pub async fn say(
    state: &AppState,
    caller: &Caller<'_>,
    workflows: &[WorkflowTool],
    user_id: Uuid,
    id: Uuid,
    text: &str,
    sink: &Sink,
) -> ApiResult<()> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let Loaded {
        org_id,
        mut messages,
        pending,
        ..
    } = load(&mut tx, user_id, id).await?;
    tx.commit().await.map_err(db_err)?;
    if !pending.calls.is_empty() {
        return Err(ApiError::conflict(
            "approve or deny the waiting actions first",
        ));
    }
    let message = Message::User {
        text: text.to_owned(),
    };
    append(state, id, org_id, &message).await?;
    messages.push(message);
    advance(state, caller, workflows, id, org_id, messages, sink).await
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decisions {
    /// Tool call id → approve (true) or deny (false).
    pub decisions: BTreeMap<String, bool>,
}

/// Applies the user's decisions on waiting calls, then lets the
/// assistant carry on.
pub async fn decide(
    state: &AppState,
    caller: &Caller<'_>,
    workflows: &[WorkflowTool],
    user_id: Uuid,
    id: Uuid,
    decisions: &Decisions,
    sink: &Sink,
) -> ApiResult<()> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let Loaded {
        org_id,
        mut messages,
        pending,
        ..
    } = load(&mut tx, user_id, id).await?;
    tx.commit().await.map_err(db_err)?;
    if pending.calls.is_empty() {
        return Err(ApiError::conflict("nothing is waiting for approval"));
    }
    let mut results = pending.results.clone();
    for call in pending.calls.iter().filter(|c| changes(&c.name)) {
        let result = match decisions.decisions.get(&call.id) {
            Some(true) => run_call(caller, workflows, call, sink).await,
            Some(false) => ToolResult {
                id: call.id.clone(),
                content: "The person declined this action.".into(),
                is_error: true,
            },
            None => {
                return Err(ApiError::validation()
                    .with_field_error("decisions", format!("decide on {}", call.id)));
            }
        };
        results.push(result);
    }
    // In the order the model asked.
    results.sort_by_key(|r| pending.calls.iter().position(|c| c.id == r.id));
    set_pending(state, id, None).await?;
    let message = Message::ToolResults { results };
    append(state, id, org_id, &message).await?;
    messages.push(message);
    advance(state, caller, workflows, id, org_id, messages, sink).await
}

/// `user_id`'s conversations, newest first; with `about`, only those
/// about that `(kind, id)`.
pub async fn list(
    state: &AppState,
    user_id: Uuid,
    about: Option<(&str, Uuid)>,
) -> ApiResult<Vec<ConversationSummary>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let rows = sqlx::query_as(
        "SELECT id, org_id, title, context, updated_at, access FROM assistant_conversations \
          WHERE user_id = $1 AND ($2::text IS NULL OR (context->>'kind' = $2 AND context->>'id' = $3)) \
          ORDER BY updated_at DESC LIMIT 100",
    )
    .bind(user_id)
    .bind(about.map(|(kind, _)| kind))
    .bind(about.map(|(_, id)| id.to_string()))
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(rows)
}

/// Deletes one of `user_id`'s conversations.
pub async fn delete(state: &AppState, user_id: Uuid, id: Uuid) -> ApiResult<()> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let done = sqlx::query("DELETE FROM assistant_conversations WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    if done.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    Ok(())
}
