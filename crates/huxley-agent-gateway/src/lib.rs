//! The Huxley agent gateway (design §6.10.5, ADR-117, ADR-123).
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
//! - [`run`]: the gateway process, and the server's upkeep (CA, events).

pub mod ca;
pub mod client;
pub mod registry;
pub mod run;
pub mod service;
pub mod tls;

pub mod proto {
    #![allow(clippy::all, clippy::pedantic, clippy::nursery)]
    tonic::include_proto!("huxley.agent.v1");
}
