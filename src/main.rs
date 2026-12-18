use notification_service::Notification;
use notification_service::config::Config;
use notification_service::dispatcher::Dispatcher;
use notification_service::http;
use notification_service::providers::{
    OvhSmsProvider, SendGridProvider, SmtpEmailProvider, TwilioSmsProvider, WebhookProvider,
};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

/// Point d'entrée : charge config.toml (argument CLI, CONFIG_PATH, ou ./config.toml),
/// assemble les providers activés, puis lance le serveur HTTP.
///
/// Modes :
///   notification-service                     → serveur HTTP
///   notification-service send-test           → email de test vers smtp.test_to, puis quitte
///   notification-service send-test a@b.com   → email de test vers l'adresse donnée
///   notification-service send-test conf.toml → config explicite + email de test
///   notification-service <chemin-config>      → serveur HTTP avec config explicite
#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let send_test = args.first().map(|a| a == "send-test").unwrap_or(false);

    // En mode send-test, un argument contenant '@' est le destinataire,
    // tout autre argument est le chemin de config.
    let (test_dest, config_path) = if send_test {
        let dest = args.iter().skip(1).find(|a| a.contains('@')).cloned();
        let path = args
            .iter()
            .skip(1)
            .find(|a| !a.contains('@'))
            .cloned()
            .or_else(|| std::env::var("CONFIG_PATH").ok())
            .unwrap_or_else(|| "config.toml".into());
        (dest, path)
    } else {
        (
            None,
            args.first()
                .cloned()
                .or_else(|| std::env::var("CONFIG_PATH").ok())
                .unwrap_or_else(|| "config.toml".into()),
        )
    };

    // 2. Chargement + parsing (échec fatal si illisible/invalide).
    let cfg = match Config::load(&config_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("erreur de configuration ({config_path}) : {e}");
            std::process::exit(1);
        }
    };

    // 3. Logging selon le niveau demandé dans [server].
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(&cfg.server.log_level)),
        )
        .init();

    // 4. Assemblage du dispatcher : un provider par section activée.
    let mut dispatcher = Dispatcher::new();

    if let Some(smtp) = cfg
        .smtp
        .as_ref()
        .filter(|s| s.enabled && !s.host.is_empty())
    {
        let creds = if smtp.user.is_empty() {
            None
        } else {
            Some((smtp.user.clone(), smtp.pass.clone()))
        };
        match SmtpEmailProvider::new(&smtp.host, smtp.port, &smtp.from, creds) {
            Ok(p) => dispatcher = dispatcher.with_provider(p),
            Err(e) => tracing::error!(error = %e, "SMTP ignoré : config invalide"),
        }
    }

    if let Some(sg) = cfg
        .sendgrid
        .as_ref()
        .filter(|s| s.enabled && !s.api_key.is_empty())
    {
        dispatcher = dispatcher.with_provider(SendGridProvider::new(&sg.api_key, &sg.from));
    }

    if let Some(tw) = cfg
        .twilio
        .as_ref()
        .filter(|s| s.enabled && !s.account_sid.is_empty())
    {
        dispatcher = dispatcher.with_provider(TwilioSmsProvider::new(
            &tw.account_sid,
            &tw.auth_token,
            &tw.from,
        ));
    }

    if let Some(ovh) = cfg
        .ovh_sms
        .as_ref()
        .filter(|s| s.enabled && !s.endpoint.is_empty())
    {
        dispatcher =
            dispatcher.with_provider(OvhSmsProvider::new(&ovh.endpoint, &ovh.token, &ovh.sender));
    }

    if let Some(slack) = cfg
        .slack
        .as_ref()
        .filter(|s| s.enabled && !s.default_webhook_url.is_empty())
    {
        dispatcher = dispatcher.with_provider(WebhookProvider::slack(Some(
            slack.default_webhook_url.clone(),
        )));
    }

    if let Some(tg) = cfg
        .telegram
        .as_ref()
        .filter(|s| s.enabled && !s.bot_token.is_empty())
    {
        dispatcher = dispatcher.with_provider(WebhookProvider::telegram(
            &tg.bot_token,
            (!tg.default_chat_id.is_empty()).then(|| tg.default_chat_id.clone()),
        ));
    }

    // 5. Politique de retry depuis [retry].
    dispatcher = dispatcher.with_retry(
        cfg.retry.max_attempts,
        Duration::from_millis(cfg.retry.base_delay_ms),
    );

    // 6. Mode "send-test" : un email de test puis exit.
    if send_test {
        // Destinataire : argument '@', sinon smtp.test_to, sinon contact@tradintape.com.
        let to = test_dest
            .or_else(|| {
                cfg.smtp
                    .as_ref()
                    .map(|s| s.test_to.clone())
                    .filter(|t| !t.is_empty())
            })
            .unwrap_or_else(|| "contact@tradintape.com".into());
        let n = notification_test_email(&to);
        match dispatcher.dispatch(&n).await {
            Ok(report) => {
                println!("✅ email de test envoyé à {to} via {}", report.provider_id);
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("❌ échec de l'envoi de test vers {to} : {e}");
                std::process::exit(2);
            }
        }
    }

    // 7. Démarrage.
    let addr: SocketAddr = cfg
        .server
        .bind
        .parse()
        .expect("server.bind doit être un SocketAddr valide");
    tracing::info!(%addr, config = %config_path, "notification-service démarré");
    http::serve(Arc::new(dispatcher), addr).await;
}

/// Construit la notification de test (canal email).
fn notification_test_email(to: &str) -> Notification {
    use notification_service::{Channel, Priority, Recipient};
    Notification {
        channel: Channel::Email,
        recipient: Recipient {
            email: Some(to.to_string()),
            phone: None,
            url: None,
            metadata: Default::default(),
        },
        subject: "notification-service : test".into(),
        body: "Ceci est un email de test envoyé par notification-service \
               (pipeline Alpinlabs). Si vous lisez ce message, \
               la chaîne SMTP → dispatcher fonctionne."
            .into(),
        short_body: None,
        priority: Priority::Normal,
    }
}
