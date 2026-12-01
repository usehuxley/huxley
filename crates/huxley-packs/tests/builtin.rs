//! Built-in packs hold together: every snippet a pack's workflows read
//! (`snippet('key', …)`) ships in that pack, and every snippet it lists
//! is there. Built-in AI prompts live in snippets, so a missing one would
//! fail the workflow's AI step at run time.

use std::collections::BTreeSet;

/// The keys of `snippet('…')` calls in a workflow's text.
fn snippet_calls(text: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let mut rest = text;
    while let Some(at) = rest.find("snippet(") {
        rest = &rest[at + "snippet(".len()..];
        let quoted = rest.trim_start();
        if let Some(quote @ ('\'' | '"')) = quoted.chars().next()
            && let Some(end) = quoted[1..].find(quote)
        {
            keys.insert(quoted[1..=end].to_owned());
        }
    }
    keys
}

#[test]
fn workflows_read_only_snippets_their_pack_ships() {
    let mut prompts = 0;
    for pack in huxley_packs::builtin::list() {
        let listed: BTreeSet<String> = pack.manifest.contents.snippets.iter().cloned().collect();
        for key in &listed {
            assert!(
                pack.text(&format!("snippets/{key}.yaml")).is_some(),
                "{}: snippets/{key}.yaml is missing",
                pack.manifest.key
            );
        }
        for workflow in &pack.manifest.contents.workflows {
            let text = pack
                .text(&format!("workflows/{workflow}.yaml"))
                .unwrap_or_default();
            for key in snippet_calls(text) {
                assert!(
                    listed.contains(&key),
                    "{}: workflow {workflow} reads snippet {key:?}, which the pack doesn't ship",
                    pack.manifest.key
                );
                prompts += 1;
            }
        }
    }
    // The AI workflows' instructions: triage, insights, sentiment,
    // auto-documentation, status reports, scope and estimate.
    assert!(prompts >= 7, "{prompts} snippet calls");
}

#[test]
fn finds_snippet_calls() {
    assert_eq!(
        snippet_calls("{{ snippet('a-b', x=1) }} {{ snippet( \"c\" ) }} snippet(key)"),
        BTreeSet::from(["a-b".to_owned(), "c".to_owned()])
    );
}
