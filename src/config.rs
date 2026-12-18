use serde::Deserialize;
use std::path::Path;

/// Configuration complète du service, miroir de `config.toml`.
/// Toutes les sections sont `Option` : absentes du fichier = provider désactivé.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub server: ServerConfig,
    pub smtp: Option<SmtpConfig>,
    pub sendgrid: Option<SendGridConfig>,
    pub twilio: Option<TwilioConfig>,
    pub ovh_sms: Option<OvhSmsConfig>,
    pub slack: Option<SlackConfig>,
    pub telegram: Option<TelegramConfig>,
    pub retry: RetryConfig,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub bind: String,
    pub log_level: String,
}
impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0:8080".into(),
            log_level: "info".into(),
        }
    }
}

#[derive(Debug, Deserialize,Default)]
#[serde(default)]
pub struct SmtpConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub from: String,
    pub user: String,
    pub pass: String,
    /// Destinataire par défaut du mode `send-test`.
    pub test_to: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct SendGridConfig {
    pub enabled: bool,
    pub api_key: String,
    pub from: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct TwilioConfig {
    pub enabled: bool,
    pub account_sid: String,
    pub auth_token: String,
    pub from: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct OvhSmsConfig {
    pub enabled: bool,
    pub endpoint: String,
    pub token: String,
    pub sender: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct SlackConfig {
    pub enabled: bool,
    pub default_webhook_url: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct TelegramConfig {
    pub enabled: bool,
    pub bot_token: String,
    pub default_chat_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct RetryConfig {
    pub max_attempts: u32,
    pub base_delay_ms: u64,
}
impl Default for RetryConfig {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            base_delay_ms: 500,
        }
    }
}

impl Config {
    /// Charge la configuration depuis `path`.
    /// `path` vient de l'argument CLI, de CONFIG_PATH, ou vaut "config.toml".
    /// Les valeurs du fichier supportent l'interpolation de variables
    /// d'environnement AVANT parsing TOML :
    ///   - `${VAR}`          → remplacée par la valeur de VAR ;
    ///                         erreur si VAR n'existe pas ou est vide.
    ///   - `${VAR:-défaut}`  → idem, mais prend `défaut` si VAR est absente
    ///                         ou vide (ex. `${USER:-nobody}`).
    /// Permet de garder les secrets hors du fichier :
    ///   api_key = "${SENDGRID_KEY}"
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path.as_ref())
            .map_err(|e| format!("impossible de lire {}: {e}", path.as_ref().display()))?;
        let expanded = expand_env(&raw)?;
        let cfg: Config =
            toml::from_str(&expanded).map_err(|e| format!("config.toml invalide: {e}"))?;
        Ok(cfg)
    }
}

/// Substitue les motifs `${VAR}` et `${VAR:-default}` dans le texte brut.
fn expand_env(input: &str) -> Result<String, String> {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after.find('}').ok_or_else(|| {
            let ctx: String = after.chars().take(20).collect();
            format!("motif d'interpolation non fermé près de: {ctx}")
        })?;
        let token = &after[..end];
        let (name, default) = match token.split_once(":-") {
            Some((n, d)) => (n, Some(d)),
            None => (token, None),
        };
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("nom de variable d'interpolation invalide: {name}"));
        }
        match std::env::var(name) {
            Ok(v) if !v.is_empty() => out.push_str(&v),
            Ok(_) | Err(std::env::VarError::NotPresent) => match default {
                Some(d) => out.push_str(d),
                None => return Err(format!(
                    "la variable d'environnement {name} n'est pas définie et le motif n'a pas de valeur par défaut"
                )),
            },
            Err(e) => return Err(format!("impossible de lire la variable {name}: {e}")),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::expand_env;

    #[test]
    fn interpoler_variable_definie() {
        std::env::set_var("NOTIFY_TEST_KEY", "abc123");
        assert_eq!(
            expand_env("api_key = \"${NOTIFY_TEST_KEY}\"").unwrap(),
            "api_key = \"abc123\""
        );
    }

    #[test]
    fn interpoler_avec_defaut() {
        std::env::remove_var("NOTIFY_TEST_ABSENT");
        assert_eq!(
            expand_env("user = \"${NOTIFY_TEST_ABSENT:-nobody}\"").unwrap(),
            "user = \"nobody\""
        );
    }

    #[test]
    fn variable_manquante_sans_defaut_erreur() {
        std::env::remove_var("NOTIFY_TEST_MISSING");
        assert!(expand_env("x = \"${NOTIFY_TEST_MISSING}\"").is_err());
    }

    #[test]
    fn texte_sans_interpolation_intact() {
        let s = "bind = \"0.0.0.0:8080\"";
        assert_eq!(expand_env(s).unwrap(), s);
    }
}
