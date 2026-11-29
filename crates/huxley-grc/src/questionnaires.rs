//! Questionnaires (ADR-103): cyber-insurance applications and security
//! questionnaires an organization answers, pre-filled from its program.
//!
//! Questions come from a CSV (or are typed). **Suggest answers** matches
//! each question to controls (by the words they share, unless controls are
//! linked already) and drafts an answer from how those controls stand in
//! the program, citing their current evidence. Someone then confirms or
//! rewrites each answer; nothing is answered on its own.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::programs::{ImplStatus, date};
use crate::{GrcError, GrcResult, required, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = QuestionnaireStatus)]
pub enum Status {
    Draft,
    Submitted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = QuestionStatus)]
pub enum ItemStatus {
    Unanswered,
    Suggested,
    Answered,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Questionnaire {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub program_id: Option<Uuid>,
    pub program_name: Option<String>,
    pub name: String,
    pub requester: Option<String>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
    pub status: Status,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    pub questions: i64,
    pub answered: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = QuestionControl)]
pub struct ControlRef {
    pub id: Uuid,
    #[serde(rename = "ref")]
    pub reference: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub id: Uuid,
    pub position: i32,
    pub section: Option<String>,
    pub question: String,
    pub answer: Option<String>,
    pub suggested: Option<String>,
    pub status: ItemStatus,
    #[sqlx(json)]
    pub controls: Vec<ControlRef>,
    pub answered_by_name: Option<String>,
}

const SELECT: &str = "SELECT q.id, q.org_id, o.name AS org_name, q.program_id, p.name AS program_name, q.name, \
        q.requester, q.due_on, q.status, q.submitted_at, \
        (SELECT count(*) FROM grc_questionnaire_items i WHERE i.questionnaire_id = q.id) AS questions, \
        (SELECT count(*) FROM grc_questionnaire_items i WHERE i.questionnaire_id = q.id AND i.status = 'answered') AS answered \
     FROM grc_questionnaires q JOIN organizations o ON o.id = q.org_id LEFT JOIN grc_programs p ON p.id = q.program_id";

pub async fn list(conn: &mut PgConnection, org: Option<Uuid>) -> GrcResult<Vec<Questionnaire>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE ($1::uuid IS NULL OR q.org_id = $1) ORDER BY q.created_at DESC LIMIT 500"
    )))
    .bind(org)
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> GrcResult<Questionnaire> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE q.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(GrcError::NotFound)
}

pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> GrcResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM grc_questionnaires WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

pub async fn questions(conn: &mut PgConnection, id: Uuid) -> GrcResult<Vec<Question>> {
    Ok(sqlx::query_as(
        "SELECT i.id, i.position, i.section, i.question, i.answer, i.suggested, i.status, \
            coalesce((SELECT jsonb_agg(jsonb_build_object('id', c.id, 'ref', c.ref, 'name', c.name) ORDER BY lower(c.ref)) \
                FROM grc_controls c WHERE c.id = ANY(i.control_ids)), '[]') AS controls, \
            u.display_name AS answered_by_name \
         FROM grc_questionnaire_items i LEFT JOIN users u ON u.id = i.answered_by \
         WHERE i.questionnaire_id = $1 ORDER BY i.position",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuestionInput {
    #[serde(default)]
    pub section: Option<String>,
    pub question: String,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuestionnaireInput {
    pub org_id: Uuid,
    #[serde(default)]
    pub program_id: Option<Uuid>,
    pub name: String,
    #[serde(default)]
    pub requester: Option<String>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
    /// The questions; or give `csv`.
    #[serde(default)]
    pub questions: Vec<QuestionInput>,
    /// CSV with a `question` column and optionally `section`.
    #[serde(default)]
    pub csv: Option<String>,
}

fn from_csv(text: &str) -> GrcResult<Vec<QuestionInput>> {
    let mut rows = crate::csv::rows(text)?.into_iter();
    let header: Vec<String> = rows
        .next()
        .ok_or_else(|| GrcError::invalid("csv", "the file is empty"))?
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();
    let q = header
        .iter()
        .position(|h| h == "question")
        .ok_or_else(|| GrcError::invalid("csv", "the first row needs a question column"))?;
    let s = header.iter().position(|h| h == "section");
    Ok(rows
        .filter_map(|r| {
            let question = r
                .get(q)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())?;
            Some(QuestionInput {
                section: s
                    .and_then(|s| r.get(s))
                    .map(|v| v.trim().to_owned())
                    .filter(|v| !v.is_empty()),
                question,
            })
        })
        .collect())
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &QuestionnaireInput,
) -> GrcResult<Questionnaire> {
    let name = required("name", &input.name, 200)?;
    let requester = text("requester", input.requester.as_deref(), 200)?;
    let mut items = input.questions.clone();
    if let Some(csv) = input.csv.as_deref() {
        items.extend(from_csv(csv)?);
    }
    if items.is_empty() || items.len() > 1_000 {
        return Err(GrcError::invalid("questions", "1 to 1,000 questions"));
    }
    if let Some(p) = input.program_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM grc_programs WHERE id = $1 AND org_id = $2)",
        )
        .bind(p)
        .bind(input.org_id)
        .fetch_one(&mut *conn)
        .await?;
        if !ok {
            return Err(GrcError::invalid(
                "programId",
                "a program of the same organization",
            ));
        }
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_questionnaires (id, org_id, program_id, name, requester, due_on, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(input.program_id)
    .bind(&name)
    .bind(&requester)
    .bind(input.due_on)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    for (i, item) in items.iter().enumerate() {
        let question = required("questions", &item.question, 4_000)?;
        let section = text("questions", item.section.as_deref(), 200)?;
        sqlx::query(
            "INSERT INTO grc_questionnaire_items (id, questionnaire_id, org_id, position, section, question) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(huxley_core::new_id())
        .bind(id)
        .bind(input.org_id)
        .bind(i32::try_from(i).unwrap_or(i32::MAX))
        .bind(&section)
        .bind(&question)
        .execute(&mut *conn)
        .await?;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_questionnaire.created")
            .org(input.org_id)
            .target("grc_questionnaire", id)
            .details(json!({ "name": name, "questions": items.len() })),
    )
    .await?;
    get(conn, id).await
}

async fn draft(conn: &mut PgConnection, id: Uuid) -> GrcResult<(Uuid, Option<Uuid>)> {
    let row: Option<(Uuid, Option<Uuid>, Status)> = sqlx::query_as(
        "SELECT org_id, program_id, status FROM grc_questionnaires WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let (org, program, status) = row.ok_or(GrcError::NotFound)?;
    if status == Status::Submitted {
        return Err(GrcError::Conflict(
            "this questionnaire has been submitted".into(),
        ));
    }
    Ok((org, program))
}

const STOP: &[&str] = &[
    "the",
    "and",
    "for",
    "are",
    "you",
    "your",
    "with",
    "that",
    "this",
    "have",
    "has",
    "all",
    "any",
    "does",
    "from",
    "not",
    "use",
    "used",
    "who",
    "how",
    "what",
    "when",
    "which",
    "their",
    "they",
    "them",
    "our",
    "into",
    "been",
    "being",
    "each",
    "other",
    "than",
    "then",
    "there",
    "these",
    "those",
    "will",
    "would",
    "can",
    "may",
    "must",
    "should",
    "least",
    "such",
    "per",
    "its",
    "was",
    "were",
    "also",
    "about",
    "applicant",
    "organization",
    "organisation",
    "company",
    "please",
    "describe",
    "provide",
    "yes",
];

/// A text's words that carry meaning, lower-cased.
fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.len() >= 3 && !STOP.contains(&w.as_str()))
        .map(|w| w.trim_end_matches('s').to_owned())
        .filter(|w| w.len() >= 3)
        .collect()
}

/// A control to match: id, ref, name, description, category.
type Candidate = (Uuid, String, String, Option<String>, Option<String>);

/// Controls whose words the question shares, best first (at most 3).
fn matches(question: &str, controls: &[Candidate]) -> Vec<Uuid> {
    let q = words(question);
    let mut scored: Vec<(usize, Uuid)> = controls
        .iter()
        .filter_map(|(id, reference, name, description, category)| {
            let name_words = words(name);
            let mut all = name_words.clone();
            all.extend(words(description.as_deref().unwrap_or_default()));
            all.extend(words(category.as_deref().unwrap_or_default()));
            let shared = q.intersection(&all).count();
            let in_name = q.intersection(&name_words).count();
            let by_ref = question.to_lowercase().contains(&reference.to_lowercase());
            let score = shared + in_name + if by_ref { 5 } else { 0 };
            (by_ref || (in_name >= 1 && shared >= 2) || in_name >= 2).then_some((score, *id))
        })
        .collect();
    scored.sort_by_key(|s| std::cmp::Reverse(s.0));
    scored.into_iter().take(3).map(|(_, id)| id).collect()
}

/// How a control stands in the program, for a suggestion.
#[derive(Debug, sqlx::FromRow)]
struct Standing {
    id: Uuid,
    reference: String,
    name: String,
    status: ImplStatus,
    evidence: Option<String>,
}

fn suggestion(standings: &[Standing], with_program: bool) -> String {
    let mut out = String::new();
    if with_program {
        let done = standings
            .iter()
            .filter(|s| s.status == ImplStatus::Implemented)
            .count();
        let some = standings
            .iter()
            .filter(|s| matches!(s.status, ImplStatus::Implemented | ImplStatus::Partial))
            .count();
        out.push_str(if done == standings.len() {
            "Yes."
        } else if some > 0 {
            "Partly."
        } else {
            "No, not yet."
        });
    }
    for s in standings {
        let _ = write!(out, " {} ({})", s.name, s.reference);
        if with_program {
            let _ = write!(
                out,
                ": {}",
                match s.status {
                    ImplStatus::Implemented => "in place",
                    ImplStatus::Partial => "partly in place",
                    ImplStatus::Planned => "planned",
                    ImplStatus::NotStarted => "not started",
                    ImplStatus::NotApplicable => "not applicable",
                }
            );
            if let Some(e) = &s.evidence {
                let _ = write!(out, "; evidence: {e}");
            }
        }
        out.push('.');
    }
    out.trim().to_owned()
}

/// Suggests answers for every question not yet answered: controls matched
/// (or the ones linked), and how they stand in the program with their
/// current evidence. Returns how many got a suggestion.
pub async fn suggest(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> GrcResult<u64> {
    let (org, program) = draft(&mut *conn, id).await?;
    let controls: Vec<Candidate> = sqlx::query_as(
        "SELECT id, ref, name, description, category FROM grc_controls WHERE active",
    )
    .fetch_all(&mut *conn)
    .await?;
    let items: Vec<(Uuid, String, Vec<Uuid>)> = sqlx::query_as(
        "SELECT id, question, control_ids FROM grc_questionnaire_items \
         WHERE questionnaire_id = $1 AND status <> 'answered' ORDER BY position",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let mut suggested = 0;
    for (item, question, linked) in items {
        let ids = if linked.is_empty() {
            matches(&question, &controls)
        } else {
            linked
        };
        if ids.is_empty() {
            continue;
        }
        let standings: Vec<Standing> = sqlx::query_as(
            "SELECT c.id, c.ref AS reference, c.name, coalesce(i.status, 'not_started') AS status, \
                (SELECT string_agg(e.title, '; ' ORDER BY e.collected_at DESC) FROM ( \
                    SELECT e.title, e.collected_at FROM grc_evidence e WHERE e.program_id = $2 AND e.control_id = c.id \
                      AND e.superseded_by IS NULL AND (e.valid_until IS NULL OR e.valid_until >= current_date) \
                    ORDER BY e.collected_at DESC LIMIT 3) e) AS evidence \
             FROM grc_controls c LEFT JOIN grc_control_implementations i ON i.control_id = c.id AND i.program_id = $2 \
             WHERE c.id = ANY($1) ORDER BY lower(c.ref)",
        )
        .bind(&ids)
        .bind(program)
        .fetch_all(&mut *conn)
        .await?;
        let text = suggestion(&standings, program.is_some());
        let ids: Vec<Uuid> = standings.iter().map(|s| s.id).collect();
        sqlx::query(
            "UPDATE grc_questionnaire_items SET control_ids = $2, suggested = $3, status = 'suggested' WHERE id = $1",
        )
        .bind(item)
        .bind(&ids)
        .bind(&text)
        .execute(&mut *conn)
        .await?;
        suggested += 1;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_questionnaire.suggested")
            .org(org)
            .target("grc_questionnaire", id)
            .details(json!({ "suggested": suggested })),
    )
    .await?;
    Ok(suggested)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnswerInput {
    pub question_id: Uuid,
    /// The answer; `null` with `acceptSuggestion` takes the suggestion.
    #[serde(default)]
    pub answer: Option<String>,
    #[serde(default)]
    pub accept_suggestion: bool,
    /// Replaces the linked controls when given.
    #[serde(default)]
    pub control_ids: Option<Vec<Uuid>>,
}

pub async fn answer(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    items: &[AnswerInput],
) -> GrcResult<Questionnaire> {
    let (org, _) = draft(&mut *conn, id).await?;
    if items.is_empty() || items.len() > 1_000 {
        return Err(GrcError::invalid("answers", "1 to 1,000 answers"));
    }
    for a in items {
        let answer = text("answer", a.answer.as_deref(), 10_000)?;
        let done = sqlx::query(
            "UPDATE grc_questionnaire_items SET \
                answer = CASE WHEN $3 THEN coalesce($2, suggested) ELSE $2 END, \
                control_ids = coalesce($4, control_ids), \
                status = CASE WHEN (CASE WHEN $3 THEN coalesce($2, suggested) ELSE $2 END) IS NULL \
                    THEN (CASE WHEN suggested IS NULL THEN 'unanswered' ELSE 'suggested' END) ELSE 'answered' END, \
                answered_by = $5, answered_at = now() \
             WHERE id = $1 AND questionnaire_id = $6",
        )
        .bind(a.question_id)
        .bind(&answer)
        .bind(a.accept_suggestion)
        .bind(a.control_ids.as_deref())
        .bind(ctx.actor.id())
        .bind(id)
        .execute(&mut *conn)
        .await?;
        if done.rows_affected() == 0 {
            return Err(GrcError::invalid(
                "questionId",
                "a question of this questionnaire",
            ));
        }
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_questionnaire.answered")
            .org(org)
            .target("grc_questionnaire", id)
            .details(json!({ "answers": items.len() })),
    )
    .await?;
    get(conn, id).await
}

/// Marks it submitted: answers are then kept as they are.
pub async fn submit(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> GrcResult<Questionnaire> {
    let (org, _) = draft(&mut *conn, id).await?;
    sqlx::query(
        "UPDATE grc_questionnaires SET status = 'submitted', submitted_at = now() WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_questionnaire.submitted")
            .org(org)
            .target("grc_questionnaire", id),
    )
    .await?;
    get(conn, id).await
}

pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> GrcResult<()> {
    let row: Option<(Uuid, String)> =
        sqlx::query_as("DELETE FROM grc_questionnaires WHERE id = $1 RETURNING org_id, name")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let (org, name) = row.ok_or(GrcError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_questionnaire.deleted")
            .org(org)
            .target("grc_questionnaire", id)
            .details(json!({ "name": name })),
    )
    .await?;
    Ok(())
}

fn csv_field(value: &str) -> String {
    let value = if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{value}")
    } else {
        value.to_owned()
    };
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    }
}

/// The questionnaire with its answers, as CSV.
pub async fn csv(conn: &mut PgConnection, id: Uuid) -> GrcResult<String> {
    let list = questions(conn, id).await?;
    let mut out = String::from("section,question,answer,controls\n");
    for q in list {
        let controls = q
            .controls
            .iter()
            .map(|c| c.reference.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        let _ = writeln!(
            out,
            "{},{},{},{}",
            csv_field(q.section.as_deref().unwrap_or_default()),
            csv_field(&q.question),
            csv_field(q.answer.as_deref().unwrap_or_default()),
            csv_field(&controls)
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(
        name: &str,
        description: &str,
    ) -> (Uuid, String, String, Option<String>, Option<String>) {
        (
            Uuid::now_v7(),
            format!("C-{name}"),
            name.into(),
            Some(description.into()),
            None,
        )
    }

    #[test]
    fn questions_find_the_controls_they_name() {
        let mfa = control(
            "MFA for every user",
            "Multi-factor authentication on email and remote access",
        );
        let backups = control(
            "Immutable backups",
            "Daily backups kept offline or immutable for 30 days",
        );
        let all = [mfa.clone(), backups.clone()];
        assert_eq!(
            matches(
                "Do you enforce multi-factor authentication (MFA) for remote access and email?",
                &all
            ),
            [mfa.0]
        );
        assert_eq!(
            matches("Are backups kept offline or immutable?", &all),
            [backups.0]
        );
        assert_eq!(
            matches("Do you have a written business continuity plan?", &all),
            Vec::<Uuid>::new()
        );
        assert_eq!(
            matches("Is C-Immutable backups tested?", &all).first(),
            Some(&backups.0)
        );
    }

    #[test]
    fn suggestions_say_how_the_controls_stand() {
        let s = |status| Standing {
            id: Uuid::nil(),
            reference: "IAM-1".into(),
            name: "MFA".into(),
            status,
            evidence: Some("MFA report".into()),
        };
        assert_eq!(
            suggestion(&[s(ImplStatus::Implemented)], true),
            "Yes. MFA (IAM-1): in place; evidence: MFA report."
        );
        assert!(suggestion(&[s(ImplStatus::Planned)], true).starts_with("No, not yet."));
        assert_eq!(suggestion(&[s(ImplStatus::Planned)], false), "MFA (IAM-1).");
    }
}
