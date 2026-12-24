//! Built-in reports: one per record kind, rendering a record's PDF when no
//! report is chosen for its kind. They reproduce the invoice, quote,
//! purchase order and business review PDFs Huxley made before reports
//! (ADR-133), and can be duplicated to start a custom one.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::doc::{RecordKind, ReportSpec};

const FILES: [(RecordKind, &str); 7] = [
    (RecordKind::Invoice, include_str!("../builtin/invoice.yaml")),
    (RecordKind::Quote, include_str!("../builtin/quote.yaml")),
    (
        RecordKind::PurchaseOrder,
        include_str!("../builtin/purchase-order.yaml"),
    ),
    (
        RecordKind::BusinessReview,
        include_str!("../builtin/business-review.yaml"),
    ),
    (RecordKind::Ticket, include_str!("../builtin/ticket.yaml")),
    (
        RecordKind::Agreement,
        include_str!("../builtin/agreement.yaml"),
    ),
    (RecordKind::Policy, include_str!("../builtin/policy.yaml")),
];

/// A built-in report.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinReport {
    pub record: RecordKind,
    pub key: String,
    pub name: String,
    pub description: String,
    pub spec: ReportSpec,
    /// A made-up record of its kind (invoices and quotes): what the
    /// designer previews without a real one, and lists the fields of.
    #[schema(value_type = Option<Object>)]
    pub sample: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(rename = "apiVersion")]
    _api_version: String,
    #[serde(rename = "kind")]
    _kind: String,
    metadata: Metadata,
    spec: ReportSpec,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    key: String,
    name: String,
    description: String,
}

fn parse(record: RecordKind, yaml: &str) -> BuiltinReport {
    let file: File = serde_saphyr::from_str(yaml)
        .unwrap_or_else(|e| panic!("built-in report {} is broken: {e}", record.as_str()));
    BuiltinReport {
        record,
        key: file.metadata.key,
        name: file.metadata.name,
        description: file.metadata.description,
        spec: file.spec,
        sample: crate::records::sample(record).map(|r| r.record),
    }
}

/// Every built-in report.
pub fn all() -> Vec<BuiltinReport> {
    FILES.iter().map(|(k, y)| parse(*k, y)).collect()
}

/// The built-in report for a record kind.
pub fn of(record: RecordKind) -> BuiltinReport {
    let (_, yaml) = FILES
        .iter()
        .find(|(k, _)| *k == record)
        .expect("a built-in report for every kind");
    parse(record, yaml)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::{Value as Json, json};

    use super::*;

    fn brand() -> Json {
        json!({"name": "Acme IT", "accentColor": "#4f46e5", "logo": null})
    }

    fn render(record: RecordKind, value: &Json) -> (crate::Rendered, String) {
        let b = of(record);
        b.spec.check().unwrap();
        let template = b.spec.template();
        let ctx = json!({"record": value.clone(), "brand": brand(), "org": {"name": "Client"}, "params": {}});
        let markup = crate::template::render(&template, &BTreeMap::new(), &ctx).unwrap();
        let out = crate::render_markup(&markup, b.spec.page.setup(), &b.name)
            .unwrap_or_else(|e| panic!("{e}\n{markup}"));
        // To look at them: HUXLEY_REPORT_SAMPLES=<dir> cargo test -p huxley-reports
        if let Ok(dir) = std::env::var("HUXLEY_REPORT_SAMPLES") {
            let doc = crate::lay_out(&markup, b.spec.page.setup(), &b.name).unwrap();
            for (i, svg) in crate::svg::pages(&doc).iter().enumerate() {
                std::fs::write(format!("{dir}/{}-{}.svg", record.as_str(), i + 1), svg).unwrap();
            }
            std::fs::write(format!("{dir}/{}.pdf", record.as_str()), &out.pdf).unwrap();
        }
        (out, markup)
    }

    #[test]
    fn every_kind_has_a_valid_built_in() {
        for r in RecordKind::ALL {
            let b = of(r);
            assert_eq!(b.spec.record, Some(r));
            b.spec.check().unwrap();
            crate::template::check(&b.spec.template()).unwrap();
        }
    }

    #[test]
    fn invoice_renders_its_lines_and_total() {
        let (out, markup) = render(
            RecordKind::Invoice,
            &json!({
                "number": 1042, "kind": "invoice", "orgName": "Globex", "currency": "USD",
                "periodStart": "2026-11-01", "periodEnd": "2026-11-30", "dueOn": "2026-12-30",
                "total": "1250", "notes": "Thanks & regards",
                "lines": [
                    {"description": "Managed services <gold>", "quantity": "10", "unit": "seat", "unitPrice": "100", "amount": "1000"},
                    {"description": "Onsite", "quantity": "2.5", "unit": "hour", "unitPrice": "100", "amount": "250"}
                ]
            }),
        );
        assert_eq!(out.pages, 1);
        assert!(markup.contains("Invoice INV-1042"), "{markup}");
        assert!(markup.contains("Globex · 2026-11-01 to 2026-11-30 · due 2026-12-30"));
        assert!(markup.contains("Managed services &lt;gold&gt;"));
        assert!(markup.contains("USD 1,250.00"));
        assert!(markup.contains("2.5 hour"));
        assert!(markup.contains("Thanks &amp; regards"));
        assert!(out.pdf.starts_with(b"%PDF-1.4"));
    }

    #[test]
    fn quote_renders_sections_options_scope_and_totals() {
        let line = |name: &str| {
            json!({"name": name, "sku": "SKU1", "quantity": "1", "unit": "each", "unitPrice": "50",
                   "discountPct": "0", "billing": "one_time", "total": "50"})
        };
        let (_, markup) = render(
            RecordKind::Quote,
            &json!({
                "number": 7, "title": "Network refresh", "orgName": "Globex", "revision": 2,
                "validUntil": "2027-01-31", "currency": "EUR", "intro": "", "terms": "Net 30",
                "sections": [{"title": "Quote", "lines": [line("Switch")]}, {"title": "Install", "lines": [line("Labour")]}],
                "options": [line("Spare")],
                "scope": {"number": 3, "sections": [{"title": "Goals", "body": "Faster"}]},
                "totals": {"oneTime": "150", "monthly": "0", "firstYear": "150"}
            }),
        );
        for want in [
            "Quote Q-7: Network refresh",
            "revision 2 · valid until 2027-01-31",
            "Switch (SKU1)",
            "Install",
            "Options",
            "Scope of work (version 3)",
            "EUR 150.00",
            "one-time",
            "Net 30",
        ] {
            assert!(markup.contains(want), "{want}: {markup}");
        }
    }

    #[test]
    fn samples_render_with_addresses() {
        let provider = json!({"name": "Acme IT", "address": "1 Main St\nLeeds", "addressLines": ["1 Main St", "Leeds"]});
        for record in [RecordKind::Invoice, RecordKind::Quote] {
            let b = of(record);
            let sample = b.sample.clone().expect("a sample");
            let ctx = json!({"record": sample, "brand": brand(), "org": crate::records::sample_org(),
                             "provider": provider, "params": {}});
            let markup =
                crate::template::render(&b.spec.template(), &BTreeMap::new(), &ctx).unwrap();
            let out = crate::render_markup(&markup, b.spec.page.setup(), &b.name)
                .unwrap_or_else(|e| panic!("{e}\n{markup}"));
            if let Ok(dir) = std::env::var("HUXLEY_REPORT_SAMPLES") {
                let doc = crate::lay_out(&markup, b.spec.page.setup(), &b.name).unwrap();
                let svg = &crate::svg::pages(&doc)[0];
                std::fs::write(format!("{dir}/sample-{}.svg", record.as_str()), svg).unwrap();
                std::fs::write(format!("{dir}/sample-{}.pdf", record.as_str()), &out.pdf).unwrap();
            }
            for want in [
                "1 Main St<br/>Leeds",
                "12 Harbour Street<br/>Suite 4",
                "Northwind Traders",
            ] {
                assert!(markup.contains(want), "{want}: {markup}");
            }
        }
        // Without addresses, there's no From or Bill to.
        let (_, markup) = render(
            RecordKind::Invoice,
            &of(RecordKind::Invoice).sample.unwrap(),
        );
        assert!(!markup.contains("Bill to"), "{markup}");
        assert!(markup.contains("Firewall licence"));
        let quote = of(RecordKind::Quote).sample.unwrap();
        assert_eq!(quote["options"].as_array().unwrap().len(), 1);
        assert_eq!(quote["sections"].as_array().unwrap().len(), 2);
        assert!(quote["lines"][1].get("unitCost").is_none());
    }

    #[test]
    fn every_record_kind_has_a_sample_that_renders() {
        // What the sample shows of each: something only it has (sc-285).
        let wants = [
            (RecordKind::PurchaseOrder, "Contoso Distribution"),
            (RecordKind::Ticket, "Updated the printer driver"),
            (RecordKind::Agreement, "Managed services 2027"),
            (RecordKind::Policy, "Report a lost device the same day."),
            (RecordKind::BusinessReview, "Quote the laptop refresh"),
        ];
        for (record, want) in wants {
            let sample = of(record)
                .sample
                .unwrap_or_else(|| panic!("{record:?}: a sample"));
            let (_, markup) = render(record, &sample);
            assert!(markup.contains(want), "{record:?}: {want}: {markup}");
        }
        // Internal notes stay out of a ticket's comments.
        let ticket = of(RecordKind::Ticket).sample.unwrap();
        let comments = ticket["comments"].as_array().unwrap();
        assert_eq!(comments.len(), 2);
        assert!(comments.iter().all(|c| c["kind"] != "internal"));
    }

    #[test]
    fn purchase_order_review_and_ticket_render() {
        let (_, markup) = render(
            RecordKind::PurchaseOrder,
            &json!({"number": 12, "vendorName": "Ingram", "shipToName": "HQ", "currency": "USD", "total": "99.5",
                   "lines": [{"name": "Cable", "sku": null, "quantity": "3", "unitCost": "33.1666", "total": "99.5"}]}),
        );
        assert!(markup.contains("Purchase order PO-12"));
        assert!(markup.contains("Ingram · deliver to HQ"));
        assert!(markup.contains("USD 33.17"));
        let (_, markup) = render(
            RecordKind::BusinessReview,
            &json!({"orgName": "Globex", "title": "Q4 review", "periodStart": "2026-10-01", "periodEnd": "2026-12-31",
                   "sections": [{"title": "Service", "columns": ["Measure", "This period"], "rows": [["Tickets opened", "12"]]}]}),
        );
        assert!(markup.contains("Globex: Q4 review"));
        assert!(markup.contains("Tickets opened"));
        let (_, markup) = render(
            RecordKind::Ticket,
            &json!({"reference": "T-5", "title": "Printer", "orgName": "Globex", "typeName": "Incident",
                   "statusName": "Open", "priority": "p3", "description": "It jams",
                   "createdAt": "2026-12-01T10:00:00Z", "resolvedAt": null,
                   "comments": [{"authorName": "Sam", "createdAt": "2026-12-02T10:00:00Z", "body": "Cleared"}]}),
        );
        assert!(markup.contains("T-5: Printer"));
        assert!(markup.contains("Cleared"));
    }

    #[test]
    fn agreement_renders_its_term_charges_and_rates() {
        let (_, markup) = render(
            RecordKind::Agreement,
            &json!({"name": "Managed services 2027", "orgName": "Globex", "kindLabel": "Managed services",
                   "currency": "USD", "notes": "Thirty days' notice.",
                   "facts": [["Starts", "2027-01-01"], ["Included", "10 hours a month"]],
                   "lines": [{"description": "Endpoint care", "productSku": "EP-1", "quantity": "25", "effectivePrice": "45", "billing": "monthly"}],
                   "rates": [{"workTypeName": null, "hourlyRate": "150"}]}),
        );
        assert!(markup.contains("Acme IT and Globex"));
        assert!(markup.contains("10 hours a month"));
        assert!(markup.contains("Endpoint care (EP-1)"));
        assert!(markup.contains("USD 150.00"));
        assert!(markup.contains("Thirty days"));
    }

    #[test]
    fn policy_renders_its_text_as_blocks() {
        let paragraphs = crate::records::markdown_paragraphs(
            "# Purpose\n\nKeep **client data** safe & private.\n\n## Rules\n\n- Use a password manager\n- Lock screens\n  1. After five minutes\n\n---\n\nQuestions go to the owner.",
        );
        let (out, markup) = render(
            RecordKind::Policy,
            &json!({"title": "Acceptable use", "orgName": "Globex", "version": 3,
                   "publishedOn": "2027-01-04", "facts": [["Owner", "Ada"], ["Category", "Security"]],
                   "paragraphs": paragraphs}),
        );
        assert_eq!(out.pages, 1);
        assert!(markup.contains("Acceptable use"), "{markup}");
        assert!(markup.contains("Globex · Version 3 · published 2027-01-04"));
        assert!(markup.contains("Keep client data safe &amp; private."));
        assert!(markup.contains("Use a password manager"));
        assert!(markup.contains("After five minutes"));
        assert!(markup.contains("Questions go to the owner."));
    }
}
