//! AI providers, bring your own key (design doc §10.1, ADR-031): AI
//! provider integrations, choices per step, by variable or in Settings
//! (ADR-140).

pub mod aws;
pub mod bedrock;
pub mod budget;
pub mod chat;
pub mod choice;
pub mod embed;
mod eventstream;
pub mod models;
pub mod provider;
pub mod settings;
pub mod store;
mod stream;

pub use aws::AwsConfig;
pub use huxley_integrations::ai::{Choice, Use};
pub use provider::{AiError, Attachment, Completion, Endpoint, ProviderKind, Request, complete};

/// AI settings for the server (`[engine.ai]`, or `HUXLEY_ENGINE__AI__*`).
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct AiConfig {
    /// AWS credentials for Amazon Bedrock connections.
    pub aws: AwsConfig,
}
pub use store::{Ai, Purpose};
