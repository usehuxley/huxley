//! Appointments (design doc §8.2, the dispatch calendar): scheduled work on
//! a ticket, for a person, such as an onsite visit. Nobody is booked twice
//! at once. Each change is noted on the ticket.

use huxley_core::RequestContext;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::tickets::{self, Ticket, record};
use crate::{DeskError, DeskResult, text};
use huxley_db::outbox::{self, DomainEvent};

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Appointment {
    pub id: Uuid,
    pub ticket_id: Uuid,
    pub ticket_reference: String,
    pub ticket_title: String,
    pub org_name: String,
    pub user_id: Uuid,
    pub user_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub starts_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub ends_at: OffsetDateTime,
    pub notes: String,
    pub version: i32,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppointmentInput {
    /// Who does the work.
    pub user_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub starts_at: OffsetDateTime,
    /// After `startsAt`, within 24 hours of it.
    #[serde(with = "time::serde::rfc3339")]
    pub ends_at: OffsetDateTime,
    #[serde(default)]
    pub notes: Option<String>,
    /// The version you read (rescheduling only).
    #[serde(default)]
    pub version: Option<i32>,
}

const SELECT: &str = "SELECT a.id, a.ticket_id, t.number_prefix || '-' || t.number AS ticket_reference, \
    t.title AS ticket_title, o.name AS org_name, a.user_id, u.display_name AS user_name, a.starts_at, \
    a.ends_at, a.notes, a.version \
    FROM sd_appointments a JOIN sd_tickets t ON t.id = a.ticket_id JOIN organizations o ON o.id = a.org_id \
    JOIN users u ON u.id = a.user_id";

pub async fn get(conn: &mut PgConnection, id: Uuid) -> DeskResult<Appointment> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE a.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(DeskError::NotFound)
}

/// A ticket's appointments, in order.
pub async fn for_ticket(conn: &mut PgConnection, ticket: Uuid) -> DeskResult<Vec<Appointment>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE a.ticket_id = $1 ORDER BY a.starts_at"
    )))
    .bind(ticket)
    .fetch_all(conn)
    .await?)
}

/// Appointments overlapping `from`–`to`, of `people` (or everyone), in
/// order. What the transaction's scope can see.
pub async fn between(
    conn: &mut PgConnection,
    from: OffsetDateTime,
    to: OffsetDateTime,
    people: Option<&[Uuid]>,
) -> DeskResult<Vec<Appointment>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE a.starts_at < $2 AND a.ends_at > $1 AND ($3::uuid[] IS NULL OR a.user_id = ANY($3)) \
          ORDER BY a.starts_at, u.display_name"
    )))
    .bind(from)
    .bind(to)
    .bind(people.map(<[Uuid]>::to_vec))
    .fetch_all(conn)
    .await?)
}

struct Checked {
    notes: String,
    person: String,
}

/// Checks a booking: the times, the person, and that they're free. System
/// scope (a clash may be on another client's ticket).
async fn check(
    conn: &mut PgConnection,
    ticket_id: Uuid,
    input: &AppointmentInput,
    except: Option<Uuid>,
) -> DeskResult<Checked> {
    if input.ends_at <= input.starts_at {
        return Err(DeskError::invalid("endsAt", "after the start"));
    }
    if input.ends_at - input.starts_at > time::Duration::hours(24) {
        return Err(DeskError::invalid("endsAt", "within 24 hours of the start"));
    }
    let person: Option<String> = sqlx::query_scalar(
        "SELECT display_name FROM users WHERE id = $1 AND status = 'active' AND kind = 'human'",
    )
    .bind(input.user_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(person) = person else {
        return Err(DeskError::invalid("userId", "there's no such person"));
    };
    // The other booking's ticket isn't named: it may be one the booker
    // can't read (sc-309). Only "this ticket" is safe to say.
    let clash: Option<Uuid> = sqlx::query_scalar(
        "SELECT a.ticket_id FROM sd_appointments a \
          WHERE a.user_id = $1 AND a.starts_at < $3 AND a.ends_at > $2 AND ($4::uuid IS NULL OR a.id <> $4) \
          ORDER BY a.ticket_id = $5 DESC, a.starts_at LIMIT 1",
    )
    .bind(input.user_id)
    .bind(input.starts_at)
    .bind(input.ends_at)
    .bind(except)
    .bind(ticket_id)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(other) = clash {
        return Err(DeskError::invalid(
            "startsAt",
            if other == ticket_id {
                format!("{person} is already booked on this ticket then")
            } else {
                format!("{person} has another ticket appointment then")
            },
        ));
    }
    // A sales meeting takes their time too (sc-278). What it's about isn't
    // said: the deal or lead may be one the booker can't read.
    if huxley_modules::is_active(&mut *conn, "sales").await? {
        let end = crate::capacity::MEETING_END;
        let meeting: Option<i32> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT 1 FROM sales_activities a \
              WHERE a.kind = 'meeting' AND a.owner_id = $1 AND a.starts_at < $3 AND {end} > $2 LIMIT 1"
        )))
        .bind(input.user_id)
        .bind(input.starts_at)
        .bind(input.ends_at)
        .fetch_optional(&mut *conn)
        .await?;
        if meeting.is_some() {
            return Err(DeskError::invalid(
                "startsAt",
                format!("{person} is in a sales meeting then"),
            ));
        }
    }
    Ok(Checked {
        notes: text("notes", input.notes.as_deref(), 2000)?.unwrap_or_default(),
        person,
    })
}

fn when(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// Books someone on a ticket.
pub async fn book(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    ticket: &Ticket,
    input: &AppointmentInput,
) -> DeskResult<Appointment> {
    let c = check(conn, ticket.id, input, None).await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO sd_appointments (id, ticket_id, org_id, user_id, starts_at, ends_at, notes, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(ticket.id)
    .bind(ticket.org_id)
    .bind(input.user_id)
    .bind(input.starts_at)
    .bind(input.ends_at)
    .bind(&c.notes)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    record(
        conn,
        ctx,
        ticket,
        "appointment",
        json!({ "booked": c.person, "from": when(input.starts_at), "to": when(input.ends_at) }),
    )
    .await?;
    let booked = get(conn, id).await?;
    announce(conn, "appointment.booked", &booked, ticket.org_id, None).await?;
    Ok(booked)
}

/// Raises an appointment event (`appointment.booked`, `.moved` or
/// `.cancelled`) at the ticket's organization, for workflows such as
/// writing it to the person's calendar.
async fn announce(
    conn: &mut PgConnection,
    event: &'static str,
    a: &Appointment,
    org: Uuid,
    previous_user: Option<Uuid>,
) -> DeskResult<()> {
    let at = |t: OffsetDateTime| {
        t.format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default()
    };
    outbox::emit(
        conn,
        DomainEvent {
            event_type: event,
            org_id: Some(org),
            subject_type: "appointment",
            subject_id: a.id,
            payload: json!({
                "ticketId": a.ticket_id, "ticketReference": a.ticket_reference, "ticketTitle": a.ticket_title,
                "userId": a.user_id, "startsAt": at(a.starts_at), "endsAt": at(a.ends_at),
                "previousUserId": previous_user,
            }),
        },
    )
    .await?;
    Ok(())
}

/// Moves an appointment (send the `version` you read).
pub async fn reschedule(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &AppointmentInput,
) -> DeskResult<Appointment> {
    let before = get(conn, id).await?;
    let c = check(conn, before.ticket_id, input, Some(id)).await?;
    let rows = sqlx::query(
        "UPDATE sd_appointments SET user_id = $3, starts_at = $4, ends_at = $5, notes = $6, version = version + 1 \
          WHERE id = $1 AND version = $2",
    )
    .bind(id)
    .bind(input.version.unwrap_or(-1))
    .bind(input.user_id)
    .bind(input.starts_at)
    .bind(input.ends_at)
    .bind(&c.notes)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if rows == 0 {
        return Err(DeskError::VersionConflict);
    }
    let ticket = tickets::get(conn, before.ticket_id).await?;
    record(
        conn,
        ctx,
        &ticket,
        "appointment",
        json!({ "moved": c.person, "from": when(input.starts_at), "to": when(input.ends_at) }),
    )
    .await?;
    let moved = get(conn, id).await?;
    let previous = (before.user_id != moved.user_id).then_some(before.user_id);
    announce(conn, "appointment.moved", &moved, ticket.org_id, previous).await?;
    Ok(moved)
}

/// Cancels an appointment.
pub async fn cancel(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> DeskResult<()> {
    let found = get(conn, id).await?;
    sqlx::query("DELETE FROM sd_appointments WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    let ticket = tickets::get(conn, found.ticket_id).await?;
    record(
        conn,
        ctx,
        &ticket,
        "appointment",
        json!({ "cancelled": found.user_name, "from": when(found.starts_at) }),
    )
    .await?;
    announce(conn, "appointment.cancelled", &found, ticket.org_id, None).await?;
    Ok(())
}
