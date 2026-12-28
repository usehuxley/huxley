//! `core.marketing.process_bounce` (sc-333): bounce reports were read
//! inline as mail arrived; the built-in Marketing bounces pack runs this
//! step on `email.received` from the bounce mailbox.

use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value as Json, json};
use uuid::Uuid;

use crate::Engine;
use crate::marketing::marketing_error;
use crate::triage::{id, internal};
use crate::walk::error;

impl Engine {
    /// `core.marketing.process_bounce`: reads a message the marketing bounce
    /// mailbox received (in the run's organization or below) as a bounce
    /// report. The forgery guard is `bounces::process`'s: a failure counts
    /// only if the report names a send Huxley made (its VERP token or
    /// Message-ID; for sends without a token, a recent recipient). Mail
    /// from any other mailbox is refused.
    pub(crate) async fn marketing_process_bounce(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let email_id =
            id(input, "email_id")?.ok_or_else(|| error("input", "email_id is required"))?;
        let storage = self.payloads.storage().ok_or_else(|| {
            error(
                "unavailable",
                "object storage isn't set up, so the message can't be read",
            )
        })?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut tx, huxley_marketing::MODULE, org_id)
            .await
            .map_err(internal)?;
        if !on {
            return Err(error("module_disabled", "Marketing is turned off"));
        }
        let found: Option<(Uuid, String, String)> = sqlx::query_as(
            "SELECT m.org_id, m.purpose, e.raw_key FROM sd_inbound_emails e \
               JOIN sd_mailboxes m ON m.id = e.mailbox_id \
               JOIN organizations eo ON eo.id = e.org_id \
               JOIN organizations o ON o.id = $2 \
              WHERE e.id = $1 AND o.path @> eo.path",
        )
        .bind(email_id)
        .bind(org_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?;
        let (mailbox_org, purpose, raw_key) =
            found.ok_or_else(|| error("not_found", "no such email here"))?;
        if purpose != "marketing_bounces" {
            return Err(error(
                "input",
                "only mail the bounce reports mailbox received is read as a bounce report",
            ));
        }
        let raw = storage.get(&raw_key).await.map_err(internal)?;
        let report = huxley_marketing::bounces::process(&mut tx, email_id, mailbox_org, &raw)
            .await
            .map_err(marketing_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(report))
    }
}
