//! FORK(astrolabe-session): what the Chat view shows before its first row: one
//! centered line and a dim hint (`fork::tokens::quiet`, the mods' pattern), in
//! place of a blank pane over a raw relay line.

use super::*;

/// The words for an empty chat: title, hint, and whether it is an error.
pub(super) fn empty_words(connection: &ConnectionState) -> (&'static str, Option<String>, bool) {
    match connection {
        ConnectionState::Connecting => ("Connecting…", None, false),
        ConnectionState::Live => ("No messages yet", Some("Start typing below, or open the session in a terminal.".into()), false),
        // The client's own words for a relay that isn't running (`client.rs` `unavailable_message`).
        ConnectionState::Reconnecting { error: Some(e), .. } if e.contains("relay is not running") => {
            ("The relay stopped", Some("Its sessions ended. Start a new Chat from the palette.".into()), true)
        }
        // No error yet: a first retry, not a failure.
        ConnectionState::Reconnecting { error: None, .. } => ("Reconnecting…", None, false),
        ConnectionState::Reconnecting { error: Some(e), .. } => ("Can't reach the relay", Some(vis(e)), true),
        ConnectionState::Error(e) => ("This chat stopped", Some(vis(e)), true),
    }
}

impl SessionView {
    /// The empty Chat view, or `None` once there is a row to show.
    pub(super) fn render_empty_chat(&self) -> Option<gpui::Div> {
        if self.store.timeline_len() > 0 {
            return None;
        }
        let (title, hint, error) = empty_words(&self.store.connection);
        Some(tokens::quiet(title, hint.map(SharedString::from), error).size_full())
    }
}

#[cfg(test)]
mod tests {
    use super::{ConnectionState, empty_words};

    #[test]
    fn a_stopped_relay_reads_in_plain_words() {
        let stopped = ConnectionState::Reconnecting {
            attempt: 4,
            error: Some("the Astrolabe relay is not running (it stopped or was restarted, which ends its sessions). Start a new Chat from the palette".into()),
        };
        assert_eq!(empty_words(&stopped).0, "The relay stopped");
        assert!(empty_words(&stopped).2);
        assert_eq!(empty_words(&ConnectionState::Live).0, "No messages yet");
        assert!(!empty_words(&ConnectionState::Connecting).2);
        let retry = ConnectionState::Reconnecting { attempt: 1, error: None };
        assert_eq!(empty_words(&retry), ("Reconnecting…", None, false), "a first retry is not a failure");
        let down = ConnectionState::Reconnecting { attempt: 2, error: Some("connection refused".into()) };
        assert_eq!(empty_words(&down).0, "Can't reach the relay");
        assert!(empty_words(&ConnectionState::Error("bad version".into())).2);
    }
}
