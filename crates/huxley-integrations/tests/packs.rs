//! The integration packs Huxley publishes to the registry (`packs/` at the
//! repository root): every spec imports cleanly, and every overlay is
//! valid and names real actions.

use std::path::{Path, PathBuf};

fn packs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs")
}

#[test]
fn every_published_integration_imports_with_its_overlay() {
    let mut seen = 0;
    let mut with_events = Vec::new();
    for pack in std::fs::read_dir(packs()).unwrap() {
        let dir = pack.unwrap().path().join("integrations");
        if !dir.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(&dir).unwrap() {
            let path = file.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let Some(key) = name.strip_suffix(".yaml") else {
                continue;
            };
            seen += 1;
            let text = std::fs::read_to_string(&path).unwrap();
            let spec = huxley_integrations::parse(&text).unwrap_or_else(|e| panic!("{key}: {e}"));
            let imported =
                huxley_integrations::import_value(spec).unwrap_or_else(|e| panic!("{key}: {e}"));
            assert!(
                imported.warnings.is_empty(),
                "{key}: {:?}",
                imported.warnings
            );
            let definition = imported.definition;
            assert_ne!(definition.actions.len(), 0, "{key}");
            let overlay_path = dir.join(format!("{key}.overlay.json"));
            if overlay_path.is_file() {
                let overlay: huxley_integrations::overlay::Overlay =
                    serde_json::from_str(&std::fs::read_to_string(&overlay_path).unwrap()).unwrap();
                assert_eq!(overlay.clone().checked().unwrap(), overlay, "{key}");
                for action in overlay.actions.keys() {
                    assert!(
                        definition.actions.iter().any(|a| a.key == *action),
                        "{key}: {action}"
                    );
                }
                // Events (ADR-129) whose subscription calls the spec's actions.
                if let Some(events) = &overlay.events {
                    events
                        .check(&definition)
                        .unwrap_or_else(|e| panic!("{key} events: {e:?}"));
                    with_events.push(key.to_owned());
                    if key == "cwmanage" {
                        connectwise_callbacks_cover_every_record(events);
                    }
                }
            }
        }
    }
    assert_eq!(
        seen, 10,
        "msgraph, slack, cwautomate, cwmanage, immybot, quickbooks, xero, unifi, meraki, googleworkspace"
    );
    with_events.sort();
    assert_eq!(with_events, ["cwmanage", "msgraph"]);
}

/// `ConnectWise` PSA callbacks with level `Owner` and objectId 1 cover every
/// record of their type (its developer guide; sc-80), and each record
/// type's events share one callback.
fn connectwise_callbacks_cover_every_record(events: &huxley_integrations::events::Events) {
    assert!(events.dedupe.is_none(), "callbacks carry no delivery id");
    let mut record_types = std::collections::BTreeSet::new();
    for t in &events.types {
        let params = t.params.as_ref().unwrap_or_else(|| panic!("{}", t.name));
        assert_eq!(params["level"], "Owner", "{}", t.name);
        assert_eq!(params["objectId"], 1, "{}", t.name);
        let record = params["type"].as_str().unwrap().to_lowercase();
        assert!(t.name.starts_with(&format!("{record}.")), "{}", t.name);
        record_types.insert(record);
    }
    assert_eq!(
        record_types.into_iter().collect::<Vec<_>>(),
        ["company", "configuration", "contact", "ticket"]
    );
}
