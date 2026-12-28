//! FORK(astrolabe-session): The model menu's names and order. No GPUI.

use super::protocol::ModelInfo;

/// One line of the model menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelChoice {
    /// What the session is asked to switch to.
    pub value: String,
    pub name: String,
    pub about: Option<String>,
    pub on: bool,
}

/// Whether the harness lists this model by a short name (`opus`), not an id.
fn short(value: &str) -> bool {
    !value.contains(['-', '/', '.'])
}

/// The menu: the models the harness has a short name for, then the older ones it lists by id.
/// A list with no short names is not split.
pub fn choices(models: &[String], info: &[ModelInfo], current: Option<&str>) -> (Vec<ModelChoice>, Vec<ModelChoice>) {
    let about = |value: &str| info.iter().find(|i| i.value == value);
    let resolved = |value: &str| about(value).and_then(|i| i.resolved.as_deref()).unwrap_or(value).to_owned();
    let split = models.iter().any(|m| short(m.as_str()));
    let on = chosen(models, info, current);
    let (mut main, mut older) = (Vec::new(), Vec::new());
    for value in models {
        let named = short(value);
        // An id one of the short names stands for already is in the list.
        if split && !named && models.iter().any(|m| short(m) && m != "default" && resolved(m) == *value) {
            continue;
        }
        let full = model_name(&resolved(value));
        let said = about(value).and_then(|i| i.description.as_deref()).and_then(|d| purpose(d, &full));
        let (name, about) = if value == "default" { ("Default".to_owned(), (full != "Default").then_some(full)) } else { (full, said) };
        let choice = ModelChoice { value: value.clone(), name, about, on: on == Some(value.as_str()) };
        if split && !named { older.push(choice) } else { main.push(choice) }
    }
    // One the harness doesn't list, picked when the session started.
    if let (None, Some(id)) = (on, current.filter(|c| !c.is_empty())) {
        main.push(ModelChoice { value: id.to_owned(), name: model_name(id), about: None, on: true });
    }
    (main, older)
}

/// Which of `models` the session runs: the one named, or the one that stands for the id it reports.
fn chosen<'a>(models: &'a [String], info: &[ModelInfo], current: Option<&str>) -> Option<&'a str> {
    let current = current.filter(|c| !c.is_empty()).unwrap_or("default");
    let stands_for = |m: &&String| info.iter().any(|i| i.value == **m && i.resolved.as_deref() == Some(current));
    // The short name first: it is the one listed when the id is too.
    let named = models.iter().filter(|m| *m != "default" && short(m.as_str())).find(stands_for);
    named.or_else(|| models.iter().find(|m| *m == current)).or_else(|| models.iter().find(stands_for)).map(String::as_str)
}

/// The model's name for the message box: what it runs, even when it is asked for by a short name.
pub fn current_name(info: &[ModelInfo], current: Option<&str>) -> Option<String> {
    let current = current.filter(|c| !c.is_empty()).unwrap_or("default");
    let resolved = info.iter().find(|i| i.value == current).and_then(|i| i.resolved.as_deref());
    match resolved {
        Some(id) => Some(model_name(id)),
        None => (current != "default").then(|| model_name(current)),
    }
}

/// Whether the model the session runs can work in `auto` mode. Unknown reads as yes: Claude Code has the last word.
pub fn takes_auto(info: &[ModelInfo], current: Option<&str>) -> bool {
    let current = current.filter(|c| !c.is_empty()).unwrap_or("default");
    let found = info.iter().find(|i| i.value == current || i.resolved.as_deref() == Some(current));
    found.and_then(|i| i.auto_mode) != Some(false)
}

/// `claude-opus-5-6` reads "Opus 5.6", `claude-haiku-4-5-20251001` "Haiku 4.5", `opus` "Opus". Any other id stays as it is.
pub fn model_name(id: &str) -> String {
    let (base, long) = match id.strip_suffix("[1m]") {
        Some(base) => (base, " (1M context)"),
        None => (id, ""),
    };
    let base = base.strip_prefix("anthropic/").unwrap_or(base);
    let words = |text: &str| {
        let mut chars = text.chars();
        chars.next().map(|first| first.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
    };
    let Some(rest) = base.strip_prefix("claude-") else {
        let plain = !base.is_empty() && base.chars().all(|c| c.is_ascii_alphabetic());
        return if plain { words(base) + long } else { id.to_owned() };
    };
    let is_number = |part: &&str| part.len() < 3 && !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());
    let is_date = |part: &str| part.len() == 8 && part.chars().all(|c| c.is_ascii_digit());
    let parts: Vec<&str> = rest.split('-').filter(|p| !is_date(p)).collect();
    let version: Vec<&str> = parts.iter().copied().filter(|p| is_number(p)).collect();
    let family: Vec<&str> = parts.iter().copied().filter(|p| !is_number(p)).collect();
    match (family.as_slice(), version.as_slice()) {
        ([family], [_, ..]) if family.chars().all(|c| c.is_ascii_alphabetic()) => format!("{} {}{long}", words(family), version.join(".")),
        _ => id.to_owned(),
    }
}

/// "Opus 5.6 · For complex work · $4/$20 per Mtok" says "For complex work".
fn purpose(description: &str, name: &str) -> Option<String> {
    let parts = description.split(" · ").map(str::trim).filter(|p| !p.is_empty() && *p != name && !p.starts_with('$'));
    let said = parts.collect::<Vec<_>>().join(" · ");
    (!said.is_empty()).then_some(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(value: &str, resolved: &str, description: &str) -> ModelInfo {
        ModelInfo { value: value.into(), resolved: Some(resolved.into()), description: Some(description.into()), auto_mode: Some(true) }
    }

    fn listed() -> (Vec<String>, Vec<ModelInfo>) {
        let info = vec![
            info("default", "claude-opus-5-6", "Use the default model"),
            info("opus", "claude-opus-5-6", "Opus 5.6 · For complex work · $4/$20 per Mtok"),
            info("haiku", "claude-haiku-5-5", "Haiku 5.5 · Fastest"),
        ];
        let models = ["default", "opus", "haiku", "claude-opus-5-6", "claude-haiku-4-5-20251001"];
        (models.map(str::to_owned).to_vec(), info)
    }

    #[test]
    fn ids_read_as_names() {
        for (id, name) in [
            ("claude-opus-5-6", "Opus 5.6"),
            ("claude-haiku-4-5-20251001", "Haiku 4.5"),
            ("claude-3-5-sonnet-20241022", "Sonnet 3.5"),
            ("claude-sonnet-5", "Sonnet 5"),
            ("claude-opus-5-5[1m]", "Opus 5.5 (1M context)"),
            ("opus", "Opus"),
            ("gpt-9-mini", "gpt-9-mini"),
            ("claude-next", "claude-next"),
            ("", ""),
        ] {
            assert_eq!(model_name(id), name, "{id}");
        }
    }

    #[test]
    fn the_menu_names_models_once_and_puts_old_ones_last() {
        let (models, info) = listed();
        let (main, older) = choices(&models, &info, Some("claude-haiku-5-5"));
        let names = |list: &[ModelChoice]| list.iter().map(|c| (c.name.clone(), c.about.clone().unwrap_or_default(), c.on)).collect::<Vec<_>>();
        assert_eq!(names(&main), [
            ("Default".into(), "Opus 5.6".into(), false),
            ("Opus 5.6".into(), "For complex work".into(), false),
            ("Haiku 5.5".into(), "Fastest".into(), true),
        ]);
        assert_eq!(names(&older), [("Haiku 4.5".into(), String::new(), false)]);
    }

    #[test]
    fn the_model_it_runs_is_ticked_and_named() {
        let (models, info) = listed();
        let on = |current| choices(&models, &info, current).0.into_iter().find(|c| c.on).map(|c| c.value);
        assert_eq!(on(None).as_deref(), Some("default"));
        assert_eq!(on(Some("claude-opus-5-6")).as_deref(), Some("opus"), "the id is listed too, and folded into Opus");
        assert_eq!(current_name(&info, None).as_deref(), Some("Opus 5.6"));
        assert_eq!(current_name(&info, Some("haiku")).as_deref(), Some("Haiku 5.5"));
        assert_eq!(current_name(&[], None), None);
    }

    #[test]
    fn an_id_only_the_default_stands_for_keeps_its_line() {
        let models = ["default", "sonnet", "claude-opus-5-6"].map(str::to_owned);
        let (_, older) = choices(&models, &[info("default", "claude-opus-5-6", "")], Some("claude-opus-5-6"));
        assert_eq!(older.iter().map(|c| c.on).collect::<Vec<_>>(), [true]);
    }

    #[test]
    fn a_model_the_list_leaves_out_gets_a_line() {
        let (models, info) = listed();
        let (main, _) = choices(&models, &info, Some("claude-opus-4-8"));
        assert_eq!(main.iter().filter(|c| c.on).map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Opus 4.8"]);
    }

    #[test]
    fn a_list_of_ids_stays_whole() {
        let models = ["gpt-9", "claude-opus-5-6"].map(str::to_owned);
        let (main, older) = choices(&models, &[], Some("gpt-9"));
        assert_eq!((main.len(), older.len(), main[0].on), (2, 0, true));
    }

    #[test]
    fn auto_is_offered_unless_the_model_cannot() {
        let mut info = vec![info("opus", "claude-opus-5-6", "")];
        assert!(takes_auto(&info, Some("opus")) && takes_auto(&[], Some("x")));
        info[0].auto_mode = Some(false);
        assert!(!takes_auto(&info, Some("claude-opus-5-6")));
    }
}
