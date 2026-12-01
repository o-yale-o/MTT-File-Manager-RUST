use crate::app::{dual_panel::ActivePanel, ImageViewerApp};

mod batch;

impl ImageViewerApp {
    /// Apply the archive preference only to item activation, never to history,
    /// address-bar navigation or explicit requests for an existing tab.
    pub(crate) fn activate_location(&mut self, path: &str) {
        let destination = self.resolve_network_location_path(std::path::Path::new(path));
        let path = destination.to_string_lossy();
        let path = path.as_ref();
        if self.tab_preferences.archive_activation_candidate(path) {
            self.queue_archive_activation(path);
        } else {
            self.navigate_to(path);
        }
    }

    pub(crate) fn create_default_tab(&mut self) {
        if self.tab_navigation_blocked() {
            return;
        }
        let path = self.tab_preferences.location.resolve(
            &self.navigation_state.current_path,
            &self.tab_preferences.custom_path,
        );
        // Ctrl belongs to the New Tab shortcut itself, not to a focus override.
        self.open_locations_in_new_tabs(self.dual_panel_active, &[path], false);
    }

    pub(crate) fn create_default_main_tab(&mut self) {
        let path = self.tab_preferences.location.resolve(
            &self.navigation_state.current_path,
            &self.tab_preferences.custom_path,
        );
        self.open_location_in_main_tab(&path);
    }

    pub(crate) fn open_location_in_new_tab(&mut self, panel: ActivePanel, path: &str) {
        if self.tab_navigation_blocked() {
            log::warn!(
                "[TABS] single-path open refused ({path}), navigation blocked by: {:?}",
                self.navigation_block_flags()
            );
            return;
        }
        let ctrl = self.ui_ctx.input(|input| input.modifiers.ctrl);
        self.open_locations_in_new_tabs(panel, &[path.to_owned()], ctrl);
    }

    /// Opens saved folder-group paths as new tabs in the main tab strip,
    /// keeping the currently active tab focused.
    pub(crate) fn open_paths_in_main_tabs(&mut self, paths: &[String]) {
        if paths.is_empty() {
            return;
        }
        if self.tab_navigation_blocked() {
            log::warn!(
                "[TABS] batch open refused, navigation blocked by: {:?}",
                self.navigation_block_flags()
            );
            return;
        }
        self.open_main_tabs(paths, false);
    }

    fn open_location_in_main_tab(&mut self, path: &str) {
        if self.tab_navigation_blocked() {
            return;
        }
        let ctrl = self.ui_ctx.input(|input| input.modifiers.ctrl);
        self.open_main_tabs(&[path.to_owned()], ctrl);
    }

    pub(crate) fn tab_navigation_blocked(&self) -> bool {
        !self.navigation_block_flags().is_empty()
    }

    /// Names every flag currently blocking tab navigation. Used both for the
    /// boolean check and for diagnostics: when an open action is refused, the
    /// real blocker is logged instead of the user being told the tab limit was
    /// reached (a stale drag/rename/menu flag used to masquerade as that).
    pub(crate) fn navigation_block_flags(&self) -> Vec<&'static str> {
        let mut flags = Vec::new();
        if self.navigation_state.show_settings_window {
            flags.push("settings_window");
        }
        if self.folder_export.is_some() {
            flags.push("folder_export");
        }
        if self.global_search.active {
            flags.push("global_search");
        }
        if self.context_menu.is_open {
            flags.push("context_menu");
        }
        if self.show_tag_manager {
            flags.push("tag_manager");
        }
        if self.batch_rename_state.is_some() {
            flags.push("batch_rename");
        }
        if self.renaming_state.is_some() {
            flags.push("renaming");
        }
        if self.sidebar_renaming.is_some() {
            flags.push("sidebar_renaming");
        }
        if self.sidebar_folder_rename.is_some() {
            flags.push("sidebar_folder_rename");
        }
        if self.is_item_dragging {
            flags.push("item_dragging");
        }
        if self.file_panel_input_blocked_by_drag_move_confirmation() {
            flags.push("drag_move_confirmation");
        }
        flags
    }
}
