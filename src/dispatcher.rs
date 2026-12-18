use crate::{
    DeliveryReport, Notification, NotificationProvider, NotifyError, NotifyResult, Priority,
};
use std::time::Duration;

/// Route une notification vers les providers supportant son canal,
/// avec fallback entre providers et retry à backoff exponentiel.
pub struct Dispatcher {
    providers: Vec<Box<dyn NotificationProvider>>,
    max_attempts: u32,
    base_delay: Duration,
}

impl Default for Dispatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Dispatcher {
    pub fn new() -> Self {
        Self {
            providers: Vec::new(),
            max_attempts: 3,
            base_delay: Duration::from_millis(500),
        }
    }

    pub fn with_provider(mut self, p: impl NotificationProvider + 'static) -> Self {
        self.providers.push(Box::new(p));
        self
    }

    pub fn with_retry(mut self, max_attempts: u32, base_delay: Duration) -> Self {
        self.max_attempts = max_attempts;
        self.base_delay = base_delay;
        self
    }

    /// Route vers les providers supportant le canal ; sur erreur, essaie les
    /// providers suivants (fallback), puis réessaie avec backoff exponentiel.
    pub async fn dispatch(&self, n: &Notification) -> NotifyResult {
        let matching: Vec<_> = self
            .providers
            .iter()
            .filter(|p| p.supports(n.channel))
            .collect();
        if matching.is_empty() {
            return Err(NotifyError::Unavailable(format!(
                "aucun provider pour {:?}",
                n.channel
            )));
        }
        let attempts = match n.priority {
            Priority::Critical => self.max_attempts * 2,
            _ => self.max_attempts,
        };
        let mut last_err = None;
        for attempt in 0..attempts {
            for p in &matching {
                match p.send(n).await {
                    Ok(report) => return Ok(report),
                    Err(e) => {
                        tracing::warn!(provider = p.id(), attempt, error = %e, "échec envoi, fallback/retry");
                        last_err = Some(e);
                    }
                }
            }
            if attempt + 1 < attempts {
                let delay = self.base_delay * 2u32.pow(attempt);
                tokio::time::sleep(delay).await;
            }
        }
        Err(last_err.unwrap_or(NotifyError::Unavailable("tentatives épuisées".to_string())))
    }
}

impl DeliveryReport {
    /// Trace le rapport de livraison (à appeler côté pipeline si besoin).
    pub fn log(&self) {
        tracing::info!(provider = self.provider_id, external_id = ?self.external_id, "notification envoyée");
    }
}
