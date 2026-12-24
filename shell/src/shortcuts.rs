//! Keyboard shortcut mapping for Fenovia.
//!
//! This module separates pure shortcut interpretation from winit event
//! plumbing so the mapping can be unit-tested without constructing window
//! events. `map_shortcut` handles normalized key names and modifier state;
//! `from_winit` adapts a `winit::event::KeyEvent` to that representation.

use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, ModifiersState, NamedKey};

/// A browser action triggered by a recognized keyboard shortcut.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shortcut {
    /// Open a new tab.
    NewTab,
    /// Close the active tab.
    CloseTab,
    /// Reopen the most recently closed tab.
    ReopenClosedTab,
    /// Switch to the next tab.
    NextTab,
    /// Switch to the previous tab.
    PrevTab,
    /// Focus the location/address bar.
    FocusLocation,
    /// Open the find bar.
    Find,
    /// Find the next match.
    FindNext,
    /// Find the previous match.
    FindPrev,
    /// Navigate back in history.
    Back,
    /// Navigate forward in history.
    Forward,
    /// Reload the current page.
    Reload,
    /// Reload the current page bypassing caches.
    HardReload,
    /// Navigate to the home page.
    Home,
    /// Bookmark the current page.
    BookmarkPage,
    /// Toggle the bookmarks bar.
    ToggleBookmarksBar,
    /// Open the history panel.
    OpenHistory,
    /// Open the downloads panel.
    OpenDownloads,
    /// Open the bookmarks panel.
    OpenBookmarks,
    /// Open the settings panel.
    OpenSettings,
    /// Save the current page.
    SavePage,
    /// Increase page zoom.
    ZoomIn,
    /// Decrease page zoom.
    ZoomOut,
    /// Reset page zoom to 100%.
    ZoomReset,
    /// Toggle fullscreen mode.
    Fullscreen,
    /// Dismiss menus, find bar, or other transient UI.
    Escape,
}

/// A layout-independent keyboard key understood by the shortcut mapper.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShortcutKey {
    /// A lowercase ASCII character key.
    Char(char),
    /// Left arrow key.
    Left,
    /// Right arrow key.
    Right,
    /// Up arrow key.
    Up,
    /// Down arrow key.
    Down,
    /// Tab key.
    Tab,
    /// Enter/Return key.
    Enter,
    /// Escape key.
    Escape,
    /// Backspace key.
    Backspace,
    /// Delete key.
    Delete,
    /// Home key.
    Home,
    /// End key.
    End,
    /// Page Down key.
    PageDown,
    /// Page Up key.
    PageUp,
    /// F3 key.
    F3,
    /// F5 key.
    F5,
    /// F11 key.
    F11,
    /// Any key not relevant to browser shortcuts.
    Unknown,
}

/// Map a normalized key and modifier state to a browser shortcut.
///
/// `ShortcutKey::Char` values are expected to be lowercase ASCII (the winit
/// adapter normalizes them). `ctrl` represents Control on non-macOS platforms
/// and Command on macOS; `meta` is the raw Super/Command modifier.
pub fn map_shortcut(
    key: ShortcutKey,
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
) -> Option<Shortcut> {
    if key == ShortcutKey::Escape {
        return if !ctrl && !alt && !shift && !meta {
            Some(Shortcut::Escape)
        } else {
            None
        };
    }

    if alt && !ctrl && !meta {
        return match key {
            ShortcutKey::Char('t') => Some(Shortcut::NewTab),
            ShortcutKey::Char('w') => Some(Shortcut::CloseTab),
            ShortcutKey::Char('f') => Some(Shortcut::Find),
            ShortcutKey::Char('l') => Some(Shortcut::FocusLocation),
            ShortcutKey::Left => Some(Shortcut::Back),
            ShortcutKey::Right => Some(Shortcut::Forward),
            ShortcutKey::Home => Some(Shortcut::Home),
            _ => None,
        };
    }

    if ctrl && !alt {
        return match key {
            ShortcutKey::Char('t') => {
                if shift {
                    Some(Shortcut::ReopenClosedTab)
                } else {
                    Some(Shortcut::NewTab)
                }
            }
            ShortcutKey::Char('w') => Some(Shortcut::CloseTab),
            ShortcutKey::Char('l') => Some(Shortcut::FocusLocation),
            ShortcutKey::Char('f') => Some(Shortcut::Find),
            ShortcutKey::Char('d') => Some(Shortcut::BookmarkPage),
            ShortcutKey::Char('r') => {
                if shift {
                    Some(Shortcut::HardReload)
                } else {
                    Some(Shortcut::Reload)
                }
            }
            ShortcutKey::Char('h') => Some(Shortcut::OpenHistory),
            ShortcutKey::Char('j') => Some(Shortcut::OpenDownloads),
            ShortcutKey::Char('o') => {
                if shift {
                    Some(Shortcut::OpenBookmarks)
                } else {
                    None
                }
            }
            ShortcutKey::Char(',') => Some(Shortcut::OpenSettings),
            ShortcutKey::Char('b') => {
                if shift {
                    Some(Shortcut::ToggleBookmarksBar)
                } else {
                    None
                }
            }
            ShortcutKey::Char('s') => Some(Shortcut::SavePage),
            ShortcutKey::Char('+') | ShortcutKey::Char('=') => Some(Shortcut::ZoomIn),
            ShortcutKey::Char('-') | ShortcutKey::Char('_') => Some(Shortcut::ZoomOut),
            ShortcutKey::Char('0') => Some(Shortcut::ZoomReset),
            ShortcutKey::Tab => {
                if shift {
                    Some(Shortcut::PrevTab)
                } else {
                    Some(Shortcut::NextTab)
                }
            }
            ShortcutKey::PageDown => Some(Shortcut::NextTab),
            ShortcutKey::PageUp => Some(Shortcut::PrevTab),
            _ => None,
        };
    }

    if !ctrl && !alt && !meta {
        return match key {
            ShortcutKey::F3 => {
                if shift {
                    Some(Shortcut::FindPrev)
                } else {
                    Some(Shortcut::FindNext)
                }
            }
            ShortcutKey::F5 => {
                if shift {
                    Some(Shortcut::HardReload)
                } else {
                    Some(Shortcut::Reload)
                }
            }
            ShortcutKey::F11 => Some(Shortcut::Fullscreen),
            _ => None,
        };
    }

    None
}

/// Whether holding a key may repeatedly trigger this shortcut.
pub fn is_repeatable(shortcut: Shortcut) -> bool {
    matches!(
        shortcut,
        Shortcut::ZoomIn | Shortcut::ZoomOut | Shortcut::FindNext | Shortcut::FindPrev
    )
}

/// Convert a winit key event into a browser shortcut.
///
/// Key releases and unrecognized keys return `None`. Repeated key events are
/// mapped like initial presses; callers can use [`is_repeatable`] to decide
/// whether a held key should trigger the shortcut again.
pub fn from_winit(key_event: &KeyEvent, mods: ModifiersState) -> Option<Shortcut> {
    if key_event.state != ElementState::Pressed {
        return None;
    }

    let key = match &key_event.logical_key {
        Key::Character(text) => match text.chars().next() {
            Some(ch) if ch.is_ascii() => ShortcutKey::Char(ch.to_ascii_lowercase()),
            _ => ShortcutKey::Unknown,
        },
        Key::Named(named) => match named {
            NamedKey::ArrowLeft => ShortcutKey::Left,
            NamedKey::ArrowRight => ShortcutKey::Right,
            NamedKey::ArrowUp => ShortcutKey::Up,
            NamedKey::ArrowDown => ShortcutKey::Down,
            NamedKey::Tab => ShortcutKey::Tab,
            NamedKey::Enter => ShortcutKey::Enter,
            NamedKey::Escape => ShortcutKey::Escape,
            NamedKey::Backspace => ShortcutKey::Backspace,
            NamedKey::Delete => ShortcutKey::Delete,
            NamedKey::Home => ShortcutKey::Home,
            NamedKey::End => ShortcutKey::End,
            NamedKey::PageDown => ShortcutKey::PageDown,
            NamedKey::PageUp => ShortcutKey::PageUp,
            NamedKey::F3 => ShortcutKey::F3,
            NamedKey::F5 => ShortcutKey::F5,
            NamedKey::F11 => ShortcutKey::F11,
            _ => ShortcutKey::Unknown,
        },
        Key::Unidentified(_) | Key::Dead(_) => ShortcutKey::Unknown,
    };

    let ctrl = mods.control_key() || (cfg!(target_os = "macos") && mods.super_key());
    let alt = mods.alt_key();
    let shift = mods.shift_key();
    let meta = mods.super_key();

    map_shortcut(key, ctrl, alt, shift, meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(key: ShortcutKey, ctrl: bool, alt: bool, shift: bool) -> Option<Shortcut> {
        map_shortcut(key, ctrl, alt, shift, false)
    }

    #[test]
    fn alt_shortcuts_map_as_expected() {
        assert_eq!(
            m(ShortcutKey::Char('t'), false, true, false),
            Some(Shortcut::NewTab)
        );
        assert_eq!(
            m(ShortcutKey::Char('w'), false, true, false),
            Some(Shortcut::CloseTab)
        );
        assert_eq!(
            m(ShortcutKey::Char('f'), false, true, false),
            Some(Shortcut::Find)
        );
        assert_eq!(
            m(ShortcutKey::Char('l'), false, true, false),
            Some(Shortcut::FocusLocation)
        );
        assert_eq!(
            m(ShortcutKey::Left, false, true, false),
            Some(Shortcut::Back)
        );
        assert_eq!(
            m(ShortcutKey::Right, false, true, false),
            Some(Shortcut::Forward)
        );
        assert_eq!(
            m(ShortcutKey::Home, false, true, false),
            Some(Shortcut::Home)
        );
    }

    #[test]
    fn ctrl_character_shortcuts_map_as_expected() {
        assert_eq!(
            m(ShortcutKey::Char('t'), true, false, false),
            Some(Shortcut::NewTab)
        );
        assert_eq!(
            m(ShortcutKey::Char('t'), true, false, true),
            Some(Shortcut::ReopenClosedTab)
        );
        assert_eq!(
            m(ShortcutKey::Char('w'), true, false, false),
            Some(Shortcut::CloseTab)
        );
        assert_eq!(
            m(ShortcutKey::Char('l'), true, false, false),
            Some(Shortcut::FocusLocation)
        );
        assert_eq!(
            m(ShortcutKey::Char('f'), true, false, false),
            Some(Shortcut::Find)
        );
        assert_eq!(
            m(ShortcutKey::Char('d'), true, false, false),
            Some(Shortcut::BookmarkPage)
        );
        assert_eq!(
            m(ShortcutKey::Char('r'), true, false, false),
            Some(Shortcut::Reload)
        );
        assert_eq!(
            m(ShortcutKey::Char('r'), true, false, true),
            Some(Shortcut::HardReload)
        );
        assert_eq!(
            m(ShortcutKey::Char('h'), true, false, false),
            Some(Shortcut::OpenHistory)
        );
        assert_eq!(
            m(ShortcutKey::Char('j'), true, false, false),
            Some(Shortcut::OpenDownloads)
        );
        assert_eq!(
            m(ShortcutKey::Char('s'), true, false, false),
            Some(Shortcut::SavePage)
        );
    }

    #[test]
    fn bookmark_bar_toggle_requires_shift() {
        assert_eq!(
            m(ShortcutKey::Char('b'), true, false, true),
            Some(Shortcut::ToggleBookmarksBar)
        );
        assert_eq!(m(ShortcutKey::Char('b'), true, false, false), None);
    }

    #[test]
    fn bookmarks_and_settings_shortcuts_map_as_expected() {
        assert_eq!(
            m(ShortcutKey::Char('o'), true, false, true),
            Some(Shortcut::OpenBookmarks)
        );
        assert_eq!(m(ShortcutKey::Char('o'), true, false, false), None);
        assert_eq!(
            m(ShortcutKey::Char(','), true, false, false),
            Some(Shortcut::OpenSettings)
        );
    }

    #[test]
    fn zoom_shortcuts_accept_layout_variants() {
        assert_eq!(
            m(ShortcutKey::Char('='), true, false, false),
            Some(Shortcut::ZoomIn)
        );
        assert_eq!(
            m(ShortcutKey::Char('+'), true, false, false),
            Some(Shortcut::ZoomIn)
        );
        assert_eq!(
            m(ShortcutKey::Char('+'), true, false, true),
            Some(Shortcut::ZoomIn)
        );
        assert_eq!(
            m(ShortcutKey::Char('-'), true, false, false),
            Some(Shortcut::ZoomOut)
        );
        assert_eq!(
            m(ShortcutKey::Char('_'), true, false, true),
            Some(Shortcut::ZoomOut)
        );
        assert_eq!(
            m(ShortcutKey::Char('0'), true, false, false),
            Some(Shortcut::ZoomReset)
        );
    }

    #[test]
    fn tab_navigation_shortcuts_map_as_expected() {
        assert_eq!(
            m(ShortcutKey::Tab, true, false, false),
            Some(Shortcut::NextTab)
        );
        assert_eq!(
            m(ShortcutKey::Tab, true, false, true),
            Some(Shortcut::PrevTab)
        );
        assert_eq!(
            m(ShortcutKey::PageDown, true, false, false),
            Some(Shortcut::NextTab)
        );
        assert_eq!(
            m(ShortcutKey::PageUp, true, false, false),
            Some(Shortcut::PrevTab)
        );
    }

    #[test]
    fn function_key_shortcuts_map_as_expected() {
        assert_eq!(
            m(ShortcutKey::F3, false, false, false),
            Some(Shortcut::FindNext)
        );
        assert_eq!(
            m(ShortcutKey::F3, false, false, true),
            Some(Shortcut::FindPrev)
        );
        assert_eq!(
            m(ShortcutKey::F5, false, false, false),
            Some(Shortcut::Reload)
        );
        assert_eq!(
            m(ShortcutKey::F5, false, false, true),
            Some(Shortcut::HardReload)
        );
        assert_eq!(
            m(ShortcutKey::F11, false, false, false),
            Some(Shortcut::Fullscreen)
        );
        assert_eq!(
            m(ShortcutKey::F11, false, false, true),
            Some(Shortcut::Fullscreen)
        );
    }

    #[test]
    fn escape_requires_no_modifiers() {
        assert_eq!(
            m(ShortcutKey::Escape, false, false, false),
            Some(Shortcut::Escape)
        );
        assert_eq!(m(ShortcutKey::Escape, true, false, false), None);
        assert_eq!(m(ShortcutKey::Escape, false, true, false), None);
        assert_eq!(m(ShortcutKey::Escape, false, false, true), None);
        assert_eq!(
            map_shortcut(ShortcutKey::Escape, false, false, false, true),
            None
        );
    }

    #[test]
    fn ctrl_alt_and_unknown_combinations_are_ignored() {
        assert_eq!(m(ShortcutKey::Char('t'), true, true, false), None);
        assert_eq!(m(ShortcutKey::Char('='), true, true, false), None);
        assert_eq!(
            m(ShortcutKey::F3, false, false, false),
            Some(Shortcut::FindNext)
        );
        assert_eq!(m(ShortcutKey::F3, true, false, false), None);
        assert_eq!(m(ShortcutKey::F3, false, true, false), None);
        assert_eq!(m(ShortcutKey::Unknown, false, false, false), None);
        assert_eq!(m(ShortcutKey::Char('q'), true, false, false), None);
        assert_eq!(m(ShortcutKey::Char('t'), false, false, false), None);
    }

    #[test]
    fn meta_follows_macos_command_mapping() {
        assert_eq!(
            map_shortcut(ShortcutKey::Char('t'), true, false, false, true),
            Some(Shortcut::NewTab)
        );
        assert_eq!(
            map_shortcut(ShortcutKey::Char('r'), true, false, true, true),
            Some(Shortcut::HardReload)
        );
        assert_eq!(
            map_shortcut(ShortcutKey::F3, false, false, false, true),
            None
        );
    }

    #[test]
    fn only_continuous_actions_are_repeatable() {
        assert!(is_repeatable(Shortcut::ZoomIn));
        assert!(is_repeatable(Shortcut::ZoomOut));
        assert!(is_repeatable(Shortcut::FindNext));
        assert!(is_repeatable(Shortcut::FindPrev));
        assert!(!is_repeatable(Shortcut::NewTab));
        assert!(!is_repeatable(Shortcut::CloseTab));
        assert!(!is_repeatable(Shortcut::ReopenClosedTab));
        assert!(!is_repeatable(Shortcut::NextTab));
        assert!(!is_repeatable(Shortcut::PrevTab));
        assert!(!is_repeatable(Shortcut::Reload));
        assert!(!is_repeatable(Shortcut::Escape));
    }
}
