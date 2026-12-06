//! The agent ↔ gateway protocol (`proto/agent.proto`) and the agent's side
//! of the connection: TLS 1.3 with X25519MLKEM768 as the only key exchange
//! (design §6.10.3.8, ADR-123). Kept free of server dependencies so the
//! endpoint agent links only what it needs.

pub mod client;
pub mod tls;

/// The largest message either side accepts.
pub const MAX_MESSAGE_BYTES: usize = 64 * 1024;

pub mod proto {
    #![allow(clippy::all, clippy::pedantic, clippy::nursery)]
    tonic::include_proto!("huxley.agent.v1");
}
