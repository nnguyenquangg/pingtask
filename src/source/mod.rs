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

pub trait Source {
    fn read(&self) -> anyhow::Result<Vec<Notification>>;
}

/// Apps whose notifications are chat messages. Browsers are included because web chats
/// (Google Chat, Hplix, Teams web) notify through them.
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
