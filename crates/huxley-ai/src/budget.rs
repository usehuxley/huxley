//! Token budgets on AI provider connections (ADR-140 §5) and their alerts
//! (sc-312).
//!
//! A budget counts tokens (in and out) through a connection each **day**,
//! **week** or calendar **month** (sc-328), across every organization
//! calling through it. Periods follow the time zone of the connection's
//! organization (its `general.timezone` setting, else UTC); weeks start on
//! Monday. It can **alert** at percentages of the budget and when it's
//! **exceeded**, and it can **stop** calls once it's used up
//! (`stop_at_budget`).
//!
//! Alerts are checked after each call that used tokens, in the transaction
//! that logs it. Each level alerts once a period per connection: the
//! `ai_budget_alerts` primary key decides, so two calls finishing at once
//! can't both send it. Changing the budget's size or period starts the
//! period's alerts over.

use huxley_db::outbox::{self, DomainEvent};
use jiff::civil::Date as CivilDate;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

/// The event an alert emits, for workflows (`event` triggers).
pub const ALERT_EVENT: &str = "ai.budget_alert";

/// The percentages alerted when a budget doesn't say.
pub const DEFAULT_ALERT_PERCENTS: [i16; 3] = [50, 80, 100];

/// How long a budget's count runs before it starts over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(as = AiBudgetPeriod)]
pub enum Period {
    /// From midnight to midnight.
    Day,
    /// From Monday at midnight.
    Week,
    /// From the first of the month at midnight.
    #[default]
    Month,
}

impl Period {
    /// As stored (`ai_budgets.period`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        match key {
            "day" => Some(Self::Day),
            "week" => Some(Self::Week),
            "month" => Some(Self::Month),
            _ => None,
        }
    }

    /// "today", "this week", "this month", for messages.
    pub fn this(self) -> &'static str {
        match self {
            Self::Day => "today",
            Self::Week => "this week",
            Self::Month => "this month",
        }
    }

    fn next(self) -> &'static str {
        match self {
            Self::Day => "tomorrow",
            Self::Week => "next week",
            Self::Month => "next month",
        }
    }
}

/// The period a moment falls in: its first day (in the time zone) and
/// when it starts and ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub period: Period,
    pub first_day: Date,
    pub starts: OffsetDateTime,
    pub ends: OffsetDateTime,
}

fn to_time_date(d: CivilDate) -> Option<Date> {
    let month = time::Month::try_from(u8::try_from(d.month()).ok()?).ok()?;
    Date::from_calendar_date(i32::from(d.year()), month, u8::try_from(d.day()).ok()?).ok()
}

fn to_offset(t: jiff::Timestamp) -> Option<OffsetDateTime> {
    OffsetDateTime::from_unix_timestamp(t.as_second()).ok()
}

/// The `period` that `now` falls in, in `tz`. Days start at local midnight
/// (or the first moment of the day where a time-zone change skips it);
/// weeks on Monday.
pub fn window(period: Period, tz: &TimeZone, now: OffsetDateTime) -> Option<Window> {
    let now = jiff::Timestamp::from_second(now.unix_timestamp()).ok()?;
    let today = now.to_zoned(tz.clone()).date();
    let first = match period {
        Period::Day => today,
        Period::Week => {
            let back = today.weekday().to_monday_zero_offset();
            today.checked_sub(jiff::Span::new().days(back)).ok()?
        }
        Period::Month => today.first_of_month(),
    };
    let next = match period {
        Period::Day => first.tomorrow().ok()?,
        Period::Week => first.checked_add(jiff::Span::new().weeks(1)).ok()?,
        Period::Month => first.checked_add(jiff::Span::new().months(1)).ok()?,
    };
    let starts = first.to_zoned(tz.clone()).ok()?.start_of_day().ok()?;
    let ends = next.to_zoned(tz.clone()).ok()?.start_of_day().ok()?;
    Some(Window {
        period,
        first_day: to_time_date(first)?,
        starts: to_offset(starts.timestamp())?,
        ends: to_offset(ends.timestamp())?,
    })
}

/// The time zone periods at the connection's organization follow (UTC when
/// it has none, or one that isn't known).
pub async fn time_zone(conn: &mut PgConnection, connection_id: Uuid) -> TimeZone {
    let org: Option<Uuid> = sqlx::query_scalar("SELECT org_id FROM connections WHERE id = $1")
        .bind(connection_id)
        .fetch_optional(&mut *conn)
        .await
        .ok()
        .flatten();
    let Some(org) = org else {
        return TimeZone::UTC;
    };
    huxley_orgs::settings::value(conn, org, huxley_orgs::settings::TIMEZONE)
        .await
        .ok()
        .flatten()
        .and_then(|name| TimeZone::get(&name).ok())
        .unwrap_or(TimeZone::UTC)
}

/// A connection's budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Budget {
    /// Tokens a period may use.
    pub token_budget: i64,
    pub period: Period,
    /// Percentages of the budget (1 to 100) to alert at.
    pub alert_percents: Vec<i16>,
    /// Alert when use goes over the budget.
    pub alert_exceeded: bool,
    /// Refuse calls once the budget is used up.
    pub stop_at_budget: bool,
}

/// A connection's budget, if it has one.
pub async fn get(conn: &mut PgConnection, connection_id: Uuid) -> sqlx::Result<Option<Budget>> {
    let row: Option<(i64, String, Vec<i16>, bool, bool)> = sqlx::query_as(
        "SELECT token_budget, period, alert_percents, alert_exceeded, stop_at_budget \
           FROM ai_budgets WHERE connection_id = $1",
    )
    .bind(connection_id)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|r| Budget {
        token_budget: r.0,
        period: Period::parse(&r.1).unwrap_or_default(),
        alert_percents: r.2,
        alert_exceeded: r.3,
        stop_at_budget: r.4,
    }))
}

/// The period `period` a connection is in now, in its organization's time
/// zone.
pub async fn current_window(
    conn: &mut PgConnection,
    connection_id: Uuid,
    period: Period,
) -> Window {
    let tz = time_zone(conn, connection_id).await;
    let now = OffsetDateTime::now_utc();
    window(period, &tz, now)
        .or_else(|| window(period, &TimeZone::UTC, now))
        .unwrap_or(Window {
            period,
            first_day: now.date(),
            starts: now,
            ends: now,
        })
}

/// Tokens calls through a connection have used since `since`.
pub async fn used_since(
    conn: &mut PgConnection,
    connection_id: Uuid,
    since: OffsetDateTime,
) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT coalesce(sum(input_tokens + output_tokens), 0)::bigint FROM ai_calls \
          WHERE connection_id = $1 AND created_at >= $2",
    )
    .bind(connection_id)
    .bind(since)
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
    let total = i128::from(budget.token_budget.max(1));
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

/// What an alert says.
fn message(
    level: Level,
    integration: &str,
    connection: &str,
    used: i64,
    budget: &Budget,
) -> (String, String) {
    let of = format!(
        "{} of {} tokens used {} through {integration} · {connection}.",
        group(used),
        group(budget.token_budget),
        budget.period.this()
    );
    let refused = format!(
        "{of} Calls through it are refused until {}, or until the budget is raised.",
        budget.period.next()
    );
    match level {
        Level::Percent(100) if budget.stop_at_budget => (
            format!("AI budget used up: {integration} · {connection}"),
            refused,
        ),
        Level::Percent(p) => (
            format!("AI budget {p}% used: {integration} · {connection}"),
            of,
        ),
        Level::Exceeded => (
            format!("AI budget exceeded: {integration} · {connection}"),
            if budget.stop_at_budget {
                refused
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
/// its budget newly reached this period and, for the highest of them,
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
    let window = current_window(conn, connection_id, budget.period).await;
    let used = used_since(conn, connection_id, window.starts)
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
    let mut new = Vec::new();
    for level in levels {
        let inserted: Option<String> = sqlx::query_scalar(
            "INSERT INTO ai_budget_alerts (connection_id, org_id, period, period_start, level, used, budget) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT DO NOTHING RETURNING level",
        )
        .bind(connection_id)
        .bind(org_id)
        .bind(budget.period.key())
        .bind(window.first_day)
        .bind(level.key())
        .bind(used)
        .bind(budget.token_budget)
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
                "budget": budget.token_budget,
                "percentUsed": used.saturating_mul(100) / budget.token_budget.max(1),
                "stopAtBudget": budget.stop_at_budget,
                "period": budget.period.key(),
                "periodStart": window.first_day.to_string(),
            }),
        },
    )
    .await
    .map_err(|e| err(&e))?;
    tracing::info!(%connection_id, level = %top.key(), used, budget = budget.token_budget, "AI budget alert");
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn budget(percents: &[i16], exceeded: bool) -> Budget {
        Budget {
            token_budget: 1000,
            period: Period::Month,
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
        b.period = Period::Day;
        let (_, body) = message(Level::Exceeded, "A", "B", 1, &b);
        assert!(
            body.contains("used today") && body.contains("until tomorrow"),
            "{body}"
        );
    }

    fn tz(name: &str) -> TimeZone {
        TimeZone::get(name).unwrap()
    }

    fn at(text: &str) -> OffsetDateTime {
        OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).unwrap()
    }

    fn bounds(period: Period, zone: &str, now: &str) -> (String, String, String) {
        let w = window(period, &tz(zone), at(now)).unwrap();
        let utc = |t: OffsetDateTime| {
            t.format(&time::format_description::well_known::Rfc3339)
                .unwrap()
        };
        (w.first_day.to_string(), utc(w.starts), utc(w.ends))
    }

    #[test]
    fn days_follow_the_time_zone() {
        // 23:30 UTC on the 1st is 08:30 on the 2nd in Tokyo.
        assert_eq!(
            bounds(Period::Day, "Asia/Tokyo", "2026-12-01T23:30:00Z"),
            (
                "2026-12-02".into(),
                "2026-12-01T15:00:00Z".into(),
                "2026-12-02T15:00:00Z".into()
            )
        );
        // One second before local midnight is still the day before.
        assert_eq!(
            bounds(Period::Day, "America/New_York", "2026-12-02T04:59:59Z").0,
            "2026-12-01"
        );
        assert_eq!(
            bounds(Period::Day, "America/New_York", "2026-12-02T05:00:00Z").0,
            "2026-12-02"
        );
        // The day clocks go forward is 23 hours long.
        let (_, starts, ends) = bounds(Period::Day, "Europe/London", "2027-03-28T12:00:00Z");
        assert_eq!(
            (starts.as_str(), ends.as_str()),
            ("2027-03-28T00:00:00Z", "2027-03-28T23:00:00Z")
        );
    }

    #[test]
    fn weeks_start_on_monday() {
        // Tuesday 29 December 2026 → Monday the 28th.
        assert_eq!(
            bounds(Period::Week, "UTC", "2026-12-29T10:00:00Z"),
            (
                "2026-12-28".into(),
                "2026-12-28T00:00:00Z".into(),
                "2027-01-04T00:00:00Z".into()
            )
        );
        // Sunday night is the week before; Monday midnight the new one.
        assert_eq!(
            bounds(Period::Week, "UTC", "2027-01-03T23:59:59Z").0,
            "2026-12-28"
        );
        assert_eq!(
            bounds(Period::Week, "UTC", "2027-01-04T00:00:00Z").0,
            "2027-01-04"
        );
        // Sunday 22:00 UTC is already Monday in Sydney.
        assert_eq!(
            bounds(Period::Week, "Australia/Sydney", "2027-01-03T22:00:00Z"),
            (
                "2027-01-04".into(),
                "2027-01-03T13:00:00Z".into(),
                "2027-01-10T13:00:00Z".into()
            )
        );
    }

    #[test]
    fn months_follow_the_time_zone() {
        assert_eq!(
            bounds(Period::Month, "UTC", "2026-12-31T23:59:59Z"),
            (
                "2026-12-01".into(),
                "2026-12-01T00:00:00Z".into(),
                "2027-01-01T00:00:00Z".into()
            )
        );
        // New Year's Eve at 20:00 in Los Angeles is January in UTC, but
        // December there.
        assert_eq!(
            bounds(Period::Month, "America/Los_Angeles", "2027-01-01T04:00:00Z"),
            (
                "2026-12-01".into(),
                "2026-12-01T08:00:00Z".into(),
                "2027-01-01T08:00:00Z".into()
            )
        );
        // February in a leap year.
        assert_eq!(
            bounds(Period::Month, "UTC", "2028-02-29T12:00:00Z").2,
            "2028-03-01T00:00:00Z"
        );
    }

    #[test]
    fn periods_round_trip() {
        for p in [Period::Day, Period::Week, Period::Month] {
            assert_eq!(Period::parse(p.key()), Some(p));
        }
        assert_eq!(Period::parse("year"), None);
    }
}
