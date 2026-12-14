//! "待弹出" gate for the right-click context menu.
//!
//! A right-click starts the Shell-extension and "Open with" extractions. The
//! menu used to be painted at once with a "Loading…" row, and the rows that
//! arrived later were appended underneath the pointer. The popup is now
//! deferred: [`decide_context_menu_popup`] decides every frame whether the
//! menu stays hidden, is shown complete, falls back to the ready items after
//! a delay, or is cancelled for good.

use crate::app::state::ImageViewerApp;
use crate::application::context_menu::{
    AsyncMenuLoad, ContextMenuItem, ContextMenuPopupContext, ContextMenuPopupDecision,
    ContextMenuState, EXTRACT_ALL_PENDING_ID, HeldPointerButtons, decide_context_menu_popup,
};
use crate::infrastructure::open_with_worker::{OPEN_WITH_DIALOG_COMMAND, OPEN_WITH_DIALOG_ID};
use crate::infrastructure::shell_menu_worker::ShellMenuItemData;
use crate::ui::context_menu::{draw_deferred_popup, popup_cancelled_by_input};
use eframe::egui;
use rust_i18n::t;
use std::time::Duration;

/// Cadence of the gate while a popup waits, so the fallback delay is kept.
const POPUP_WAIT_REFRESH: Duration = Duration::from_millis(16);

/// Command of the reserved, disabled "Open with" row of
/// `populate_context_menu`.
const OPEN_WITH_PLACEHOLDER_COMMAND: &str = "openwith_placeholder";

/// A Shell menu result that arrived after its popup was already shown (the
/// fallback delay had elapsed). The rows of a visible menu are final, so it is
/// only applied once an "Extract All" click is waiting for the Shell ID; a
/// failure is only reported to the user at that point.
#[derive(Clone)]
pub enum LateShellMenuResult {
    Ready(Vec<ShellMenuItemData>),
    Failed,
}

impl ImageViewerApp {
    /// Evaluates the deferred popup before the menu is drawn. Returns `true`
    /// when the menu must stay hidden this frame.
    pub(crate) fn resolve_context_menu_popup(&mut self, ctx: &egui::Context) -> bool {
        let Some(since) = self.context_menu.deferred.as_ref().map(|wait| wait.since) else {
            return false;
        };

        let frame_nr = ctx.cumulative_frame_nr();
        let context = self.context_menu_popup_context();
        let (is_opening_frame, held_buttons) = {
            let Some(wait) = self.context_menu.deferred.as_mut() else {
                return false;
            };
            let is_opening_frame = match wait.opened_on_frame {
                Some(opened) => opened == frame_nr,
                None => {
                    wait.opened_on_frame = Some(frame_nr);
                    // A touch long-press opens the popup with the finger still
                    // down; lifting it ends the opening gesture, it is no click.
                    wait.held_buttons = ctx.input(|i| HeldPointerButtons::from_pointer(&i.pointer));
                    true
                }
            };
            if wait.context.is_none() {
                wait.context = Some(context);
            }
            (is_opening_frame, wait.held_buttons)
        };

        // The opening click never cancels its own popup; only later input or
        // a change of listing does.
        let cancelled = self.context_popup_context_changed()
            || ctx.input(|i| popup_cancelled_by_input(i, is_opening_frame, held_buttons));

        match decide_context_menu_popup(self.context_menu_load(), since.elapsed(), cancelled) {
            ContextMenuPopupDecision::Wait => {
                // Nothing is on screen during the wait: drop the submenu
                // hierarchy and tooltip suppression of a previous menu.
                draw_deferred_popup(ctx);
                ctx.request_repaint_after(POPUP_WAIT_REFRESH);
                true
            }
            ContextMenuPopupDecision::ShowComplete => {
                // Normally a no-op (the loaders already replaced their
                // placeholders); it only guards a reserved row that never
                // got a loader, so no placeholder is ever shown.
                self.finalize_context_menu_ready_items();
                self.context_menu.mark_popup_shown();
                false
            }
            ContextMenuPopupDecision::ShowReadyItems => {
                log::debug!("[ContextMenu] Popup fallback: showing the ready items");
                self.finalize_context_menu_ready_items();
                self.context_menu.mark_popup_shown();
                false
            }
            ContextMenuPopupDecision::Cancel => {
                log::debug!("[ContextMenu] Pending popup cancelled");
                self.dismiss_context_menu();
                draw_deferred_popup(ctx);
                true
            }
        }
    }

    /// True while a right-click popup is waiting and nothing is drawn. The
    /// busy cursor is shown for exactly this time.
    pub(crate) fn context_menu_popup_waiting(&self) -> bool {
        self.context_menu.popup_is_deferred()
    }

    /// Whether Shell items or "Open with" associations are still being
    /// extracted for the current menu.
    fn context_menu_load(&self) -> AsyncMenuLoad {
        if self.shell_menu_loading || self.open_with_loading {
            AsyncMenuLoad::Loading
        } else {
            AsyncMenuLoad::Ready
        }
    }

    fn context_menu_popup_context(&self) -> ContextMenuPopupContext {
        ContextMenuPopupContext {
            active_path: self.navigation_state.current_path.clone(),
            inactive_path: self
                .dual_panel_inactive_state
                .as_ref()
                .map(|panel| panel.path.clone()),
            settings_window_open: self.navigation_state.show_settings_window,
        }
    }

    /// The listings changed since the wait began: the user left the list the
    /// right-click happened in.
    fn context_popup_context_changed(&self) -> bool {
        self.context_menu
            .deferred
            .as_ref()
            .and_then(|wait| wait.context.as_ref())
            .is_some_and(|known| known != &self.context_menu_popup_context())
    }

    /// Fallback (the delay elapsed): drop every loading placeholder and keep
    /// only the rows that are usable now. Late results never change them.
    pub(crate) fn finalize_context_menu_ready_items(&mut self) {
        let open_with_fallback = ContextMenuItem::new(
            OPEN_WITH_DIALOG_ID,
            t!("context_menu.open_with").to_string(),
        )
        .with_command(OPEN_WITH_DIALOG_COMMAND)
        .with_svg_icon("external-link");
        self.context_menu.finalize_ready_items(open_with_fallback);
    }

    /// Applies a Shell menu result of the current request and resolves an
    /// early "Extract All" click that is waiting for its command ID.
    pub(crate) fn apply_shell_menu_ready(
        &mut self,
        items: Vec<ShellMenuItemData>,
        ctx: &egui::Context,
    ) {
        let extract_all_pending =
            self.context_menu.selected_command_id == Some(EXTRACT_ALL_PENDING_ID);
        self.apply_async_shell_items(items, ctx);
        if !extract_all_pending {
            return;
        }
        match super::extract_all_shell_command_id(&self.context_menu.items) {
            Some(command_id) => {
                self.context_menu.selected_command_id = Some(command_id);
                self.context_menu.extract_all_pending_since = None;
            }
            None => {
                self.notifications
                    .warning(t!("context_menu.extract_all_unavailable").to_string());
                self.context_menu.close();
                self.invalidate_context_menu_workers();
            }
        }
    }

    /// An "Extract All" click on the fallback popup may be waiting for a
    /// Shell result that arrived after the popup was shown (its rows are
    /// final). With the menu closed by that click, the stashed result is
    /// applied now.
    pub(crate) fn apply_late_shell_menu_result(&mut self, ctx: &egui::Context) {
        if self.context_menu.is_open
            || self.context_menu.selected_command_id != Some(EXTRACT_ALL_PENDING_ID)
        {
            return;
        }
        let Some(result) = self.context_menu_late_shell_result.take() else {
            return;
        };
        match result {
            LateShellMenuResult::Ready(items) => self.apply_shell_menu_ready(items, ctx),
            LateShellMenuResult::Failed => {
                log::debug!("[ShellMenu] Extraction error for a popup already shown");
                self.notifications
                    .warning(t!("context_menu.shell_menu_error").to_string());
                self.context_menu.close();
                self.invalidate_context_menu_workers();
            }
        }
    }
}

impl ContextMenuState {
    /// Makes the rows final for the fallback popup: every loading
    /// placeholder is dropped, the reserved "Open with" row becomes the ready
    /// `open_with_fallback` action instead of disappearing, and the separators
    /// that framed the placeholders are normalized. The early "Extract All"
    /// row stays: it is usable and resolves once the Shell answers.
    pub(crate) fn finalize_ready_items(&mut self, open_with_fallback: ContextMenuItem) {
        retain_ready_rows(&mut self.items, &open_with_fallback);
        self.partition_items();
    }
}

fn retain_ready_rows(items: &mut Vec<ContextMenuItem>, open_with_fallback: &ContextMenuItem) {
    let mut changed = false;
    if let Some(index) = items
        .iter()
        .position(|item| item.command_string.as_deref() == Some(OPEN_WITH_PLACEHOLDER_COMMAND))
    {
        items[index] = open_with_fallback.clone();
        changed = true;
    }
    let before = items.len();
    items.retain(|item| !item.is_loading_placeholder);
    changed |= items.len() != before;
    for item in items.iter_mut() {
        if item.sub_items.iter().any(|sub| sub.is_loading_placeholder) {
            retain_ready_rows(&mut item.sub_items, open_with_fallback);
        }
    }
    if changed {
        normalize_separators(items);
    }
}

/// Drops leading, trailing, and consecutive separator rows.
fn normalize_separators(items: &mut Vec<ContextMenuItem>) {
    let mut previous_is_separator = true;
    items.retain(|item| {
        let keep = !item.is_separator || !previous_is_separator;
        previous_is_separator = item.is_separator;
        keep
    });
    while items.last().is_some_and(|item| item.is_separator) {
        items.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::context_menu::{
        ContextMenuItem, EXTRACT_ALL_PENDING_COMMAND, EXTRACT_ALL_PENDING_ID,
    };
    use eframe::egui;
    use std::path::PathBuf;

    fn fallback_menu() -> ContextMenuState {
        // Rows of `populate_context_menu` for a single archive file, as they
        // look while the Shell extension is still enumerating.
        let mut menu = ContextMenuState::default();
        menu.open(
            egui::Pos2::ZERO,
            None,
            vec![PathBuf::from(r"C:\files\archive.zip")],
            false,
        );
        menu.items = vec![
            ContextMenuItem::new(-20, "Open"),
            ContextMenuItem::new(-21, "Open in new tab"),
            ContextMenuItem {
                id: -201,
                text: "Open with".to_string(),
                is_enabled: false,
                is_loading_placeholder: true,
                command_string: Some("openwith_placeholder".to_string()),
                ..Default::default()
            },
            ContextMenuItem::new(EXTRACT_ALL_PENDING_ID, "Extract All")
                .with_command(EXTRACT_ALL_PENDING_COMMAND),
            ContextMenuItem::new(-80, "Open in Terminal"),
            ContextMenuItem::separator(),
            ContextMenuItem {
                id: -200,
                text: "Loading…".to_string(),
                is_enabled: false,
                is_loading_placeholder: true,
                ..Default::default()
            },
        ];
        menu
    }

    fn dialog_fallback() -> ContextMenuItem {
        ContextMenuItem::new(OPEN_WITH_DIALOG_ID, "Open with")
            .with_command(OPEN_WITH_DIALOG_COMMAND)
            .with_svg_icon("external-link")
    }

    fn labels(menu: &ContextMenuState) -> Vec<String> {
        menu.items
            .iter()
            .map(|item| {
                if item.is_separator {
                    "|".to_string()
                } else {
                    item.text.clone()
                }
            })
            .collect()
    }

    #[test]
    fn fallback_menu_drops_loading_placeholders_and_keeps_ready_rows() {
        let mut menu = fallback_menu();
        menu.partition_items();

        menu.finalize_ready_items(dialog_fallback());

        assert_eq!(
            labels(&menu),
            [
                "Open",
                "Open in new tab",
                "Open with",
                "Extract All",
                "Open in Terminal",
            ]
        );
        assert!(
            !menu.items.iter().any(|item| item.is_loading_placeholder),
            "no loading placeholder may remain on screen"
        );
        assert!(!menu.partition_dirty, "partitions follow the final rows");
    }

    #[test]
    fn reserved_open_with_row_becomes_the_ready_dialog_action() {
        let mut menu = fallback_menu();

        menu.finalize_ready_items(dialog_fallback());

        let open_with = &menu.items[2];
        assert_eq!(open_with.id, OPEN_WITH_DIALOG_ID);
        assert_eq!(
            open_with.command_string.as_deref(),
            Some(OPEN_WITH_DIALOG_COMMAND)
        );
        assert!(open_with.is_enabled);
        assert!(!open_with.is_loading_placeholder);
    }

    #[test]
    fn early_extract_all_row_stays_usable_for_a_late_shell_answer() {
        let mut menu = fallback_menu();

        menu.finalize_ready_items(dialog_fallback());

        let extract_all = &menu.items[3];
        assert_eq!(extract_all.id, EXTRACT_ALL_PENDING_ID);
        assert_eq!(
            extract_all.command_string.as_deref(),
            Some(EXTRACT_ALL_PENDING_COMMAND)
        );
        assert!(extract_all.is_enabled);
    }

    #[test]
    fn separators_around_a_removed_placeholder_collapse() {
        let mut menu = fallback_menu();
        // Flat layout appends "Open in MTT" behind the placeholder.
        menu.items.push(ContextMenuItem::separator());
        menu.items.push(ContextMenuItem::new(-87, "Open in MTT"));

        menu.finalize_ready_items(dialog_fallback());

        assert_eq!(
            labels(&menu),
            [
                "Open",
                "Open in new tab",
                "Open with",
                "Extract All",
                "Open in Terminal",
                "|",
                "Open in MTT",
            ],
            "exactly one separator stays between the remaining blocks"
        );
    }

    #[test]
    fn placeholder_inside_the_show_more_options_submenu_is_dropped() {
        let mut menu = fallback_menu();
        // Submenu layout wraps the placeholder into "Show more options".
        let loading = menu.items.pop().expect("trailing loading row");
        let last_separator = menu.items.len() - 1;
        assert!(menu.items[last_separator].is_separator);
        menu.items[last_separator] = ContextMenuItem::new(-99, "Show more options")
            .with_subitems(vec![ContextMenuItem::new(-87, "Open in MTT"), loading]);

        menu.finalize_ready_items(dialog_fallback());

        let more = menu.items.last().expect("overflow submenu");
        assert_eq!(more.id, -99);
        assert_eq!(more.sub_items.len(), 1);
        assert_eq!(more.sub_items[0].id, -87);
        assert!(
            menu.items
                .iter()
                .all(|item| !item.sub_items.iter().any(|sub| sub.is_loading_placeholder))
        );
    }

    #[test]
    fn rows_without_placeholders_are_left_untouched() {
        let mut menu = ContextMenuState::default();
        menu.items = vec![
            ContextMenuItem::separator(),
            ContextMenuItem::new(-20, "Open"),
            ContextMenuItem::separator(),
            ContextMenuItem::new(10, "Shell command"),
            ContextMenuItem::separator(),
        ];

        menu.finalize_ready_items(dialog_fallback());

        assert_eq!(labels(&menu), ["|", "Open", "|", "Shell command", "|"]);
    }

    #[test]
    fn busy_cursor_is_the_windows_wait_icon_and_only_while_waiting() {
        // `egui::CursorIcon::Wait` maps to winit's `Wait` (IDC_WAIT), see
        // egui-winit `translate_cursor`; `Progress` would be IDC_APPSTARTING.
        let show = crate::ui::context_menu::popup_cursor_icon(true);
        let idle = crate::ui::context_menu::popup_cursor_icon(false);
        assert_eq!(show, Some(egui::CursorIcon::Wait));
        assert_eq!(idle, None);
    }

    #[test]
    fn menus_without_a_placeholder_do_not_borrow_the_dialog_row() {
        let mut menu = ContextMenuState::default();
        menu.items = vec![ContextMenuItem::new(-20, "Open")];

        menu.finalize_ready_items(dialog_fallback());

        assert_eq!(menu.items.len(), 1);
        assert_eq!(menu.items[0].id, -20);
    }
}
