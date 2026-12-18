# notification-service

Service de notifications multi-provider en Rust : email (SMTP direct ou API transactionnelle), SMS (Twilio, OVH), et webhooks (Slack, Telegram). Conçu pour être intégré au workspace Alpinlabs (pipelines EODHD) ou lancé comme microservice HTTP autonome.

## Architecture

```
notification-service/
├── Cargo.toml        # crate lib + bin, dépendances
├── config.toml       # toute la configuration du service
└── src/
        ├── lib.rs        # modèle (Notification, Channel, Priority), erreurs, trait
        ├── config.rs     # structs miroir de config.toml + Config::load()
        ├── providers.rs  # implémentations concrètes (SMTP, SendGrid, Twilio, OVH, Slack, Telegram)
        ├── dispatcher.rs # routage par canal, fallback, retry à backoff exponentiel
        ├── http.rs       # mode service : POST /notify (axum)
        └── main.rs       # binaire : charge config.toml, assemble les providers, lance le serveur
```

### Principe central : le trait `NotificationProvider`

Tout provider implémente `NotificationProvider { id, supports, send }`. Le `Dispatcher` collecte des `Box<dyn NotificationProvider>` et route chaque notification vers les providers qui supportent son canal. Ajouter un provider = une implémentation du trait, zéro changement ailleurs.

### Comportements clés

- **Fallback** : si le premier provider du canal échoue, le suivant est essayé
- **Retry** : backoff exponentiel (500 ms × 2^n par défaut, 3 tentatives)
- **Priorité `Critical`** : double le nombre de tentatives
- **SMS** : `short_body` optionnel, sinon troncature à 150 chars + "…"
- **Mode service** : `POST /notify` accepte directement le JSON d'une `Notification`

## Installation dans le workspace

```bash
mkdir -p crates/notification-service/src
# copier Cargo.toml à la racine de la crate, les 5 fichiers .rs dans src/
cargo check
```

## Utilisation

### En librairie (depuis un pipeline)

```rust
let dispatcher = Dispatcher::new()
    .with_provider(SmtpEmailProvider::new("smtp.example.com", 587, "alerts@alpinlabs.fr", None)?)
    .with_provider(WebhookProvider::slack());

let n = Notification {
    channel: Channel::Webhook,
    recipient: Recipient {
        email: None, phone: None,
        url: Some("https://hooks.slack.com/services/XXX".into()),
        metadata: Default::default(),
    },
    subject: "Pipeline EODHD".into(),
    body: "Ingestion terminée : 0 erreur.".into(),
    short_body: None,
    priority: Priority::Normal,
};
dispatcher.dispatch(&n).await?;
```

### En service HTTP

Le service est entièrement piloté par `config.toml` (chargé au démarrage ; chemin = argument CLI, variable `CONFIG_PATH`, ou `./config.toml` par défaut). Chaque section `[smtp]`, `[sendgrid]`, `[twilio]`, `[ovh_sms]`, `[slack]`, `[telegram]` active son provider si `enabled = true` et que ses identifiants sont renseignés ; `[retry]` règle les tentatives et le backoff ; `[server]` l'adresse d'écoute et le niveau de log. Le service refuse de démarrer sur un fichier illisible ou invalide.

**Secrets** : les valeurs supportent l'interpolation de variables d'environnement avant parsing — `${VAR}` (erreur au démarrage si `VAR` absente/vide) et `${VAR:-défaut}`. Exemple pour garder la clé hors du fichier :

```toml
[sendgrid]
enabled = true
api_key = "${SENDGRID_KEY}"
```

```bash
./notification-service            # lit ./config.toml
./notification-service prod.toml # fichier explicite
```

```bash
curl -X POST localhost:8080/notify -H 'content-type: application/json' -d '{
  "channel": "webhook",
  "recipient": { "url": "https://hooks.slack.com/services/XXX" },
  "subject": "Alerte",
  "body": "Gap de données détecté"
}'
```

## État de la vérification

- ✅ Syntaxe des 5 fichiers validée avec rustc (édition 2021)
- ✅ Versions des dépendances vérifiées contre crates.io (lettre 0.11, reqwest 0.12, axum 0.7, thiserror 2)
- ✅ Bugs corrigés lors des reviews : endpoint Telegram inutilisé, imports morts
- ✅ Build vérifié : `cargo build` passe sans erreur sur le serveur IONOS (Rust stable, profile dev), commit `8608a9` poussé sur GitHub.

## Exemple complet : envoi d'emails via o2switch

Cas d'usage réel : hébergement mutualisé o2switch, emails transactionnels via le SMTP mutualisé (`smtp.o2switch.net:587`, STARTTLS).

### 1. Fichier de config dédié

`config.o2switch.toml` (uniquement SMTP, le reste désactivé) :

```toml
[server]
bind = "127.0.0.1:8080"
log_level = "info"

[smtp]
enabled = true
host = "smtp.o2switch.net"
port = 587              # STARTTLS ; 465 (SSL) et 26 fonctionnent aussi
from = "contact@tradintape.com"
user = "contact@tradintape.com"   # compte = adresse email complète o2switch
pass = "${SMTP_PASS}"            # jamais le mot de passe en clair dans le fichier
test_to = "contact@tradintape.com"

[retry]
max_attempts = 3
base_delay_ms = 500
```

Notes :
- `from` doit être une adresse **chez o2switch** (le SMTP mutualisé refuse l'envoi depuis un domaine externe) ; pour un autre expéditeur, il doit d'abord être déclaré dans cPanel.
- Les autres sections (`[sendgrid]`, `[slack]`, …) absentes du fichier = providers non montés.

### 2. Variable d'environnement

```bash
export SMTP_PASS='mot-de-passe-du-compte-email-o2switch'
```

### 3. Test d'envoi

```bash
cargo build --release
./target/release/notification-service send-test config.o2switch.toml
# → ✅ email de test envoyé à contact@tradintape.com via smtp
./target/release/notification-service send-test config.o2switch.toml autre@foo.com
# → destinataire explicite
```

Réussite : exit 0. Échec (SMTP injoignable, auth refusée) : exit 2 avec le message d'erreur.

### 4. Lancement en service

```bash
./target/release/notification-service config.o2switch.toml
# INFO notification-service démarré addr=127.0.0.1:8080 config=config.o2switch.toml
```

### 5. Envoi depuis un pipeline ou un cron

```bash
curl -s -X POST localhost:8080/notify -H 'content-type: application/json' -d '{
  "channel": "email",
  "recipient": { "email": "destinataire@example.com" },
  "subject": "Pipeline EODHD",
  "body": "Ingestion terminée : 0 erreur.",
  "priority": "normal"
}'
# → {"provider_id":"smtp","external_id":null}
```

`channel: "critical"` doublera les tentatives de retry.

### 6. En crontab o2switch (sans serveur permanent)

```cron
# Test quotidien à 8h, log vers ~/logs
SMTP_PASS='mot-de-passe' /home/user/notification-service send-test /home/user/config.o2switch.toml >> ~/logs/notify.log 2>&1
```

Le mode `send-test` charge la même config, monte uniquement les providers activés, envoie une `Notification` de test, affiche le provider utilisé et quitte.

## Tests recommandés (volontairement minimaux)

1. `cargo clippy` — le code est écrit pour être clippy-clean
2. Un `MockProvider` (implémente le trait, stocke dans un `Mutex<Vec<Notification>>`) pour tester routage/fallback du `Dispatcher` — seule vraie logique du crate
3. Un test de fumée HTTP : pointer `url` vers `nc -l 8080` pour voir les payloads partir sans consommer d'API
4. Un envoi SMTP réel vers ta propre boîte

## Ajouter un provider

```rust
pub struct MonProvider { /* creds, client */ }

#[async_trait]
impl NotificationProvider for MonProvider {
    fn id(&self) -> &'static str { "mon-provider" }
    fn supports(&self, c: Channel) -> bool { c == Channel::Email }
    async fn send(&self, n: &Notification) -> NotifyResult {
        // construire le payload, poster, mapper le statut
    }
}
```

Puis `Dispatcher::new().with_provider(MonProvider::new(...))`. Le fallback et le retry s'appliquent automatiquement.

## Roadmap possible

- Canal Telegram/Discord supplémentaires (pattern webhook déjà en place)
- Persistance des envois et statuts (SQLite/Postgres)
- Health-check par provider (`GET /health`)
- File d'attente persistante (déduplication, reprise après crash)
