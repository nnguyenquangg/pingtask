//! Notification sources: where messages come from. Each OS gets its own implementation.

pub mod macos;

/// One notification as the OS delivered it, before it is stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    /// Stable id from the OS (hex of the notification uuid on macOS).
    pub uid: String,
    /// Bundle id or equivalent, e.g. `com.tinyspeck.slackmacgap`.
    pub app_id: String,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    /// Thread / conversation key the app attached, empty when none.
    pub thread_key: String,
    /// Unix seconds.
    pub delivered_at: i64,
}

/// An app that has notifications in the OS store.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectedApp {
    pub app_id: String,
    pub notifications: i64,
}

pub trait Source {
    /// Notifications of the apps in `apps` (bundle ids), in no particular order.
    fn read(&self, apps: &[String]) -> anyhow::Result<Vec<Notification>>;
    /// Every app with notifications, most notifications first.
    fn apps(&self) -> anyhow::Result<Vec<DetectedApp>>;
}

/// Known chat apps: read by default until the user chooses (`setup`), listed first, and named
/// here. Browsers are included because web chats (Google Chat, Hplix, Teams web) notify
/// through them.
pub const CHAT_APPS: &[(&str, &str)] = &[
    ("com.tinyspeck.slackmacgap", "Slack"),
    ("com.hnc.discord", "Discord"),
    ("com.microsoft.teams2", "Teams"),
    ("com.microsoft.teams", "Teams"),
    ("com.fokusek.chatproforgooglechat", "Google Chat"),
    ("com.google.Chat", "Google Chat"),
    ("com.vng.zalo", "Zalo"),
    ("com.hplix.app", "Hplix"),
    ("company.thebrowser.dia", "Browser (Dia)"),
    ("company.thebrowser.Browser", "Browser (Arc)"),
    ("com.google.Chrome", "Browser (Chrome)"),
    ("com.apple.Safari", "Browser (Safari)"),
    ("net.whatsapp.WhatsApp", "WhatsApp"),
    ("ru.keepcoder.Telegram", "Telegram"),
];

pub fn app_name(app_id: &str) -> Option<&'static str> {
    CHAT_APPS
        .iter()
        .find(|(id, _)| *id == app_id)
        .map(|(_, name)| *name)
}

/// Name to show for any app: the known chat app name, else the last part of the bundle id
/// (`com.example.Mail` → `Mail`). Bundle ids come from the OS store and any local app can
/// register one, so the result is sanitized like message text.
pub fn display_name(app_id: &str) -> String {
    match app_name(app_id) {
        Some(name) => name.to_string(),
        None => crate::sanitize(
            app_id
                .rsplit('.')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(app_id),
        ),
    }
}

/// The apps chosen when the user has not chosen: known chat apps that have notifications.
pub fn default_choice(detected: &[DetectedApp]) -> Vec<String> {
    detected
        .iter()
        .filter(|a| app_name(&a.app_id).is_some())
        .map(|a| a.app_id.clone())
        .collect()
}
