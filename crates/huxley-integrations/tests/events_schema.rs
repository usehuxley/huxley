//! The published JSON Schema for integration event declarations (ADR-129)
//! is generated from the types. Regenerate with
//! `UPDATE_SCHEMA=1 cargo test -p huxley-integrations --test events_schema`.

#[test]
fn published_schema_is_up_to_date() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../schemas/integration-events/v1.json"
    );
    let generated =
        serde_json::to_string_pretty(&huxley_integrations::events::json_schema()).unwrap() + "\n";
    if std::env::var_os("UPDATE_SCHEMA").is_some() {
        std::fs::create_dir_all(std::path::Path::new(path).parent().unwrap()).unwrap();
        std::fs::write(path, &generated).unwrap();
    }
    let published = std::fs::read_to_string(path).unwrap_or_default();
    assert!(
        published == generated,
        "schemas/integration-events/v1.json is stale: run \
         UPDATE_SCHEMA=1 cargo test -p huxley-integrations --test events_schema"
    );
    for name in ["\"client_state\"", "\"keyUrl\"", "\"handshake\""] {
        assert!(generated.contains(name), "{name}");
    }
}
