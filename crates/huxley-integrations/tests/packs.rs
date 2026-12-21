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
                }
            }
        }
    }
    assert_eq!(
        seen, 6,
        "msgraph, slack, cwautomate, immybot, quickbooks, xero"
    );
    assert_eq!(with_events, ["msgraph"]);
}
