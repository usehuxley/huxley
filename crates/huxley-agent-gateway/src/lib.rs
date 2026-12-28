//! The Huxley Agent gateway (design §6.10.5, ADR-117, ADR-123).
//!
//! A separate service from the API: in many installs it's the only
//! internet-facing part besides the web app. It speaks only the agent
//! protocol (`proto/agent.proto`), with TLS 1.3 and post-quantum key
//! exchange only, and reaches the database through its own role, which
//! covers the agent tables and nothing else.
//!
//! - [`ca`]: the agent CA's X.509 work (P-384, separate from runners').
//! - [`registry`]: tokens, devices, enrolment, identification, renewal.
//! - [`tls`]: the post-quantum-only rustls configurations.
//! - [`service`]: the gRPC service and the listener.
//! - [`client`]: the agent's side of the connection.
//! - [`cmdb_sync`]: device inventory into CMDB assets (server side).
//! - [`run`]: the gateway process, and the server's upkeep (CA, events).

pub mod adhoc;
pub mod approvals;
pub mod bindings;
pub mod ca;
pub mod cmdb_sync;
pub mod controls;
pub mod dispatch;
pub mod evidence;
pub mod policy;
pub mod registry;
pub mod run;
pub mod scans;
pub mod service;
pub mod standing;
pub mod tasks;
pub mod tls;
pub mod tunnel_allowlists;
pub mod tunnel_state;
pub mod tunnels;
pub mod updates;

pub use huxley_agent_proto::{client, proto};
