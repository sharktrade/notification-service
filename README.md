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
- ⚠️ `cargo check` complet avec dépendances **non exécuté** : le sandbox Vibe n'a pas de linker C (impossible de compiler les proc-macros serde/thiserror). À lancer sur le PC ou le sandbox Claude — coller la sortie en cas d'erreur pour correction immédiate.

## Test d'envoi d'email (o2switch)

Config prête pour l'hébergeur o2switch : SMTP `smtp.o2switch.net:587` en STARTTLS, compte et expéditeur `contact@tradintape.com`, mot de passe lu depuis la variable d'environnement `SMTP_PASS` (interpolation `${SMTP_PASS}`).

```bash
export SMTP_PASS='mot-de-passe-o2switch'
cargo run -- send-test                 # → contact@tradintape.com (smtp.test_to)
cargo run -- send-test autre@foo.com  # destinataire explicite
```

Le mode `send-test` charge la même config, monte uniquement les providers activés, envoie une `Notification` de test, affiche le provider utilisé et quitte (exit code 0, ou 2 en échec).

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
