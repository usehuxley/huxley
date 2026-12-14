//! `huxley pack` end to end: keygen, build (every content folder), index.

use std::path::PathBuf;

use huxley_pack_cli::{PackCommand, run};
use huxley_packs::{Pack, Trust};

/// A fresh, empty folder under the system temp dir.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "huxley-pack-cli-{name}-{}-{:?}",
        std::process::id(),
        std::time::SystemTime::now()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: PathBuf, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn builds_every_content_folder_and_indexes_it() {
    let dir = scratch("build");
    let src = dir.join("hello");
    write(
        src.join("pack.yaml"),
        "apiVersion: usehuxley.io/v1\nkind: Pack\nkey: contoso/hello\nname: Hello\n\
         version: 1.0.0\npublisher: Contoso\ndescription: Hi.\n\
         contents:\n  snippets: [greeting]\n  standards: [hello-standards]\n",
    );
    write(
        src.join("snippets/greeting.yaml"),
        "apiVersion: usehuxley.io/v1\nkind: Snippet\nmetadata:\n  key: greeting\n  name: Greeting\n\
         spec:\n  format: markdown\n  content: Hi\n",
    );
    write(
        src.join("standards/hello-standards.json"),
        r#"{"standards":[{"key":"hello.daily","category":"Hello","question":"Daily?","priority":"low"}]}"#,
    );

    let key = dir.join("contoso.key");
    run(PackCommand::Keygen { out: key.clone() }).unwrap();
    let registry = dir.join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let out = registry.join("hello-1.0.0.hxpack");
    run(PackCommand::Build {
        dir: src,
        out: out.clone(),
        key: Some(key.clone()),
    })
    .unwrap();

    let pack = Pack::read(&std::fs::read(&out).unwrap()).unwrap();
    assert!(pack.files().contains_key("snippets/greeting.yaml"));
    assert!(pack.files().contains_key("standards/hello-standards.json"));
    assert!(matches!(pack.trust(&[]), Trust::UnknownSigner { .. }));

    run(PackCommand::Index {
        dir: registry.clone(),
        base_url: "https://packs.example.com".into(),
        name: "Example".into(),
        key: Some(key),
    })
    .unwrap();
    let index: serde_json::Value =
        serde_json::from_slice(&std::fs::read(registry.join("index.json")).unwrap()).unwrap();
    assert_eq!(index["packs"][0]["key"], "contoso/hello");
    assert!(registry.join("index.json.sig").exists());

    std::fs::remove_dir_all(dir).unwrap();
}
