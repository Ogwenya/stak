use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write as _,
    path::{Path, PathBuf},
};

use color_eyre::{Result, eyre::WrapErr};
use directories::ProjectDirs;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Serialize};
use strum::{Display, EnumIter, EnumString};

use crate::action::Action;

/// Overrides the data folder (log file, recent repositories).
pub const DATA_ENV: &str = "STAK_DATA";
/// Overrides the config folder.
pub const CONFIG_ENV: &str = "STAK_CONFIG";
pub const CONFIG_FILE: &str = "config.json5";
/// The list of recent repositories, in the data folder.
pub const RECENT_FILE: &str = "recent.json";
const DEFAULT_CONFIG: &str = include_str!("../.config/config.json5");

pub fn get_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(DATA_ENV) {
        PathBuf::from(dir)
    } else if let Some(dirs) = project_directory() {
        dirs.data_local_dir().to_path_buf()
    } else {
        PathBuf::from(".").join(".data")
    }
}

pub fn get_config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(CONFIG_ENV) {
        PathBuf::from(dir)
    } else if let Some(dirs) = project_directory() {
        dirs.config_local_dir().to_path_buf()
    } else {
        PathBuf::from(".").join(".config")
    }
}

fn project_directory() -> Option<ProjectDirs> {
    ProjectDirs::from("", "", "stak")
}

/// Which set of key bindings applies.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Display,
    EnumString,
    EnumIter,
    Deserialize,
)]
pub enum Mode {
    Global,
    NoRepo,
    NoStacks,
    Stack,
    Sync,
    Commit,
    Reorder,
    EditBase,
    Remove,
    Picker,
    Message,
}

#[derive(Deserialize, Default)]
struct RawConfig {
    #[serde(default)]
    keybindings: HashMap<Mode, BTreeMap<String, Action>>,
}

/// Key bindings for every mode: the defaults, with the user's file on top.
#[derive(Debug, Clone, Default)]
pub struct KeyBindings {
    map: HashMap<Mode, HashMap<KeyEvent, Action>>,
}

impl KeyBindings {
    pub fn defaults() -> Self {
        Self::from_sources(&[DEFAULT_CONFIG]).expect("the built-in config is valid")
    }

    /// The defaults with `config.json5` from `dir` on top, if it exists.
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(CONFIG_FILE);
        match std::fs::read_to_string(&path) {
            Ok(user) => Self::from_sources(&[DEFAULT_CONFIG, &user])
                .wrap_err_with(|| format!("in {}", path.display())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::defaults()),
            Err(err) => Err(err).wrap_err_with(|| format!("reading {}", path.display())),
        }
    }

    pub fn from_sources(sources: &[&str]) -> Result<Self> {
        let mut map: HashMap<Mode, HashMap<KeyEvent, Action>> = HashMap::new();
        for source in sources {
            let raw: RawConfig = json5::from_str(source).wrap_err("the config file isn't valid")?;
            for (mode, keys) in raw.keybindings {
                let bindings = map.entry(mode).or_default();
                for (key, action) in keys {
                    let event = parse_key(&key)
                        .ok_or_else(|| color_eyre::eyre::eyre!("unknown key {key:?} in {mode}"))?;
                    if action == Action::Unbound {
                        bindings.remove(&event);
                    } else {
                        bindings.insert(event, action);
                    }
                }
            }
        }
        Ok(Self { map })
    }

    /// The action `key` does in `mode`, falling back to the global bindings.
    pub fn action(&self, mode: Mode, key: KeyEvent) -> Option<Action> {
        let key = normalize(key);
        self.map
            .get(&mode)
            .and_then(|m| m.get(&key))
            .or_else(|| self.map.get(&Mode::Global).and_then(|m| m.get(&key)))
            .copied()
    }

    /// The key to show for `action` in `mode`: arrows and named keys before
    /// letters, plain keys before ctrl and alt.
    pub fn key_for(&self, mode: Mode, action: Action) -> Option<String> {
        [mode, Mode::Global]
            .iter()
            .filter_map(|m| self.map.get(m))
            .find_map(|m| {
                m.iter()
                    .filter(|(_, a)| **a == action)
                    .map(|(k, _)| *k)
                    .min_by_key(|k| {
                        let is_char = matches!(k.code, KeyCode::Char(_));
                        let has_ctrl = k
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
                        let shown = display_key(*k);
                        (has_ctrl, is_char, shown.chars().count(), shown)
                    })
            })
            .map(display_key)
    }

    /// The keys of several actions in one hint, like "↑↓".
    pub fn keys_for(&self, mode: Mode, actions: &[Action]) -> Option<String> {
        let keys: Vec<String> = actions
            .iter()
            .filter_map(|a| self.key_for(mode, *a))
            .collect();
        if keys.is_empty() {
            return None;
        }
        let arrows = keys.iter().all(|k| k.chars().count() == 1);
        Some(if arrows {
            keys.concat()
        } else {
            keys.join("/")
        })
    }

    /// Every binding for `mode`, for the help overlay, in a stable order.
    pub fn list(&self, mode: Mode) -> Vec<(String, Action)> {
        let mut by_action: BTreeMap<Action, Vec<String>> = BTreeMap::new();
        for m in [mode, Mode::Global] {
            if let Some(keys) = self.map.get(&m) {
                for (key, action) in keys {
                    let shown = display_key(*key);
                    let list = by_action.entry(*action).or_default();
                    if !list.contains(&shown) {
                        list.push(shown);
                    }
                }
            }
        }
        by_action
            .into_iter()
            .map(|(action, mut keys)| {
                keys.sort_by_key(|k| {
                    (
                        k.contains('+') && k.chars().count() > 1,
                        k.chars().count(),
                        k.clone(),
                    )
                });
                (keys.join(" "), action)
            })
            .collect()
    }
}

/// Letters carry their case, so shift is dropped for them.
fn normalize(mut key: KeyEvent) -> KeyEvent {
    if let KeyCode::Char(_) = key.code {
        key.modifiers.remove(KeyModifiers::SHIFT);
    }
    KeyEvent::new(key.code, key.modifiers)
}

/// Parses "<ctrl-c>", "<shift-up>", "<enter>", "<S>".
pub fn parse_key(raw: &str) -> Option<KeyEvent> {
    let inner = raw.strip_prefix('<')?.strip_suffix('>')?;
    if inner.chars().count() == 1 {
        return Some(KeyEvent::new(
            KeyCode::Char(inner.chars().next()?),
            KeyModifiers::NONE,
        ));
    }
    let mut modifiers = KeyModifiers::NONE;
    let mut rest = inner;
    loop {
        let lower = rest.to_ascii_lowercase();
        let (modifier, len) = if lower.starts_with("ctrl-") {
            (KeyModifiers::CONTROL, 5)
        } else if lower.starts_with("alt-") {
            (KeyModifiers::ALT, 4)
        } else if lower.starts_with("shift-") {
            (KeyModifiers::SHIFT, 6)
        } else {
            break;
        };
        modifiers |= modifier;
        rest = &rest[len..];
    }
    let code = match rest.to_ascii_lowercase().as_str() {
        "enter" => KeyCode::Enter,
        "esc" => KeyCode::Esc,
        "tab" => KeyCode::Tab,
        "backtab" => KeyCode::BackTab,
        "space" => KeyCode::Char(' '),
        "backspace" => KeyCode::Backspace,
        "delete" => KeyCode::Delete,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        f if f.starts_with('f') && f.len() > 1 => KeyCode::F(f[1..].parse().ok()?),
        _ if rest.chars().count() == 1 => KeyCode::Char(rest.chars().next()?),
        _ => return None,
    };
    Some(normalize(KeyEvent::new(code, modifiers)))
}

/// How a key looks in hints: "s", "⏎", "↑", "shift+↑", "ctrl+c".
pub fn display_key(key: KeyEvent) -> String {
    let mut out = String::new();
    for (flag, name) in [
        (KeyModifiers::CONTROL, "ctrl+"),
        (KeyModifiers::ALT, "alt+"),
        (KeyModifiers::SHIFT, "shift+"),
    ] {
        if key.modifiers.contains(flag) {
            out.push_str(name);
        }
    }
    let _ = match key.code {
        KeyCode::Enter => write!(out, "⏎"),
        KeyCode::Esc => write!(out, "esc"),
        KeyCode::Tab => write!(out, "tab"),
        KeyCode::BackTab => write!(out, "shift+tab"),
        KeyCode::Char(' ') => write!(out, "space"),
        KeyCode::Char(c) => write!(out, "{c}"),
        KeyCode::Backspace => write!(out, "⌫"),
        KeyCode::Delete => write!(out, "del"),
        KeyCode::Up => write!(out, "↑"),
        KeyCode::Down => write!(out, "↓"),
        KeyCode::Left => write!(out, "←"),
        KeyCode::Right => write!(out, "→"),
        KeyCode::PageUp => write!(out, "pgup"),
        KeyCode::PageDown => write!(out, "pgdn"),
        KeyCode::Home => write!(out, "home"),
        KeyCode::End => write!(out, "end"),
        KeyCode::F(n) => write!(out, "f{n}"),
        other => write!(out, "{other:?}"),
    };
    out
}

/// Choices stak remembers between runs, in the data folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Commit resolved merges with the default message without asking.
    #[serde(default)]
    pub always_default_message: bool,
}

impl Settings {
    pub const FILE: &str = "settings.json";

    pub fn load(data_dir: &Path) -> Self {
        std::fs::read_to_string(data_dir.join(Self::FILE))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, data_dir: &Path) -> Result<()> {
        std::fs::create_dir_all(data_dir)?;
        std::fs::write(
            data_dir.join(Self::FILE),
            serde_json::to_string_pretty(self)?,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use strum::IntoEnumIterator;

    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn parses_keys() {
        assert_eq!(parse_key("<s>"), Some(key(KeyCode::Char('s'))));
        assert_eq!(parse_key("<S>"), Some(key(KeyCode::Char('S'))));
        assert_eq!(parse_key("<enter>"), Some(key(KeyCode::Enter)));
        assert_eq!(
            parse_key("<ctrl-c>"),
            Some(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL))
        );
        assert_eq!(
            parse_key("<shift-up>"),
            Some(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT))
        );
        assert_eq!(parse_key("<f5>"), Some(key(KeyCode::F(5))));
        assert_eq!(parse_key("<nope>"), None);
        assert_eq!(parse_key("s"), None);
    }

    #[test]
    fn every_mode_has_default_bindings() {
        let keys = KeyBindings::defaults();
        for mode in Mode::iter() {
            assert!(!keys.list(mode).is_empty(), "{mode} has no bindings");
        }
        assert_eq!(
            keys.action(Mode::Stack, key(KeyCode::Char('s'))),
            Some(Action::Sync)
        );
        // Falls back to the global bindings.
        assert_eq!(
            keys.action(
                Mode::Commit,
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
            ),
            Some(Action::Quit)
        );
        // Shift on a capital letter doesn't matter.
        assert_eq!(
            keys.action(
                Mode::Reorder,
                KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT)
            ),
            Some(Action::MoveUp)
        );
    }

    #[test]
    fn hints_prefer_arrows_and_plain_keys() {
        let keys = KeyBindings::defaults();
        assert_eq!(keys.key_for(Mode::Stack, Action::Up).as_deref(), Some("↑"));
        assert_eq!(
            keys.key_for(Mode::Stack, Action::Quit).as_deref(),
            Some("q")
        );
        assert_eq!(
            keys.key_for(Mode::Reorder, Action::MoveUp).as_deref(),
            Some("shift+↑")
        );
        assert_eq!(
            keys.keys_for(Mode::Stack, &[Action::Up, Action::Down])
                .as_deref(),
            Some("↑↓")
        );
    }

    #[test]
    fn the_user_file_replaces_and_unbinds_keys() {
        let user = r#"{ keybindings: { Stack: { "<S>": "Sync", "<s>": "Unbound" } } }"#;
        let keys = KeyBindings::from_sources(&[DEFAULT_CONFIG, user]).unwrap();
        assert_eq!(keys.action(Mode::Stack, key(KeyCode::Char('s'))), None);
        assert_eq!(
            keys.action(Mode::Stack, key(KeyCode::Char('S'))),
            Some(Action::Sync)
        );
        assert_eq!(
            keys.key_for(Mode::Stack, Action::Sync).as_deref(),
            Some("S")
        );
    }

    #[test]
    fn a_bad_key_names_itself() {
        let user = r#"{ keybindings: { Stack: { "<hyper-s>": "Sync" } } }"#;
        let err = KeyBindings::from_sources(&[user]).unwrap_err();
        assert!(format!("{err:#}").contains("hyper-s"));
    }
}
