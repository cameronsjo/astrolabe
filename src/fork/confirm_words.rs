//! FORK(confirm-words): what the "are you sure" dialog says, and buttons that name what they do.
//! The `confirm` mod draws "Cancel" and "Confirm" when a command has no words of its own here.

use serde_json::{Value, json};

/// A longer space name is cut here (characters), so the question stays on one line.
const NAME: usize = 24;

/// The question and its consequence for closing a space.
pub fn close_space(name: &str, tabs: usize, terminals: usize) -> (String, String) {
    let mut short: String = name.chars().take(NAME).collect();
    let cut = short.len() < name.len();
    if cut {
        short = format!("{}\u{2026}", short.trim_end());
    }
    let tabs = if tabs == 1 { "1 tab closes".to_owned() } else { format!("{tabs} tabs close") };
    let ends = match terminals {
        0 => String::new(),
        1 => " and its 1 terminal ends".to_owned(),
        n => format!(" and its {n} terminals end"),
    };
    // Two long names can start alike: a cut one is written out below, where the text wraps.
    let whose = if cut { format!("{name}: its") } else { "Its".to_owned() };
    (format!("Close {short}?"), format!("{whose} {tabs}{ends}."))
}

/// Adds the buttons' words to a confirm dialog's `props`, by the command it would run.
pub fn buttons(spec: &mut Value) {
    let words = match spec["props"]["command"]["name"].as_str() {
        Some("space.close") => ("Keep it", "Close space"),
        _ => return,
    };
    spec["props"]["no"] = json!(words.0);
    spec["props"]["yes"] = json!(words.1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_a_space_counts_in_words() {
        assert_eq!(close_space("gamma", 1, 1), ("Close gamma?".into(), "Its 1 tab closes and its 1 terminal ends.".into()));
        assert_eq!(close_space("gamma", 3, 5).1, "Its 3 tabs close and its 5 terminals end.");
        assert_eq!(close_space("gamma", 2, 0).1, "Its 2 tabs close.");
        assert_eq!(close_space(&"é".repeat(25), 1, 0).0, format!("Close {}…?", "é".repeat(24)));
        assert_eq!(close_space(&"é".repeat(25), 1, 0).1, format!("{}: its 1 tab closes.", "é".repeat(25)));
        assert_eq!(close_space(&"é".repeat(24), 1, 0).0, format!("Close {}?", "é".repeat(24)));
    }

    #[test]
    fn only_a_command_with_words_gets_them() {
        let spec = |name: &str| {
            let mut spec = json!({ "props": { "command": { "name": name } } });
            buttons(&mut spec);
            spec["props"]["yes"].clone()
        };
        assert_eq!((spec("space.close"), spec("tab.close")), (json!("Close space"), Value::Null));
    }
}
