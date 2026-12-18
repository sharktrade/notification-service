pub mod config;
pub mod dispatcher;
pub mod http;
pub mod providers;

pub use dispatcher::Dispatcher;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Canal de notification. Le dispatcher route selon ce champ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Email,
    Sms,
    Webhook,
}

/// Destinataire : selon le canal, on lit `email`, `phone` ou `url`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recipient {
    pub email: Option<String>,
    pub phone: Option<String>, // format E.164, ex. "+33612345678"
    pub url: Option<String>,   // pour les webhooks (Slack, Discord, Telegram...)
    #[serde(default)]
    pub metadata: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Notification {
    pub channel: Channel,
    pub recipient: Recipient,
    pub subject: String,
    pub body: String,
    /// Texte court pour les SMS (<=160 chars) — fallback sur `body` tronqué.
    #[serde(default)]
    pub short_body: Option<String>,
    /// Criticité : influence le comportement de retry.
    #[serde(default)]
    pub priority: Priority,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
    Critical,
}

#[derive(Debug, thiserror::Error)]
pub enum NotifyError {
    #[error("configuration invalide: {0}")]
    Config(String),
    #[error("destinataire sans {0} alors que le canal l'exige")]
    MissingField(&'static str),
    #[error("erreur HTTP {status}: {body}")]
    Http { status: u16, body: String },
    #[error("erreur SMTP: {0}")]
    Smtp(#[from] lettre::transport::smtp::Error),
    #[error("erreur réseau: {0}")]
    Network(#[from] reqwest::Error),
    #[error("provider indisponible: {0}")]
    Unavailable(String),
}

pub type NotifyResult = Result<DeliveryReport, NotifyError>;

#[derive(Debug, Clone, Serialize)]
pub struct DeliveryReport {
    pub provider_id: &'static str,
    pub external_id: Option<String>,
}

/// Le trait central : chaque provider l'implémente.
/// Ajouter un provider = implémenter ce trait, aucun autre changement.
#[async_trait::async_trait]
pub trait NotificationProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn supports(&self, channel: Channel) -> bool;
    async fn send(&self, n: &Notification) -> NotifyResult;
}
