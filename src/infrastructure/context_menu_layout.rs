//! Context-menu shell-item layout preference.
//!
//! Default (`context_menu_show_more_submenu` unset/false): every shell
//! extension item lands flat at the menu's top level, like Explorer's legacy
//! full menu. Setting the preference to "true" restores the classic MTT
//! overflow submenu ("Show more options") that groups them instead.

pub const CONTEXT_MENU_SHOW_MORE_SUBMENU_KEY: &str = "context_menu_show_more_submenu";

/// `None`/invalid/"false" → flat top level; "true" → overflow submenu.
pub fn context_menu_show_more_submenu(pref: Option<&str>) -> bool {
    matches!(pref, Some("true"))
}
