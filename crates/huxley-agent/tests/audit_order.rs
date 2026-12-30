//! The core appends a change's audit line before it saves `state.json`
//! (sc-411): another process reading the two files never sees a change in
//! the state that the log doesn't have yet, and a crash between the two
//! can't lose a kept change's line.

use huxley_agent::config::AgentConfig;
use huxley_agent::core::Core;
use huxley_agent::identity::Hardware;
use huxley_agent::ipc::{Phase, Request, Response};

fn config(dir: &std::path::Path) -> AgentConfig {
    let ca = rcgen::generate_simple_self_signed(vec!["localhost".into()])
        .unwrap()
        .cert
        .pem();
    AgentConfig::parse(&format!(
        "gateway = \"127.0.0.1:1\"\nserver_name = \"localhost\"\nenrollment_token = \"t\"\n\
         ceiling = \"inventory\"\nstate_dir = \"{}\"\nsocket = \"{}\"\nca_pem = \"\"\"\n{ca}\"\"\"\n",
        dir.join("state").display(),
        dir.join("run/core.sock").display(),
    ))
    .unwrap()
}

/// The audit log's lines, parsed.
fn lines(path: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[tokio::test]
async fn the_audit_line_is_written_before_the_state_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let none: Hardware = Box::new(|| Ok(None));
    let core = Core::open_with_hardware(config(dir.path()), &none).unwrap();
    let state_dir = dir.path().join("state");
    let log_path = state_dir.join("audit.log");

    // Saving fails (the temporary file the state is written through can't
    // be made): the line is in the log already, so nothing that reads the
    // state file can be ahead of the log.
    let blocker = state_dir.join("state.tmp");
    std::fs::create_dir(&blocker).unwrap();
    let response = core
        .handle(Request::StatusChanged {
            status: "quarantined".into(),
        })
        .await;
    assert!(matches!(response, Response::Error { .. }), "{response:?}");
    let last = lines(&log_path).pop().unwrap();
    assert_eq!(last["kind"], "status.changed");
    assert_eq!(last["detail"]["to"], "quarantined");
    let on_disk: serde_json::Value =
        serde_json::from_slice(&std::fs::read(state_dir.join("state.json")).unwrap()).unwrap();
    assert_ne!(on_disk["status"], "quarantined");

    // Once the state can be saved again, the next change is in both.
    std::fs::remove_dir(&blocker).unwrap();
    let response = core
        .handle(Request::PushedRelays {
            relays: vec!["relay.example.com:443".into()],
        })
        .await;
    assert!(matches!(response, Response::Ok), "{response:?}");
    let last = lines(&log_path).pop().unwrap();
    assert_eq!(last["kind"], "relays.pushed");
    let on_disk: serde_json::Value =
        serde_json::from_slice(&std::fs::read(state_dir.join("state.json")).unwrap()).unwrap();
    assert_eq!(on_disk["pushed_relays"][0], "relay.example.com:443");
    // The status that couldn't be saved wasn't kept in memory either, so
    // the next save didn't write it (sc-421).
    assert_ne!(on_disk["status"], "quarantined");
    assert_eq!(huxley_agent::audit::verify(&log_path).unwrap(), 3);
}

/// The phase the core reports.
async fn phase(core: &Core) -> Phase {
    match core.handle(Request::Hello).await {
        Response::Hello { phase, .. } => phase,
        other => panic!("{other:?}"),
    }
}

/// A change whose save fails isn't kept in memory (sc-421): the core goes
/// on with what `state.json` has, a later save doesn't write the change,
/// and the change sent again is applied, not taken as already there.
#[tokio::test]
async fn a_change_that_cant_be_saved_isnt_kept() {
    let dir = tempfile::tempdir().unwrap();
    let none: Hardware = Box::new(|| Ok(None));
    let core = Core::open_with_hardware(config(dir.path()), &none).unwrap();
    let state_dir = dir.path().join("state");
    let on_disk = || -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(state_dir.join("state.json")).unwrap()).unwrap()
    };
    let enrolled = core
        .handle(Request::Enrolled {
            device_id: uuid::Uuid::new_v4(),
            poll_secret: "secret".into(),
            status: "pending".into(),
        })
        .await;
    assert!(matches!(enrolled, Response::Ok), "{enrolled:?}");
    assert_eq!(phase(&core).await, Phase::Pending);

    let blocker = state_dir.join("state.tmp");
    std::fs::create_dir(&blocker).unwrap();
    let revoked = Request::StatusChanged {
        status: "revoked".into(),
    };
    let response = core.handle(revoked.clone()).await;
    assert!(matches!(response, Response::Error { .. }), "{response:?}");
    assert_eq!(phase(&core).await, Phase::Pending);
    assert_eq!(on_disk()["status"], "pending");
    // Pushed relays can't be saved either: none are held.
    let relays = Request::PushedRelays {
        relays: vec!["relay.example.com:443".into()],
    };
    let response = core.handle(relays.clone()).await;
    assert!(matches!(response, Response::Error { .. }), "{response:?}");
    assert!(
        on_disk()["pushed_relays"]
            .as_array()
            .is_none_or(Vec::is_empty)
    );

    // Saving works again: another change doesn't take the lost one with
    // it, and each one sent again is applied.
    std::fs::remove_dir(&blocker).unwrap();
    let response = core.handle(relays).await;
    assert!(matches!(response, Response::Ok), "{response:?}");
    assert_eq!(on_disk()["pushed_relays"][0], "relay.example.com:443");
    assert_eq!(on_disk()["status"], "pending");
    assert_eq!(phase(&core).await, Phase::Pending);
    let response = core.handle(revoked).await;
    assert!(matches!(response, Response::Ok), "{response:?}");
    assert_eq!(on_disk()["status"], "revoked");
    assert_eq!(phase(&core).await, Phase::Stopped);
}
