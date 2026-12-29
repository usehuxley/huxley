//! Built-in packs: shipped inside the binary, so trusted by construction.
//! A pack whose manifest and files are exactly a built-in one's is
//! recognised as built in wherever it comes from.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use crate::{Manifest, Pack};

struct Source {
    manifest: &'static str,
    files: &'static [(&'static str, &'static str)],
}

const SOURCES: &[Source] = &[
    Source {
        manifest: include_str!("../builtin/servicedesk-email/pack.yaml"),
        files: &[
            (
                "workflows/email-to-ticket.yaml",
                include_str!("../builtin/servicedesk-email/workflows/email-to-ticket.yaml"),
            ),
            (
                "workflows/poll-mailboxes.yaml",
                include_str!("../builtin/servicedesk-email/workflows/poll-mailboxes.yaml"),
            ),
            (
                "workflows/email-replies.yaml",
                include_str!("../builtin/servicedesk-email/workflows/email-replies.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/servicedesk-dispatch/pack.yaml"),
        files: &[(
            "workflows/dispatch-tickets.yaml",
            include_str!("../builtin/servicedesk-dispatch/workflows/dispatch-tickets.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/servicedesk-notifications/pack.yaml"),
        files: &[
            (
                "workflows/notify-assignment.yaml",
                include_str!(
                    "../builtin/servicedesk-notifications/workflows/notify-assignment.yaml"
                ),
            ),
            (
                "workflows/notify-reply.yaml",
                include_str!("../builtin/servicedesk-notifications/workflows/notify-reply.yaml"),
            ),
            (
                "workflows/notify-sla.yaml",
                include_str!("../builtin/servicedesk-notifications/workflows/notify-sla.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/csat/pack.yaml"),
        files: &[
            (
                "workflows/csat-survey.yaml",
                include_str!("../builtin/csat/workflows/csat-survey.yaml"),
            ),
            (
                "workflows/csat-low-rating.yaml",
                include_str!("../builtin/csat/workflows/csat-low-rating.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/nps/pack.yaml"),
        files: &[
            (
                "workflows/nps-quarterly.yaml",
                include_str!("../builtin/nps/workflows/nps-quarterly.yaml"),
            ),
            (
                "workflows/nps-detractor.yaml",
                include_str!("../builtin/nps/workflows/nps-detractor.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/dashboard-publishing/pack.yaml"),
        files: &[
            (
                "workflows/dashboard-submitted.yaml",
                include_str!("../builtin/dashboard-publishing/workflows/dashboard-submitted.yaml"),
            ),
            (
                "workflows/dashboard-decided.yaml",
                include_str!("../builtin/dashboard-publishing/workflows/dashboard-decided.yaml"),
            ),
            (
                "workflows/approve-dashboard.yaml",
                include_str!("../builtin/dashboard-publishing/workflows/approve-dashboard.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/change-approvals/pack.yaml"),
        files: &[(
            "workflows/approve-change.yaml",
            include_str!("../builtin/change-approvals/workflows/approve-change.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/calendar-sync/pack.yaml"),
        files: &[
            (
                "workflows/sync-calendars.yaml",
                include_str!("../builtin/calendar-sync/workflows/sync-calendars.yaml"),
            ),
            (
                "workflows/write-appointments.yaml",
                include_str!("../builtin/calendar-sync/workflows/write-appointments.yaml"),
            ),
            (
                "workflows/write-meetings.yaml",
                include_str!("../builtin/calendar-sync/workflows/write-meetings.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/project-status-reports/pack.yaml"),
        files: &[
            (
                "workflows/weekly-status-reports.yaml",
                include_str!(
                    "../builtin/project-status-reports/workflows/weekly-status-reports.yaml"
                ),
            ),
            (
                "snippets/status-report-instructions.yaml",
                include_str!(
                    "../builtin/project-status-reports/snippets/status-report-instructions.yaml"
                ),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/presales-scoping/pack.yaml"),
        files: &[
            (
                "workflows/draft-scope.yaml",
                include_str!("../builtin/presales-scoping/workflows/draft-scope.yaml"),
            ),
            (
                "workflows/draft-estimate.yaml",
                include_str!("../builtin/presales-scoping/workflows/draft-estimate.yaml"),
            ),
            (
                "snippets/scope-draft-instructions.yaml",
                include_str!("../builtin/presales-scoping/snippets/scope-draft-instructions.yaml"),
            ),
            (
                "snippets/estimate-draft-instructions.yaml",
                include_str!(
                    "../builtin/presales-scoping/snippets/estimate-draft-instructions.yaml"
                ),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/sales-email-logging/pack.yaml"),
        files: &[(
            "workflows/log-sales-email.yaml",
            include_str!("../builtin/sales-email-logging/workflows/log-sales-email.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/quote-review/pack.yaml"),
        files: &[
            (
                "workflows/review-quote.yaml",
                include_str!("../builtin/quote-review/workflows/review-quote.yaml"),
            ),
            (
                "workflows/notify-quote-reviewed.yaml",
                include_str!("../builtin/quote-review/workflows/notify-quote-reviewed.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/receipt-reading/pack.yaml"),
        files: &[(
            "workflows/read-receipt.yaml",
            include_str!("../builtin/receipt-reading/workflows/read-receipt.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/expense-approval/pack.yaml"),
        files: &[
            (
                "workflows/approve-expenses.yaml",
                include_str!("../builtin/expense-approval/workflows/approve-expenses.yaml"),
            ),
            (
                "workflows/notify-expenses-decided.yaml",
                include_str!("../builtin/expense-approval/workflows/notify-expenses-decided.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/invoice-review/pack.yaml"),
        files: &[
            (
                "workflows/review-invoice.yaml",
                include_str!("../builtin/invoice-review/workflows/review-invoice.yaml"),
            ),
            (
                "workflows/notify-invoice-reviewed.yaml",
                include_str!("../builtin/invoice-review/workflows/notify-invoice-reviewed.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/project-scope-approvals/pack.yaml"),
        files: &[(
            "workflows/approve-scope-change.yaml",
            include_str!("../builtin/project-scope-approvals/workflows/approve-scope-change.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/ai-auto-documentation/pack.yaml"),
        files: &[
            (
                "workflows/document-resolution.yaml",
                include_str!("../builtin/ai-auto-documentation/workflows/document-resolution.yaml"),
            ),
            (
                "snippets/resolution-doc-instructions.yaml",
                include_str!(
                    "../builtin/ai-auto-documentation/snippets/resolution-doc-instructions.yaml"
                ),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/ai-ticket-insights/pack.yaml"),
        files: &[
            (
                "workflows/summarize-ticket.yaml",
                include_str!("../builtin/ai-ticket-insights/workflows/summarize-ticket.yaml"),
            ),
            (
                "snippets/ticket-summary-instructions.yaml",
                include_str!(
                    "../builtin/ai-ticket-insights/snippets/ticket-summary-instructions.yaml"
                ),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/skill-gaps/pack.yaml"),
        files: &[(
            "workflows/skill-gaps-weekly.yaml",
            include_str!("../builtin/skill-gaps/workflows/skill-gaps-weekly.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/ai-triage/pack.yaml"),
        files: &[
            (
                "workflows/triage-ticket.yaml",
                include_str!("../builtin/ai-triage/workflows/triage-ticket.yaml"),
            ),
            (
                "snippets/triage-instructions.yaml",
                include_str!("../builtin/ai-triage/snippets/triage-instructions.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/ai-sentiment/pack.yaml"),
        files: &[
            (
                "workflows/sentiment-judge.yaml",
                include_str!("../builtin/ai-sentiment/workflows/sentiment-judge.yaml"),
            ),
            (
                "workflows/sentiment-declining.yaml",
                include_str!("../builtin/ai-sentiment/workflows/sentiment-declining.yaml"),
            ),
            (
                "snippets/sentiment-instructions.yaml",
                include_str!("../builtin/ai-sentiment/snippets/sentiment-instructions.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/client-health/pack.yaml"),
        files: &[
            (
                "workflows/health-daily.yaml",
                include_str!("../builtin/client-health/workflows/health-daily.yaml"),
            ),
            (
                "workflows/health-declining.yaml",
                include_str!("../builtin/client-health/workflows/health-declining.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/knowledge-search/pack.yaml"),
        files: &[(
            "workflows/embed-articles.yaml",
            include_str!("../builtin/knowledge-search/workflows/embed-articles.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/servicedesk-search/pack.yaml"),
        files: &[(
            "workflows/embed-tickets.yaml",
            include_str!("../builtin/servicedesk-search/workflows/embed-tickets.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/servicedesk-chat/pack.yaml"),
        files: &[
            (
                "workflows/slack-ticket-alerts.yaml",
                include_str!("../builtin/servicedesk-chat/workflows/slack-ticket-alerts.yaml"),
            ),
            (
                "workflows/teams-ticket-alerts.yaml",
                include_str!("../builtin/servicedesk-chat/workflows/teams-ticket-alerts.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/advisory-reviews/pack.yaml"),
        files: &[(
            "workflows/reviews-due.yaml",
            include_str!("../builtin/advisory-reviews/workflows/reviews-due.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/advisory-standards/pack.yaml"),
        files: &[(
            "standards/msp-baseline.json",
            include_str!("../builtin/advisory-standards/standards/msp-baseline.json"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/compliance-evidence/pack.yaml"),
        files: &[
            (
                "workflows/evidence-expiring.yaml",
                include_str!("../builtin/compliance-evidence/workflows/evidence-expiring.yaml"),
            ),
            (
                "workflows/risk-reviews.yaml",
                include_str!("../builtin/compliance-evidence/workflows/risk-reviews.yaml"),
            ),
            (
                "workflows/policy-reviews.yaml",
                include_str!("../builtin/compliance-evidence/workflows/policy-reviews.yaml"),
            ),
            (
                "workflows/vendor-reviews.yaml",
                include_str!("../builtin/compliance-evidence/workflows/vendor-reviews.yaml"),
            ),
            (
                "workflows/access-map-sync.yaml",
                include_str!("../builtin/compliance-evidence/workflows/access-map-sync.yaml"),
            ),
            (
                "workflows/control-failed.yaml",
                include_str!("../builtin/compliance-evidence/workflows/control-failed.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/timesheet-reminders/pack.yaml"),
        files: &[
            (
                "workflows/timesheet-unsubmitted.yaml",
                include_str!("../builtin/timesheet-reminders/workflows/timesheet-unsubmitted.yaml"),
            ),
            (
                "workflows/timesheet-under-logged.yaml",
                include_str!(
                    "../builtin/timesheet-reminders/workflows/timesheet-under-logged.yaml"
                ),
            ),
            (
                "workflows/timesheet-missing-notes.yaml",
                include_str!(
                    "../builtin/timesheet-reminders/workflows/timesheet-missing-notes.yaml"
                ),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/certification-reminders/pack.yaml"),
        files: &[
            (
                "workflows/certification-expiring.yaml",
                include_str!(
                    "../builtin/certification-reminders/workflows/certification-expiring.yaml"
                ),
            ),
            (
                "workflows/certification-expired.yaml",
                include_str!(
                    "../builtin/certification-reminders/workflows/certification-expired.yaml"
                ),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/contract-renewals/pack.yaml"),
        files: &[
            (
                "workflows/renewal-due.yaml",
                include_str!("../builtin/contract-renewals/workflows/renewal-due.yaml"),
            ),
            (
                "workflows/agreement-renewed.yaml",
                include_str!("../builtin/contract-renewals/workflows/agreement-renewed.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/asset-warranties/pack.yaml"),
        files: &[
            (
                "workflows/find-expiring-warranties.yaml",
                include_str!("../builtin/asset-warranties/workflows/find-expiring-warranties.yaml"),
            ),
            (
                "workflows/warranty-expiring.yaml",
                include_str!("../builtin/asset-warranties/workflows/warranty-expiring.yaml"),
            ),
            (
                "workflows/warranty-expired.yaml",
                include_str!("../builtin/asset-warranties/workflows/warranty-expired.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/project-budget-alerts/pack.yaml"),
        files: &[
            (
                "workflows/budget-threshold.yaml",
                include_str!("../builtin/project-budget-alerts/workflows/budget-threshold.yaml"),
            ),
            (
                "workflows/milestone-reached.yaml",
                include_str!("../builtin/project-budget-alerts/workflows/milestone-reached.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/billing-credit-hold/pack.yaml"),
        files: &[(
            "workflows/credit-hold.yaml",
            include_str!("../builtin/billing-credit-hold/workflows/credit-hold.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/inventory-stock-alerts/pack.yaml"),
        files: &[
            (
                "workflows/notify-low-stock.yaml",
                include_str!("../builtin/inventory-stock-alerts/workflows/notify-low-stock.yaml"),
            ),
            (
                "workflows/reorder-low-stock.yaml",
                include_str!("../builtin/inventory-stock-alerts/workflows/reorder-low-stock.yaml"),
            ),
        ],
    },
    // Approvals on the approval step (sc-333 slice 4).
    Source {
        manifest: include_str!("../builtin/purchase-approvals/pack.yaml"),
        files: &[
            (
                "workflows/approve-purchase-order.yaml",
                include_str!("../builtin/purchase-approvals/workflows/approve-purchase-order.yaml"),
            ),
            (
                "workflows/notify-purchase-order-decided.yaml",
                include_str!(
                    "../builtin/purchase-approvals/workflows/notify-purchase-order-decided.yaml"
                ),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/workforce-approvals/pack.yaml"),
        files: &[
            (
                "workflows/notify-timesheet-submitted.yaml",
                include_str!(
                    "../builtin/workforce-approvals/workflows/notify-timesheet-submitted.yaml"
                ),
            ),
            (
                "workflows/notify-timesheet-decided.yaml",
                include_str!(
                    "../builtin/workforce-approvals/workflows/notify-timesheet-decided.yaml"
                ),
            ),
            (
                "workflows/notify-time-off-requested.yaml",
                include_str!(
                    "../builtin/workforce-approvals/workflows/notify-time-off-requested.yaml"
                ),
            ),
            (
                "workflows/notify-time-off-decided.yaml",
                include_str!(
                    "../builtin/workforce-approvals/workflows/notify-time-off-decided.yaml"
                ),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/knowledge-reviews/pack.yaml"),
        files: &[
            (
                "workflows/review-requested.yaml",
                include_str!("../builtin/knowledge-reviews/workflows/review-requested.yaml"),
            ),
            (
                "workflows/review-rejected.yaml",
                include_str!("../builtin/knowledge-reviews/workflows/review-rejected.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/sales-notifications/pack.yaml"),
        files: &[
            (
                "workflows/notify-task.yaml",
                include_str!("../builtin/sales-notifications/workflows/notify-task.yaml"),
            ),
            (
                "workflows/notify-quote-decided.yaml",
                include_str!("../builtin/sales-notifications/workflows/notify-quote-decided.yaml"),
            ),
            (
                "workflows/follow-ups-daily.yaml",
                include_str!("../builtin/sales-notifications/workflows/follow-ups-daily.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/storefront/pack.yaml"),
        files: &[
            (
                "workflows/notify-storefront-request.yaml",
                include_str!("../builtin/storefront/workflows/notify-storefront-request.yaml"),
            ),
            (
                "workflows/approve-storefront-request.yaml",
                include_str!("../builtin/storefront/workflows/approve-storefront-request.yaml"),
            ),
            (
                "workflows/email-storefront-approvals.yaml",
                include_str!("../builtin/storefront/workflows/email-storefront-approvals.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/servicedesk-escalations/pack.yaml"),
        files: &[(
            "workflows/notify-escalation.yaml",
            include_str!("../builtin/servicedesk-escalations/workflows/notify-escalation.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/secret-links/pack.yaml"),
        files: &[(
            "workflows/notify-secret-answered.yaml",
            include_str!("../builtin/secret-links/workflows/notify-secret-answered.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/signing/pack.yaml"),
        files: &[(
            "workflows/notify-envelope-finished.yaml",
            include_str!("../builtin/signing/workflows/notify-envelope-finished.yaml"),
        )],
    },
    // sc-333 slice 5: automations that were hidden in code.
    Source {
        manifest: include_str!("../builtin/dev-git/pack.yaml"),
        files: &[
            (
                "workflows/move-on-merge.yaml",
                include_str!("../builtin/dev-git/workflows/move-on-merge.yaml"),
            ),
            (
                "workflows/start-on-pull-request.yaml",
                include_str!("../builtin/dev-git/workflows/start-on-pull-request.yaml"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/agent-inventory/pack.yaml"),
        files: &[(
            "workflows/sync-device-inventory.yaml",
            include_str!("../builtin/agent-inventory/workflows/sync-device-inventory.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/network-discovery/pack.yaml"),
        files: &[
            (
                "workflows/reconcile-scan.yaml",
                include_str!("../builtin/network-discovery/workflows/reconcile-scan.yaml"),
            ),
            (
                "workflows/notify-review.yaml",
                include_str!("../builtin/network-discovery/workflows/notify-review.yaml"),
            ),
            (
                "workflows/scan-sites.yaml",
                include_str!("../builtin/network-discovery/workflows/scan-sites.yaml"),
            ),
            (
                "workflows/missing-devices.yaml",
                include_str!("../builtin/network-discovery/workflows/missing-devices.yaml"),
            ),
            (
                "workflows/import-dhcp-leases.yaml",
                include_str!("../builtin/network-discovery/workflows/import-dhcp-leases.yaml"),
            ),
            (
                "scripts/huxley-dhcp-leases.yaml",
                include_str!("../builtin/network-discovery/scripts/huxley-dhcp-leases.yaml"),
            ),
            (
                "scripts/huxley-dhcp-leases.ps1",
                include_str!("../builtin/network-discovery/scripts/huxley-dhcp-leases.ps1"),
            ),
        ],
    },
    Source {
        manifest: include_str!("../builtin/sales-fulfilment/pack.yaml"),
        files: &[(
            "workflows/make-sales-order.yaml",
            include_str!("../builtin/sales-fulfilment/workflows/make-sales-order.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/marketing-bounces/pack.yaml"),
        files: &[(
            "workflows/read-bounce-report.yaml",
            include_str!("../builtin/marketing-bounces/workflows/read-bounce-report.yaml"),
        )],
    },
    Source {
        manifest: include_str!("../builtin/compliance-requests/pack.yaml"),
        files: &[
            (
                "workflows/email-evidence-request.yaml",
                include_str!(
                    "../builtin/compliance-requests/workflows/email-evidence-request.yaml"
                ),
            ),
            (
                "workflows/notify-evidence-submitted.yaml",
                include_str!(
                    "../builtin/compliance-requests/workflows/notify-evidence-submitted.yaml"
                ),
            ),
            (
                "workflows/email-signoff-request.yaml",
                include_str!("../builtin/compliance-requests/workflows/email-signoff-request.yaml"),
            ),
            (
                "workflows/email-risk-acceptance.yaml",
                include_str!("../builtin/compliance-requests/workflows/email-risk-acceptance.yaml"),
            ),
            (
                "workflows/notify-risk-declined.yaml",
                include_str!("../builtin/compliance-requests/workflows/notify-risk-declined.yaml"),
            ),
            (
                "workflows/email-attestation-request.yaml",
                include_str!(
                    "../builtin/compliance-requests/workflows/email-attestation-request.yaml"
                ),
            ),
        ],
    },
];

/// Each built-in pack, and its bytes.
fn all() -> &'static [(Pack, Vec<u8>)] {
    static PACKS: OnceLock<Vec<(Pack, Vec<u8>)>> = OnceLock::new();
    PACKS.get_or_init(|| {
        SOURCES
            .iter()
            .map(|source| {
                let manifest: Manifest =
                    serde_saphyr::from_str(source.manifest).expect("built-in manifests parse");
                let files: BTreeMap<String, Vec<u8>> = source
                    .files
                    .iter()
                    .map(|(path, text)| ((*path).to_owned(), text.as_bytes().to_vec()))
                    .collect();
                let bytes = crate::build(manifest, &files, None).expect("built-in packs build");
                let mut pack = Pack::read_unrecognised(&bytes).expect("built-in packs read");
                pack.builtin = true;
                (pack, bytes)
            })
            .collect()
    })
}

/// Every built-in pack.
pub fn list() -> Vec<Pack> {
    all().iter().map(|(pack, _)| pack.clone()).collect()
}

/// Built-in pack `key` (e.g. `huxley/csat`), as a `.hxpack`.
pub fn bytes(key: &str) -> Option<&'static [u8]> {
    all()
        .iter()
        .find(|(pack, _)| pack.manifest.key == key)
        .map(|(_, bytes)| bytes.as_slice())
}

/// Whether `pack` is exactly a built-in one.
pub(crate) fn is_builtin(pack: &Pack) -> bool {
    all()
        .iter()
        .any(|(b, _)| b.manifest == pack.manifest && b.files == pack.files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Trust;

    #[test]
    fn built_ins_are_recognised_wherever_they_come_from() {
        assert_eq!(list().len(), SOURCES.len());
        let bytes = bytes("huxley/csat").unwrap();
        let pack = Pack::read(bytes).unwrap();
        assert_eq!(
            pack.trust(&[]),
            Trust::BuiltIn {
                publisher: "Huxley".into()
            }
        );
        // A changed copy is just an unsigned pack.
        let mut files = pack.files().clone();
        let (path, _) = files
            .iter()
            .next()
            .map(|(k, v)| (k.clone(), v.clone()))
            .unwrap();
        files.insert(path, b"{}".to_vec());
        let changed = crate::build(pack.manifest.clone(), &files, None).unwrap();
        assert_eq!(Pack::read(&changed).unwrap().trust(&[]), Trust::Unsigned);
    }

    #[test]
    fn integrations_come_from_registries() {
        assert!(
            list()
                .iter()
                .all(|p| p.manifest.contents.integrations.is_empty())
        );
    }
}
