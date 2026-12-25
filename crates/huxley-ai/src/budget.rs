//! Token budgets on AI provider connections (ADR-140 §5) and their alerts
//! (sc-312).
//!
//! A budget counts tokens (in and out) through a connection each calendar
//! month (UTC), across every organization calling through it. It can
//! **alert** at percentages of the budget and when it's **exceeded**, and
//! it can **stop** calls once it's used up (`stop_at_budget`).
//!
//! Alerts are checked after each call that used tokens, in the transaction
//! that logs it. Each level alerts once a month per connection: the
//! `ai_budget_alerts` primary key decides, so two calls finishing at once
//! can't both send it. Changing the budget's size starts the month's
//! alerts over.

use huxley_db::outbox::{self, DomainEvent};
use serde_json::json;
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

/// The event an alert emits, for workflows (`event` triggers).
pub const ALERT_EVENT: &str = "ai.budget_alert";

/// The percentages alerted when a budget doesn't say.
pub const DEFAULT_ALERT_PERCENTS: [i16; 3] = [50, 80, 100];

/// A connection's budget.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Budget {
    pub monthly_token_budget: i64,
    /// Percentages of the budget (1 to 100) to alert at.
    pub alert_percents: Vec<i16>,
    /// Alert when use goes over the budget.
    pub alert_exceeded: bool,
    /// Refuse calls once the budget is used up.
    pub stop_at_budget: bool,
}

/// A connection's budget, if it has one.
pub async fn get(conn: &mut PgConnection, connection_id: Uuid) -> sqlx::Result<Option<Budget>> {
    sqlx::query_as(
        "SELECT monthly_token_budget, alert_percents, alert_exceeded, stop_at_budget \
           FROM ai_budgets WHERE connection_id = $1",
    )
    .bind(connection_id)
    .fetch_optional(conn)
    .await
}

/// Tokens calls through a connection have used this calendar month (UTC).
pub async fn used_this_month(conn: &mut PgConnection, connection_id: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT coalesce(sum(input_tokens + output_tokens), 0)::bigint FROM ai_calls \
          WHERE connection_id = $1 AND created_at >= date_trunc('month', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC'",
    )
    .bind(connection_id)
    .fetch_one(conn)
    .await
}

/// An alert level: a percentage reached, or the budget exceeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Percent(i16),
    Exceeded,
}

impl Level {
    /// As stored in `ai_budget_alerts.level`.
    pub fn key(self) -> String {
        match self {
            Self::Percent(p) => p.to_string(),
            Self::Exceeded => "exceeded".to_owned(),
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        if key == "exceeded" {
            return Some(Self::Exceeded);
        }
        key.parse()
            .ok()
            .filter(|p| (1..=100).contains(p))
            .map(Self::Percent)
    }
}

/// The levels `used` tokens have reached, lowest first.
pub fn reached(budget: &Budget, used: i64) -> Vec<Level> {
    let total = i128::from(budget.monthly_token_budget.max(1));
    let used = i128::from(used.max(0));
    let mut levels: Vec<Level> = budget
        .alert_percents
        .iter()
        .copied()
        .filter(|p| (1..=100).contains(p) && used * 100 >= i128::from(*p) * total)
        .map(Level::Percent)
        .collect();
    if budget.alert_exceeded && used > total {
        levels.push(Level::Exceeded);
    }
    levels.sort_unstable();
    levels.dedup();
    levels
}

/// Checks the percentages, as entered: 1 to 100, at most ten. Returns them
/// sorted, without repeats.
pub fn check_percents(percents: &[i16]) -> Result<Vec<i16>, String> {
    if percents.len() > 10 {
        return Err("at most ten alert levels".into());
    }
    if let Some(p) = percents.iter().find(|p| !(1..=100).contains(*p)) {
        return Err(format!("{p} isn't a percentage from 1 to 100"));
    }
    let mut out = percents.to_vec();
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

fn month_start(now: OffsetDateTime) -> Date {
    now.to_offset(time::UtcOffset::UTC)
        .date()
        .replace_day(1)
        .unwrap_or_else(|_| now.date())
}

/// What an alert says.
fn message(
    level: Level,
    integration: &str,
    connection: &str,
    used: i64,
    budget: &Budget,
) -> (String, String) {
    let of = format!(
        "{} of {} tokens used this month through {integration} · {connection}.",
        group(used),
        group(budget.monthly_token_budget)
    );
    match level {
        Level::Percent(100) if budget.stop_at_budget => (
            format!("AI budget used up: {integration} · {connection}"),
            format!(
                "{of} Calls through it are refused until next month, or until the budget is raised."
            ),
        ),
        Level::Percent(p) => (
            format!("AI budget {p}% used: {integration} · {connection}"),
            of,
        ),
        Level::Exceeded => (
            format!("AI budget exceeded: {integration} · {connection}"),
            if budget.stop_at_budget {
                format!(
                    "{of} Calls through it are refused until next month, or until the budget is raised."
                )
            } else {
                format!("{of} Calls still go through: turn on Stop at Budget to refuse them.")
            },
        ),
    }
}

/// `1234567` as `1,234,567`.
fn group(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// After a call through `connection_id` used tokens: records the levels
/// its budget newly reached this month and, for the highest of them,
/// notifies the people who manage AI at the connection's organization and
/// emits [`ALERT_EVENT`]. Run in system scope, in the transaction that
/// logged the call. Returns the levels newly reached.
pub async fn check_alerts(
    conn: &mut PgConnection,
    connection_id: Uuid,
) -> Result<Vec<Level>, String> {
    let err = |e: &dyn std::fmt::Display| e.to_string();
    let Some(budget) = get(conn, connection_id).await.map_err(|e| err(&e))? else {
        return Ok(Vec::new());
    };
    let used = used_this_month(conn, connection_id)
        .await
        .map_err(|e| err(&e))?;
    let levels = reached(&budget, used);
    if levels.is_empty() {
        return Ok(Vec::new());
    }
    let (org_id, integration, connection): (Uuid, String, String) = sqlx::query_as(
        "SELECT c.org_id, i.name, c.name FROM connections c \
           JOIN integrations i ON i.id = c.integration_id WHERE c.id = $1",
    )
    .bind(connection_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| err(&e))?;
    let period = month_start(OffsetDateTime::now_utc());
    let mut new = Vec::new();
    for level in levels {
        let inserted: Option<String> = sqlx::query_scalar(
            "INSERT INTO ai_budget_alerts (connection_id, org_id, period_start, level, used, budget) \
             VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING RETURNING level",
        )
        .bind(connection_id)
        .bind(org_id)
        .bind(period)
        .bind(level.key())
        .bind(used)
        .bind(budget.monthly_token_budget)
        .fetch_optional(&mut *conn)
        .await
        .map_err(|e| err(&e))?;
        if inserted.is_some() {
            new.push(level);
        }
    }
    let Some(&top) = new.last() else {
        return Ok(new);
    };
    let (title, body) = message(top, &integration, &connection, used, &budget);
    let link = format!("/settings/ai?org={org_id}");
    let people = huxley_authz::holders(conn, huxley_authz::permissions::AI_MANAGE, org_id)
        .await
        .map_err(|e| err(&e))?;
    for user_id in people {
        huxley_notify::notify(
            conn,
            huxley_notify::Notice {
                user_id,
                kind: huxley_notify::kinds::AI_BUDGET,
                title: &title,
                body: &body,
                link: Some(&link),
            },
        )
        .await
        .map_err(|e| err(&e))?;
    }
    outbox::emit(
        conn,
        DomainEvent {
            event_type: ALERT_EVENT,
            org_id: Some(org_id),
            subject_type: "connection",
            subject_id: connection_id,
            payload: json!({
                "connectionId": connection_id,
                "integration": integration,
                "connection": connection,
                "level": top.key(),
                "levels": new.iter().map(|l| l.key()).collect::<Vec<_>>(),
                "used": used,
                "budget": budget.monthly_token_budget,
                "percentUsed": used.saturating_mul(100) / budget.monthly_token_budget.max(1),
                "stopAtBudget": budget.stop_at_budget,
                "periodStart": period.to_string(),
            }),
        },
    )
    .await
    .map_err(|e| err(&e))?;
    tracing::info!(%connection_id, level = %top.key(), used, budget = budget.monthly_token_budget, "AI budget alert");
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn budget(percents: &[i16], exceeded: bool) -> Budget {
        Budget {
            monthly_token_budget: 1000,
            alert_percents: percents.to_vec(),
            alert_exceeded: exceeded,
            stop_at_budget: false,
        }
    }

    #[test]
    fn levels_reached() {
        let b = budget(&[50, 80, 100], true);
        assert_eq!(reached(&b, 0), vec![]);
        assert_eq!(reached(&b, 499), vec![]);
        assert_eq!(reached(&b, 500), vec![Level::Percent(50)]);
        assert_eq!(
            reached(&b, 850),
            vec![Level::Percent(50), Level::Percent(80)]
        );
        assert_eq!(
            reached(&b, 1000),
            vec![Level::Percent(50), Level::Percent(80), Level::Percent(100)]
        );
        assert_eq!(reached(&b, 1001).last(), Some(&Level::Exceeded));
        assert_eq!(reached(&budget(&[], false), 5000), vec![]);
        assert_eq!(reached(&budget(&[], true), 5000), vec![Level::Exceeded]);
    }

    #[test]
    fn levels_round_trip() {
        for l in [Level::Percent(1), Level::Percent(100), Level::Exceeded] {
            assert_eq!(Level::parse(&l.key()), Some(l));
        }
        assert_eq!(Level::parse("0"), None);
        assert_eq!(Level::parse("101"), None);
    }

    #[test]
    fn percents_checked() {
        assert_eq!(check_percents(&[80, 50, 80]).unwrap(), vec![50, 80]);
        assert!(check_percents(&[0]).is_err());
        assert!(check_percents(&[101]).is_err());
        assert!(check_percents(&[1; 11]).is_err());
    }

    #[test]
    fn messages() {
        let mut b = budget(&[80], true);
        let (title, body) = message(Level::Percent(80), "Anthropic", "Main", 812_345, &b);
        assert_eq!(title, "AI budget 80% used: Anthropic · Main");
        assert!(body.starts_with("812,345 of 1,000 tokens"), "{body}");
        assert!(
            message(Level::Exceeded, "A", "B", 1, &b)
                .1
                .contains("still go through")
        );
        b.stop_at_budget = true;
        assert!(
            message(Level::Exceeded, "A", "B", 1, &b)
                .1
                .contains("refused")
        );
        assert_eq!(group(1_000_000), "1,000,000");
        assert_eq!(group(999), "999");
    }
}
