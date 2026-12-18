use crate::{
    Channel, DeliveryReport, Notification, NotificationProvider, NotifyError, NotifyResult,
};
use async_trait::async_trait;
use lettre::AsyncTransport;
// ---------------------------------------------------------------------------
// Email
// ---------------------------------------------------------------------------

/// SMTP direct (Postfix local, Gmail, OVH...) via `lettre`.
pub struct SmtpEmailProvider {
    client: lettre::AsyncSmtpTransport<lettre::Tokio1Executor>,
    from: String,
}

impl SmtpEmailProvider {
    pub fn new(
        host: &str,
        port: u16,
        from: &str,
        credentials: Option<(String, String)>,
    ) -> Result<Self, NotifyError> {
        let mut builder = lettre::AsyncSmtpTransport::<lettre::Tokio1Executor>::relay(host)
            .map_err(|e| NotifyError::Config(e.to_string()))?
            .port(port);
        if let Some((user, pass)) = credentials {
            builder = builder.credentials(
                lettre::transport::smtp::authentication::Credentials::new(user, pass),
            );
        }
        Ok(Self {
            client: builder.build(),
            from: from.to_string(),
        })
    }
}

#[async_trait]
impl NotificationProvider for SmtpEmailProvider {
    fn id(&self) -> &'static str {
        "smtp"
    }
    fn supports(&self, channel: Channel) -> bool {
        channel == Channel::Email
    }

    async fn send(&self, n: &Notification) -> NotifyResult {
        let to = n
            .recipient
            .email
            .as_deref()
            .ok_or(NotifyError::MissingField("email"))?;
            let email = lettre::Message::builder()
            .from(
              self.from
              .parse::<lettre::message::Mailbox>()
              .map_err(|e| NotifyError::Config(e.to_string()))?,
            )
            .to(to.parse::<lettre::message::Mailbox>().map_err(|e| NotifyError::Config(e.to_string()))?)
            .subject(&n.subject)
            .body(n.body.clone())
            .map_err(|e| NotifyError::Config(e.to_string()))?;
        self.client.send(email).await?;
        Ok(DeliveryReport {
            provider_id: "smtp",
            external_id: None,
        })
    }
}

/// SendGrid (pattern réutilisable pour Mailgun / Postmark / Mailjet :
/// seule la construction du payload dans `send` change).
pub struct SendGridProvider {
    http: reqwest::Client,
    api_key: String,
    from: String,
}

impl SendGridProvider {
    pub fn new(api_key: &str, from: &str) -> Self {
        Self {
            http: reqwest::Client::new(),
            api_key: api_key.into(),
            from: from.into(),
        }
    }
}

#[async_trait]
impl NotificationProvider for SendGridProvider {
    fn id(&self) -> &'static str {
        "sendgrid"
    }
    fn supports(&self, channel: Channel) -> bool {
        channel == Channel::Email
    }

    async fn send(&self, n: &Notification) -> NotifyResult {
        let to = n
            .recipient
            .email
            .as_deref()
            .ok_or(NotifyError::MissingField("email"))?;
        let payload = serde_json::json!({
            "personalizations": [{ "to": [{ "email": to }], "subject": &n.subject }],
            "from": { "email": self.from },
            "content": [{ "type": "text/plain", "value": &n.body }]
        });
        let resp = self
            .http
            .post("https://api.sendgrid.com/v3/mail/send")
            .bearer_auth(&self.api_key)
            .json(&payload)
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            return Err(NotifyError::Http {
                status: status.as_u16(),
                body: resp.text().await.unwrap_or_default(),
            });
        }
        Ok(DeliveryReport {
            provider_id: "sendgrid",
            external_id: None,
        })
    }
}

// ---------------------------------------------------------------------------
// SMS
// ---------------------------------------------------------------------------

/// Twilio : POST form-encoded sur /Messages.json.
pub struct TwilioSmsProvider {
    http: reqwest::Client,
    endpoint: String, // https://api.twilio.com/2010-04-01/Accounts/{SID}/Messages.json
    auth: (String, String),
    from: String,
}

impl TwilioSmsProvider {
    pub fn new(account_sid: &str, auth_token: &str, from: &str) -> Self {
        Self {
            http: reqwest::Client::new(),
            endpoint: format!(
                "https://api.twilio.com/2010-04-01/Accounts/{account_sid}/Messages.json"
            ),
            auth: (account_sid.to_string(), auth_token.to_string()),
            from: from.to_string(),
        }
    }
}

#[async_trait]
impl NotificationProvider for TwilioSmsProvider {
    fn id(&self) -> &'static str {
        "twilio"
    }
    fn supports(&self, channel: Channel) -> bool {
        channel == Channel::Sms
    }

    async fn send(&self, n: &Notification) -> NotifyResult {
        let to = n
            .recipient
            .phone
            .as_deref()
            .ok_or(NotifyError::MissingField("phone"))?;
        let text = n
            .short_body
            .clone()
            .unwrap_or_else(|| truncate_sms(&n.body));
        let params = [
            ("To", to),
            ("From", self.from.as_str()),
            ("Body", text.as_str()),
        ];
        let resp = self
            .http
            .post(&self.endpoint)
            .basic_auth(&self.auth.0, Some(&self.auth.1))
            .form(&params)
            .send()
            .await?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(NotifyError::Http {
                status: status.as_u16(),
                body,
            });
        }
        let sid = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v.get("sid").and_then(|s| s.as_str().map(String::from)));
        Ok(DeliveryReport {
            provider_id: "twilio",
            external_id: sid,
        })
    }
}

/// OVH SMS (API telecom OVH).
pub struct OvhSmsProvider {
    http: reqwest::Client,
    endpoint: String,
    token: String,
    sender: String,
}

impl OvhSmsProvider {
    pub fn new(endpoint: &str, token: &str, sender: &str) -> Self {
        Self {
            http: reqwest::Client::new(),
            endpoint: endpoint.into(),
            token: token.into(),
            sender: sender.into(),
        }
    }
}

#[async_trait]
impl NotificationProvider for OvhSmsProvider {
    fn id(&self) -> &'static str {
        "ovh-sms"
    }
    fn supports(&self, channel: Channel) -> bool {
        channel == Channel::Sms
    }

    async fn send(&self, n: &Notification) -> NotifyResult {
        let to = n
            .recipient
            .phone
            .as_deref()
            .ok_or(NotifyError::MissingField("phone"))?;
        let text = n
            .short_body
            .clone()
            .unwrap_or_else(|| truncate_sms(&n.body));
        let payload = serde_json::json!({
            "receivers": [to], "sender": self.sender, "message": text
        });
        let resp = self
            .http
            .post(&self.endpoint)
            .header("X-Ovh-Session", &self.token)
            .json(&payload)
            .send()
            .await?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(NotifyError::Http {
                status: status.as_u16(),
                body,
            });
        }
        Ok(DeliveryReport {
            provider_id: "ovh-sms",
            external_id: None,
        })
    }
}

fn truncate_sms(body: &str) -> String {
    let mut s: String = body.chars().take(150).collect();
    s.push('…');
    s
}

// ---------------------------------------------------------------------------
// Webhooks génériques (Slack, Telegram, Discord, n8n, Gotify…)
// ---------------------------------------------------------------------------

pub struct WebhookProvider {
    id: &'static str,
    http: reqwest::Client,
    /// Endpoint fixe (ex. API Telegram). Si None, on lit recipient.url.
    endpoint: Option<String>,
    /// Construit le payload JSON à partir de la notification.
    payload_builder: Box<dyn Fn(&Notification) -> serde_json::Value + Send + Sync>,
}

impl WebhookProvider {
    /// Slack incoming webhook. `default_url` : utilisé si la notification
    /// ne porte pas son propre webhook (vient de la config).
    pub fn slack(default_url: Option<String>) -> Self {
        Self {
            id: "slack",
            http: reqwest::Client::new(),
            endpoint: default_url,
            payload_builder: Box::new(|n| {
                serde_json::json!({
                    "text": format!("*{}*\n{}", n.subject, n.body)
                })
            }),
        }
    }

    /// Telegram bot (chat_id : recipient.metadata["chat_id"] > recipient.url
    /// > `default_chat_id` venant de la config).
    pub fn telegram(token: &str, default_chat_id: Option<String>) -> Self {
        Self {
            id: "telegram",
            http: reqwest::Client::new(),
            endpoint: Some(format!("https://api.telegram.org/bot{token}/sendMessage")),
            payload_builder: Box::new(move |n| {
                let chat_id = n
                    .recipient
                    .metadata
                    .get("chat_id")
                    .cloned()
                    .or_else(|| n.recipient.url.clone())
                    .or_else(|| default_chat_id.clone())
                    .unwrap_or_default();
                serde_json::json!({ "chat_id": chat_id, "text": format!("{}\n{}", n.subject, n.body) })
            }),
        }
    }
}

#[async_trait]
impl NotificationProvider for WebhookProvider {
    fn id(&self) -> &'static str {
        self.id
    }
    fn supports(&self, channel: Channel) -> bool {
        channel == Channel::Webhook
    }

    async fn send(&self, n: &Notification) -> NotifyResult {
        let target = self
            .endpoint
            .as_deref()
            .or_else(|| n.recipient.url.as_deref())
            .or_else(|| n.recipient.metadata.get("url").map(String::as_str))
            .ok_or(NotifyError::MissingField("url"))?;
        let resp = self
            .http
            .post(target)
            .json(&(*self.payload_builder)(n))
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            return Err(NotifyError::Http {
                status: status.as_u16(),
                body: String::new(),
            });
        }
        Ok(DeliveryReport {
            provider_id: self.id,
            external_id: None,
        })
    }
}
