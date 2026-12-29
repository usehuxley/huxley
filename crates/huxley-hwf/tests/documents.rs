//! Reading, validating and writing HWF documents.

use std::fmt::Write as _;

use huxley_hwf::{HwfError, Step, Trigger, json_schema, parse_json, parse_yaml, to_yaml};

const EXAMPLE: &str = r#"
apiVersion: usehuxley.io/v1
kind: Workflow
metadata:
  key: onboard-user
  name: Onboard user
  tags: [m365, onboarding]
spec:
  inputs:
    type: object
    required: [firstName, lastName]
    properties:
      firstName: { type: string }
      lastName: { type: string }
  triggers:
    - type: manual
    - type: webhook
      auth: { type: hmac, secret: "{{ vars.hook_secret }}", prefix: "sha256=" }
      response: sync
      timeout: 30s
    - type: schedule
      cron: "0 7 * * 1-5"
      timezone: Europe/London
  steps:
    - id: build_upn
      type: transform
      output: "{{ (inputs.firstName ~ '.' ~ inputs.lastName) | lower }}@example.com"
    - id: create_user
      type: http.request
      with:
        method: POST
        url: https://graph.example.com/v1.0/users
        headers: { Authorization: "Bearer {{ vars.token }}" }
        body: { userPrincipalName: "{{ steps.build_upn.output }}" }
      retry: { max_attempts: 3, backoff: jitter, on: ["429", 5xx] }
      timeout: 30s
    - id: check
      type: if
      condition: "{{ steps.create_user.output.status == 201 }}"
      then:
        - id: groups
          type: foreach
          items: "{{ ['staff', 'vpn'] }}"
          as: group
          concurrency: 2
          steps:
            - id: add_group
              type: http.request
              with: { method: POST, url: "https://graph.example.com/groups/{{ group }}/members" }
      else:
        - id: give_up
          type: fail
          message: "Graph said {{ steps.create_user.output.status }}"
    - id: tell
      type: core.notify
      with: { to: "role:service-desk", title: "Created {{ steps.build_upn.output }}" }
  outputs:
    upn: "{{ steps.build_upn.output }}"
  on_error:
    - id: alert
      type: core.notify
      with: { to: [ "team:leads" ], title: "Onboarding failed", message: "{{ error.message }}" }
ui:
  nodes: { build_upn: { x: 120, y: 80 } }
"#;

fn diagnostics(yaml: &str) -> Vec<String> {
    match parse_yaml(yaml) {
        Err(HwfError::Invalid(d)) => d.into_iter().map(|d| d.to_string()).collect(),
        other => panic!("expected validation errors, got {other:?}"),
    }
}

/// A minimal valid document with `steps` replaced.
fn with_steps(steps: &str) -> String {
    format!(
        "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: w, name: W }}\nspec:\n  steps:\n{steps}"
    )
}

#[test]
fn reads_the_example() {
    let workflow = parse_yaml(EXAMPLE).unwrap();
    assert_eq!(workflow.metadata.key, "onboard-user");
    assert_eq!(workflow.spec.triggers.len(), 3);
    assert!(
        matches!(&workflow.spec.triggers[1], Trigger::Webhook(w) if w.timeout.as_deref() == Some("30s"))
    );
    let ids: Vec<_> = workflow.spec.steps.iter().map(Step::id).collect();
    assert_eq!(ids, ["build_upn", "create_user", "check", "tell"]);
    let Step::If(check) = &workflow.spec.steps[2] else {
        panic!()
    };
    assert_eq!(check.then[0].type_name(), "foreach");
    assert!(workflow.ui.is_some());
}

#[test]
fn yaml_and_json_round_trip() {
    let workflow = parse_yaml(EXAMPLE).unwrap();
    let yaml = to_yaml(&workflow);
    assert_eq!(parse_yaml(&yaml).unwrap(), workflow);
    let json = serde_json::to_string(&workflow).unwrap();
    assert_eq!(parse_json(&json).unwrap(), workflow);
    // Defaults aren't written back out.
    assert!(!yaml.contains("continue_on_error"));
}

#[test]
fn null_in_an_update_is_kept_apart_from_a_field_left_out() {
    let yaml = with_steps(
        "    - id: clear\n      type: core.ticket.update\n      with:\n        ticket_id: \"{{ inputs.id }}\"\n        project_id: null\n        assignee_user_id: ~\n    - id: company\n      type: core.company.update\n      with: { phone: null }\n",
    );
    let workflow = parse_yaml(&yaml).unwrap();
    let json = serde_json::to_value(&workflow).unwrap();
    let with = &json["spec"]["steps"][0]["with"];
    assert_eq!(with["project_id"], serde_json::Value::Null);
    assert!(with.as_object().unwrap().contains_key("project_id"));
    assert!(with.as_object().unwrap().contains_key("assignee_user_id"));
    assert!(!with.as_object().unwrap().contains_key("title"));
    let company = json["spec"]["steps"][1]["with"].as_object().unwrap();
    assert!(company.contains_key("phone") && !company.contains_key("website"));
    // And it survives being written back out.
    assert_eq!(parse_yaml(&to_yaml(&workflow)).unwrap(), workflow);
    assert_eq!(parse_json(&json.to_string()).unwrap(), workflow);
}

#[test]
fn unknown_fields_and_types_are_errors() {
    let typo =
        with_steps("    - { id: a, type: transform, output: 1, retyr: { max_attempts: 2 } }\n");
    let Err(HwfError::Parse(message)) = parse_yaml(&typo) else {
        panic!()
    };
    assert!(message.contains("retyr"), "{message}");

    let unknown = with_steps("    - { id: a, type: teleport }\n");
    let Err(HwfError::Parse(message)) = parse_yaml(&unknown) else {
        panic!()
    };
    assert!(message.contains("teleport"), "{message}");

    // YAML 1.2 booleans: `no` is not false.
    let yes_no = with_steps("    - { id: a, type: transform, output: 1, continue_on_error: no }\n");
    assert!(matches!(parse_yaml(&yes_no), Err(HwfError::Parse(_))));
}

#[test]
fn structural_problems_are_reported_with_paths() {
    let found = diagnostics(&with_steps(
        r"    - { id: a, type: transform, output: 1, timeout: 5 minutes }
    - { id: a, type: transform, output: 2 }
    - { id: Bad-Id, type: transform, output: 3, retry: { max_attempts: 1, on: [teapot] } }
    - id: loop
      type: foreach
      items: '{{ [1] }}'
      concurrency: 500
      as: steps
      steps:
        - { id: done, type: return }
        - { id: after, type: transform, output: 4 }
    - { id: p, type: parallel, branches: [ { id: only, steps: [] } ] }
    - { id: t, type: try, steps: [] }
    - { id: w, type: wait }
",
    ));
    let expected = [
        "spec.steps[0].timeout: \"5 minutes\" is not a duration",
        "spec.steps[1].id: another step is already \"a\"",
        "spec.steps[2].id: use lowercase letters",
        "spec.steps[2].retry.max_attempts: between 2 and 20",
        "spec.steps[2].retry.on[0]: \"teapot\"",
        "spec.steps[3].concurrency: between 1 and 50",
        "spec.steps[3].as: a lowercase name",
        "spec.steps[3].steps[1]: unreachable",
        "spec.steps[4].branches: a parallel step needs at least two branches",
        "spec.steps[5]: a try step needs catch or finally",
        "spec.steps[6]: set exactly one of duration or until",
    ];
    for want in expected {
        assert!(
            found.iter().any(|f| f.starts_with(want)),
            "missing {want:?} in {found:#?}"
        );
    }
    assert_eq!(found.len(), expected.len(), "{found:#?}");
}

#[test]
fn the_old_com_api_version_is_rejected() {
    let found = diagnostics(
        "apiVersion: usehuxley.com/v1\nkind: Workflow\nmetadata: { key: w, name: W }\nspec:\n  steps: []\n",
    );
    assert!(
        found.iter().any(
            |d| d.contains("apiVersion: must be \"usehuxley.io/v1\", not \"usehuxley.com/v1\"")
        ),
        "{found:#?}"
    );
}

#[test]
fn document_level_checks() {
    let found = diagnostics(
        r"apiVersion: usehuxley.io/v2
kind: Workflow
metadata: { key: Not A Key, name: ' ' }
spec:
  inputs: { type: array }
  triggers:
    - { type: schedule }
    - { type: schedule, interval: 15m, timezone: UTC }
    - { type: webhook, timeout: 10m }
  steps: []
",
    );
    let expected = [
        "apiVersion: must be \"usehuxley.io/v1\"",
        "metadata.key:",
        "metadata.name: is required",
        "spec.inputs: must be a JSON Schema",
        "spec.triggers[0]: set exactly one of cron or interval",
        "spec.triggers[1].id: another trigger is already \"schedule\"",
        "spec.triggers[1].timezone: only applies to cron",
        "spec.triggers[2].timeout: at most 5m",
        "spec.steps: a workflow needs at least one step",
    ];
    for want in expected {
        assert!(
            found.iter().any(|f| f.starts_with(want)),
            "missing {want:?} in {found:#?}"
        );
    }
    assert_eq!(found.len(), expected.len(), "{found:#?}");
}

#[test]
fn poll_triggers_list_an_action_or_read_a_feed() {
    let doc = |triggers: &str| {
        format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: w, name: W }}\nspec:\n  triggers:\n{triggers}  steps:\n    - {{ id: a, type: transform, output: 1 }}\n"
        )
    };
    let fine = parse_yaml(&doc(
        "    - { type: poll, feed: \"https://status.example/feed.xml\", interval: 15m }\n    - { id: list, type: poll, action: psa/listTickets, interval: 5m }\n",
    ))
    .unwrap();
    let Trigger::Poll(feed) = &fine.spec.triggers[0] else {
        panic!()
    };
    assert_eq!(
        feed.feed.as_deref(),
        Some("https://status.example/feed.xml")
    );
    assert_eq!(feed.action, None);

    let found = diagnostics(&doc(
        "    - { type: poll, interval: 5m }\n    - { id: both, type: poll, action: psa/list, feed: \"https://x.example/f\", interval: 5m }\n    - { id: ftp, type: poll, feed: \"ftp://x.example/f\", interval: 5m }\n    - { id: extra, type: poll, feed: \"https://x.example/f\", items: value, interval: 5m }\n",
    ));
    let expected = [
        "spec.triggers[0].action: an action",
        "spec.triggers[1].feed: set action or feed, not both",
        "spec.triggers[2].feed: an http(s) address",
        "spec.triggers[3].items: only for an action",
    ];
    for want in expected {
        assert!(
            found.iter().any(|f| f.starts_with(want)),
            "missing {want:?} in {found:#?}"
        );
    }
    assert_eq!(found.len(), expected.len(), "{found:#?}");

    // Headers: for a feed only, and credentials only from expressions.
    let fine = parse_yaml(&doc(
        "    - { type: poll, feed: \"https://x.example/f\", interval: 5m, headers: { Authorization: \"Bearer {{ secrets.feed_token }}\", Accept-Language: en } }\n",
    ))
    .unwrap();
    let Trigger::Poll(feed) = &fine.spec.triggers[0] else {
        panic!()
    };
    assert_eq!(feed.headers.len(), 2);
    let found = diagnostics(&doc(
        "    - { type: poll, action: psa/list, interval: 5m, headers: { Accept: text/xml } }\n    - { id: literal, type: poll, feed: \"https://x.example/f\", interval: 5m, headers: { Authorization: Bearer abc123, X-Api-Key: abc } }\n    - { id: name, type: poll, feed: \"https://x.example/f\", interval: 5m, headers: { \"Bad Name\": x } }\n",
    ));
    let expected = [
        "spec.triggers[0].headers: only for a feed",
        "spec.triggers[1].headers.Authorization: keep credentials in a secret variable",
        "spec.triggers[1].headers.X-Api-Key: keep credentials in a secret variable",
        "spec.triggers[2].headers.Bad Name: a header name",
    ];
    for want in expected {
        assert!(
            found.iter().any(|f| f.starts_with(want)),
            "missing {want:?} in {found:#?}"
        );
    }
    assert_eq!(found.len(), expected.len(), "{found:#?}");
}

#[test]
fn poll_triggers_can_watch_an_mcp_resource() {
    let doc = |triggers: &str| {
        format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: w, name: W }}\nspec:\n  triggers:\n{triggers}  steps:\n    - {{ id: a, type: transform, output: 1 }}\n"
        )
    };
    let fine = parse_yaml(&doc(
        "    - { type: poll, server: docs, resource: \"file:///status.json\", connection: docs-prod, interval: 10m }\n",
    ))
    .unwrap();
    let Trigger::Poll(poll) = &fine.spec.triggers[0] else {
        panic!()
    };
    assert_eq!(poll.server.as_deref(), Some("docs"));
    assert_eq!(poll.resource.as_deref(), Some("file:///status.json"));

    let found = diagnostics(&doc(
        "    - { type: poll, server: docs, interval: 5m }\n    - { id: nokey, type: poll, resource: \"file:///a\", interval: 5m }\n    - { id: bad, type: poll, server: docs, resource: \"not a uri\", interval: 5m }\n    - { id: extra, type: poll, server: docs, resource: \"file:///a\", action: psa/list, items: value, on: new_or_changed, interval: 5m }\n",
    ));
    let expected = [
        "spec.triggers[0].resource: the resource's URI",
        "spec.triggers[1].server: the MCP server's integration key",
        "spec.triggers[2].resource: a URI",
        "spec.triggers[3].action: not for an MCP resource poll",
        "spec.triggers[3].items: not for an MCP resource poll",
        "spec.triggers[3].on: not for an MCP resource poll",
    ];
    for want in expected {
        assert!(
            found.iter().any(|f| f.starts_with(want)),
            "missing {want:?} in {found:#?}"
        );
    }
    assert_eq!(found.len(), expected.len(), "{found:#?}");
}

#[test]
fn oversized_and_hostile_documents_are_refused() {
    assert!(matches!(
        parse_yaml(&"#".repeat(huxley_hwf::MAX_DOCUMENT_BYTES + 1)),
        Err(HwfError::TooLarge)
    ));
    // Alias expansion ("billion laughs") inside the free-form `ui` block is
    // bounded by the parser's budget.
    let mut bomb = with_steps("    - { id: a, type: transform, output: 1 }\n");
    bomb.push_str("ui:\n  a: &a [x,x,x,x,x,x,x,x,x,x]\n");
    for i in 0..12 {
        let prev = if i == 0 {
            "a".to_owned()
        } else {
            format!("l{}", i - 1)
        };
        let refs = vec![format!("*{prev}"); 10].join(",");
        writeln!(bomb, "  l{i}: &l{i} [{refs}]").unwrap();
    }
    let Err(HwfError::Parse(message)) = parse_yaml(&bomb) else {
        panic!("the bomb parsed")
    };
    assert!(
        message.contains("budget") || message.contains("alias"),
        "{message}"
    );
}

/// The published schema is generated from the types. Regenerate with
/// `UPDATE_SCHEMA=1 cargo test -p huxley-hwf`.
#[test]
fn published_schema_is_up_to_date() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/hwf/v1.json");
    let generated = serde_json::to_string_pretty(&json_schema()).unwrap() + "\n";
    if std::env::var_os("UPDATE_SCHEMA").is_some() {
        std::fs::create_dir_all(std::path::Path::new(path).parent().unwrap()).unwrap();
        std::fs::write(path, &generated).unwrap();
    }
    let published = std::fs::read_to_string(path).unwrap_or_default();
    assert!(
        published == generated,
        "schemas/hwf/v1.json is stale: run UPDATE_SCHEMA=1 cargo test -p huxley-hwf"
    );
    let schema = json_schema();
    assert_eq!(schema["$id"], "https://usehuxley.io/schemas/hwf/v1.json");
    // Step types are listed by their HWF names.
    let text = generated;
    for name in ["\"http.request\"", "\"core.notify\"", "\"foreach\""] {
        assert!(text.contains(name), "{name}");
    }
}

#[test]
fn script_environment_names_are_checked() {
    let ok = with_steps(
        "    - { id: a, type: script, script: greet, env: { REGION: eu }, connections: { GRAPH: msgraph/contoso } }\n",
    );
    assert!(parse_yaml(&ok).is_ok());
    let bad = with_steps(
        "    - { id: a, type: script, script: greet, env: { lower: x, HUXLEY_X: y, PATH: z, GRAPH_TOKEN: t }, \
           connections: { GRAPH: \"{{ x }}\" } }\n",
    );
    let found = diagnostics(&bad).join("\n");
    for expected in [
        "env.lower",
        "env.HUXLEY_X",
        "env.PATH",
        "env.GRAPH_TOKEN",
        "connections.GRAPH",
    ] {
        assert!(found.contains(expected), "{expected} not in {found}");
    }
}

#[test]
fn completion_handlers_are_checked_like_steps() {
    let ok = with_steps(
        "    - { id: a, type: transform, output: 1 }\n  on_error:\n    - { id: b, type: return }\n  \
         on_success:\n    - { id: c, type: transform, output: 1 }\n  on_cancel:\n    - { id: d, type: transform, output: 1 }\n  \
         finally:\n    - { id: e, type: transform, output: 1 }\n",
    );
    let workflow = parse_yaml(&ok).unwrap();
    assert_eq!(workflow.spec.finally[0].id(), "e");
    // Back out in the conventional key order.
    let yaml = huxley_hwf::yaml::to_yaml(&serde_json::to_value(&workflow).unwrap()).unwrap();
    let order: Vec<usize> = ["on_error:", "on_success:", "on_cancel:", "finally:"]
        .iter()
        .map(|k| yaml.find(k).unwrap())
        .collect();
    assert!(order.is_sorted(), "{yaml}");

    let bad = with_steps(
        "    - { id: a, type: transform, output: 1 }\n  on_success:\n    - { id: a, type: transform, output: 1 }\n  \
         on_cancel:\n    - { id: b, type: return }\n  finally:\n    - { id: c, type: if, condition: x, then: [ { id: d, type: return } ] }\n",
    );
    let found = diagnostics(&bad);
    let expected = [
        "spec.on_success[0].id: another step is already \"a\"",
        "spec.on_cancel[0]: return isn't allowed here",
        "spec.finally[0].then[0]: return isn't allowed here",
    ];
    for want in expected {
        assert!(
            found.iter().any(|f| f.starts_with(want)),
            "missing {want:?} in {found:#?}"
        );
    }
    assert_eq!(found.len(), expected.len(), "{found:#?}");
}

#[test]
fn integration_event_triggers() {
    let doc = |trigger: &str| {
        format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: w, name: W }}\nspec:\n  \
             triggers:\n    - {trigger}\n  steps:\n    - {{ id: a, type: transform, output: 1 }}\n"
        )
    };
    let ok = parse_yaml(&doc(
        "{ type: integration_event, integration: cwmanage, event: [ticket.added, ticket.*], connection: main }",
    ))
    .unwrap();
    let Trigger::IntegrationEvent(t) = &ok.spec.triggers[0] else {
        panic!("an integration_event trigger");
    };
    assert!(t.event.matches("ticket.updated"));
    assert!(!t.event.matches("company.added"));
    assert!(
        parse_yaml(&doc(
            "{ type: integration_event, integration: graph, event: \"*\" }"
        ))
        .is_ok()
    );
    let found = diagnostics(&doc(
        "{ type: integration_event, integration: Bad_Key, event: [], connection: \"no way\" }",
    ))
    .join("\n");
    for expected in [
        "spec.triggers[0].integration",
        "spec.triggers[0].event",
        "spec.triggers[0].connection",
    ] {
        assert!(found.contains(expected), "{expected} not in {found}");
    }
}

#[test]
fn ai_steps_name_integrations_and_connections_by_key() {
    let ok = with_steps(
        "    - { id: a, type: ai.prompt, with: { prompt: hi, integration: openai, connection: acme, model: gpt-5-mini } }\n\
         \x20   - { id: b, type: ai.classify, with: { text: x, labels: [a, b], model: \"{{ vars.ai_fast }}\" } }\n\
         \x20   - { id: c, type: ai.extract, with: { text: x, schema: { type: object }, connection: own } }\n",
    );
    assert!(parse_yaml(&ok).is_ok(), "{:?}", parse_yaml(&ok).err());
    let bad = with_steps(
        "    - { id: a, type: ai.prompt, with: { prompt: hi, integration: \"{{ vars.x }}\" } }\n\
         \x20   - { id: b, type: ai.classify, with: { text: x, labels: [a], integration: openai, connection: Not OK } }\n",
    );
    let found = diagnostics(&bad).join("\n");
    for expected in ["[0].with.integration", "[1].with.connection"] {
        assert!(found.contains(expected), "{expected} not in {found}");
    }
}

#[test]
fn mcp_call_steps_are_checked() {
    let ok = with_steps(
        "    - { id: a, type: mcp.call, server: vendor-docs, tool: search_docs, with: { query: \"{{ trigger.q }}\" } }\n    - { id: b, type: mcp.call, server: vendor-docs, connection: acme, tool: tickets.list, with: \"{{ trigger.args }}\" }\n",
    );
    let workflow = parse_yaml(&ok).unwrap();
    assert_eq!(workflow.spec.steps[0].type_name(), "mcp.call");
    let bad = with_steps(
        "    - { id: a, type: mcp.call, server: \"{{ x }}\", connection: Bad, tool: \"two words\", with: [1] }\n",
    );
    let found = diagnostics(&bad).join("\n");
    for expected in [
        "steps[0].server",
        "steps[0].connection",
        "steps[0].tool",
        "steps[0].with",
    ] {
        assert!(found.contains(expected), "{expected} not in {found}");
    }
}

#[test]
fn graphql_steps_name_an_api_or_a_url() {
    let ok = with_steps(
        "    - { id: a, type: graphql.request, with: { url: \"https://api.example.com/graphql\", query: \"{ viewer { login } }\" } }\n    - { id: b, type: graphql.request, api: github, connection: acme, with: { query: \"query($n: Int!) { x(n: $n) { id } }\", variables: { n: 3 } } }\n    - { id: c, type: graphql.request, api: github, with: { query: \"{ a }\" }, paginate: { style: relay, page_info: data.a.pageInfo, items: data.a.nodes } }\n",
    );
    let workflow = parse_yaml(&ok).unwrap();
    let huxley_hwf::Step::GraphqlRequest(s) = &workflow.spec.steps[1] else {
        panic!("not a graphql.request");
    };
    assert_eq!(
        (
            s.api.as_deref(),
            s.connection.as_deref(),
            s.request.url.as_str()
        ),
        (Some("github"), Some("acme"), "")
    );
    let bad = with_steps(
        "    - { id: a, type: graphql.request, with: { query: \"{ a }\" } }\n    - { id: b, type: graphql.request, api: github, with: { url: \"https://evil.example/graphql\", query: \"{ a }\" } }\n    - { id: c, type: graphql.request, api: \"{{ x }}\", connection: Bad, with: { query: \"{ a }\" } }\n    - { id: d, type: graphql.request, connection: acme, with: { url: \"https://x.example\", query: \"{ a }\" } }\n",
    );
    let found = diagnostics(&bad).join("\n");
    for expected in [
        "steps[0].with.url: is required",
        "steps[1].with.url: leave it out",
        "steps[2].api",
        "steps[2].connection",
        "steps[3].connection: only with api",
    ] {
        assert!(found.contains(expected), "{expected} not in {found}");
    }
}

/// Routing through a Huxley Agent is a connection's setting (ADR-162):
/// a step with its own URL can't ask for it, in `with` or on the step.
#[test]
fn steps_with_their_own_url_cant_route_through_an_agent() {
    for step in [
        "    - { id: a, type: graphql.request, with: { url: \"https://api.acme.local/graphql\", query: \"{ a }\", via: \"agent:0198c3a0-0000-7000-8000-000000000001\" } }\n",
        "    - { id: a, type: graphql.request, via: \"agent:0198c3a0-0000-7000-8000-000000000001\", with: { url: \"https://api.acme.local/graphql\", query: \"{ a }\" } }\n",
        "    - { id: a, type: http.request, with: { url: \"https://api.acme.local/\", via: \"site:0198c3a0-0000-7000-8000-000000000001\" } }\n",
    ] {
        let refused = parse_yaml(&with_steps(step)).unwrap_err().to_string();
        assert!(refused.contains("unknown field `via`"), "{step}: {refused}");
    }
}

#[test]
fn graphql_subscriptions_are_bounded() {
    let ok = with_steps(
        "    - { id: a, type: graphql.request, api: github, with: { query: \"subscription { a }\", subscription: { events: 10, seconds: 60, init: { token: x } } } }\n    - { id: b, type: graphql.request, with: { url: \"wss://x.example/graphql\", query: \"subscription { a }\", subscription: {} } }\n",
    );
    parse_yaml(&ok).unwrap();
    let bad = with_steps(
        "    - { id: a, type: graphql.request, api: github, with: { query: \"subscription { a }\", subscription: { events: 0, seconds: 121, init: 3 } } }\n    - { id: b, type: graphql.request, api: github, with: { query: \"subscription { a }\", subscription: { events: 1001 } }, paginate: { style: relay, page_info: data.a.pageInfo, items: data.a.nodes } }\n",
    );
    let found = diagnostics(&bad).join("\n");
    for expected in [
        "steps[0].with.subscription.events: 1 to 1000",
        "steps[0].with.subscription.seconds: 1 to 120",
        "steps[0].with.subscription.init: an object",
        "steps[1].with.subscription.events",
        "steps[1].paginate: a subscription collects events",
    ] {
        assert!(found.contains(expected), "{expected} not in {found}");
    }
}

#[test]
fn storage_steps_are_checked() {
    let ok = with_steps(
        "    - { id: a, type: storage.list, storage: backups }\n    - { id: b, type: storage.put, storage: backups, connection: acme, with: { key: \"x/{{ run.id }}.txt\", text: hi, overwrite: false } }\n    - { id: c, type: storage.get, storage: backups, with: { key: k, as: json, max_bytes: 1024 } }\n    - { id: d, type: storage.presign, storage: backups, with: { key: k, method: put, expires: 2h } }\n    - { id: e, type: storage.copy, storage: backups, with: { key: a, to_key: b } }\n    - { id: f, type: storage.head, storage: backups, with: { key: k } }\n    - { id: g, type: storage.delete, storage: backups, with: { key: k } }\n    - { id: h, type: storage.list, storage: backups, with: { limit: \"{{ inputs.n }}\" } }\n    - { id: i, type: storage.put, storage: backups, with: { key: big.zip, from_url: \"{{ steps.d.output.url }}\", headers: { x-a: b } } }\n",
    );
    let workflow = parse_yaml(&ok).unwrap();
    assert_eq!(workflow.spec.steps[1].type_name(), "storage.put");
    assert_eq!(
        workflow.spec.steps[1].storage_target(),
        Some(("backups", Some("acme")))
    );
    let bad = with_steps(
        "    - { id: a, type: storage.put, storage: \"{{ x }}\", connection: Bad, with: { key: k, text: a, json: 1 } }\n    - { id: b, type: storage.get, storage: s, with: { key: k, as: xml, max_bytes: 999999999 } }\n    - { id: c, type: storage.presign, storage: s, with: { key: k, method: post, expires: 8d } }\n    - { id: d, type: storage.list, storage: s, with: { limit: 0 } }\n    - { id: e, type: storage.put, storage: s, with: { key: k, text: a, from_url: \"https://x\" } }\n    - { id: f, type: storage.put, storage: s, with: { key: k, text: a, headers: {} } }\n    - { id: g, type: storage.put, storage: s, with: { key: k, from_url: ftp://x } }\n",
    );
    let found = diagnostics(&bad).join("\n");
    for expected in [
        "steps[0].storage",
        "steps[0].connection",
        "steps[0].with",
        "steps[1].with.as",
        "steps[1].with.max_bytes",
        "steps[2].with.method",
        "steps[2].with.expires",
        "steps[3].with.limit",
        "steps[4].with",
        "steps[5].with.headers",
        "steps[6].with.from_url",
    ] {
        assert!(found.contains(expected), "{expected} not in {found}");
    }
    // Unknown fields are refused, as for every step.
    assert!(
        parse_yaml(&with_steps(
            "    - { id: a, type: storage.head, storage: s, with: { key: k, nope: 1 } }\n"
        ))
        .is_err()
    );
}

#[test]
fn mcp_calls_read_resources_and_get_prompts() {
    let ok = with_steps(
        "    - { id: a, type: mcp.call, server: docs, resource: \"docs://guides/{{ inputs.guide }}\" }\n    - { id: b, type: mcp.call, server: docs, prompt: triage, with: { subject: \"{{ trigger.subject }}\" } }\n",
    );
    parse_yaml(&ok).unwrap();
    let bad = with_steps(
        "    - { id: a, type: mcp.call, server: docs }\n    - { id: b, type: mcp.call, server: docs, tool: t, prompt: p }\n    - { id: c, type: mcp.call, server: docs, resource: \"docs://x\", with: { a: 1 } }\n    - { id: d, type: mcp.call, server: docs, prompt: \"{{ x }}\" }\n    - { id: e, type: mcp.call, server: docs, resource: \" \" }\n",
    );
    let found = diagnostics(&bad).join("\n");
    for expected in [
        "steps[0]: exactly one of",
        "steps[1]: exactly one of",
        "steps[2].with",
        "steps[3].prompt",
        "steps[4].resource",
    ] {
        assert!(found.contains(expected), "{expected} not in {found}");
    }
}

#[test]
fn sql_steps_take_fixed_sql_and_parameters() {
    let ok = with_steps(
        "    - { id: a, type: sql.query, database: erp, sql: \"SELECT * FROM t WHERE id = $1\", params: [\"{{ trigger.id }}\"], max_rows: 50 }\n    - { id: b, type: sql.execute, database: erp, connection: acme-erp, sql: \"DELETE FROM t WHERE id = ?\", params: [1] }\n",
    );
    let workflow = parse_yaml(&ok).unwrap();
    assert_eq!(workflow.spec.steps[0].type_name(), "sql.query");
    assert_eq!(workflow.spec.steps[1].type_name(), "sql.execute");
    let target = workflow.spec.steps[1].database_target().unwrap();
    assert_eq!((target.1, target.2), ("erp", Some("acme-erp")));
    let bad = with_steps(
        "    - { id: a, type: sql.query, database: \"{{ x }}\", connection: Bad, sql: \"SELECT '{{ trigger.name }}'\", max_rows: 0 }\n    - { id: b, type: sql.execute, database: erp, sql: \" \" }\n",
    );
    let found = diagnostics(&bad).join("\n");
    for expected in [
        "steps[0].database",
        "steps[0].connection",
        "steps[0].sql: SQL can't contain expressions",
        "steps[0].max_rows",
        "steps[1].sql",
    ] {
        assert!(found.contains(expected), "{expected} not in {found}");
    }
    // sql.execute has no rows to cap.
    let extra = with_steps(
        "    - { id: c, type: sql.execute, database: erp, sql: \"DELETE FROM t\", max_rows: 5 }\n",
    );
    assert!(parse_yaml(&extra).is_err());
}

#[test]
fn redis_steps_take_an_allowlisted_command() {
    let ok = with_steps(
        "    - { id: a, type: redis.command, database: cache, command: SET, args: [\"t:{{ trigger.id }}\", 1, EX, 60] }\n    - { id: b, type: redis.command, database: cache, connection: acme, command: hgetall, args: [h] }\n",
    );
    let workflow = parse_yaml(&ok).unwrap();
    assert_eq!(workflow.spec.steps[0].type_name(), "redis.command");
    let bad = with_steps(
        "    - { id: a, type: redis.command, database: \"{{ x }}\", command: FLUSHALL }\n    - { id: b, type: redis.command, database: cache, command: \"{{ trigger.command }}\" }\n",
    );
    let found = diagnostics(&bad).join("\n");
    for expected in ["steps[0].database", "steps[0].command", "steps[1].command"] {
        assert!(found.contains(expected), "{expected} not in {found}");
    }
}

#[test]
fn nosql_steps_name_a_collection_and_take_their_fields() {
    let ok = with_steps(
        "    - { id: a, type: nosql.find, database: crm, collection: customers, with: { filter: { email: \"{{ trigger.email }}\" }, limit: 10 } }\n    - { id: b, type: nosql.insert, database: crm, collection: notes, with: { document: { text: hi } } }\n    - { id: c, type: nosql.update, database: crm, collection: notes, with: { id: \"{{ steps.b.output.inserted_id }}\", update: { $set: { done: true } } } }\n",
    );
    let workflow = parse_yaml(&ok).unwrap();
    assert_eq!(workflow.spec.steps[0].type_name(), "nosql.find");
    let bad = with_steps(
        "    - { id: a, type: nosql.find, database: crm, collection: \"{{ x }}\", with: { where: 1, limit: 0 } }\n    - { id: b, type: nosql.update, database: crm, collection: c, with: { filter: {} } }\n    - { id: c, type: nosql.insert, database: crm, collection: c, with: {} }\n",
    );
    let found = diagnostics(&bad).join("\n");
    for expected in [
        "steps[0].collection",
        "steps[0].with.where",
        "steps[0].with.limit",
        "steps[1].with.update",
        "steps[2].with",
    ] {
        assert!(found.contains(expected), "{expected} not in {found}");
    }
}
