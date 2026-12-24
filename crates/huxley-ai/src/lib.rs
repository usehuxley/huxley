//! AI providers, bring your own key (design doc §10.1, ADR-031): AI
//! provider integrations, choices per step, by variable or in Settings
//! (ADR-140).

pub mod bedrock;
pub mod chat;
pub mod choice;
pub mod embed;
mod eventstream;
pub mod models;
pub mod provider;
pub mod settings;
pub mod store;
mod stream;

pub use huxley_integrations::ai::{Choice, Use};
pub use provider::{AiError, Attachment, Completion, Endpoint, ProviderKind, Request, complete};
pub use store::{Ai, Purpose};
