//! Shared TUI domain operations that emit UI events on completion.

pub(in crate::tui) mod config {
    use anyhow::Result;

    use crate::api;
    use crate::tui::bus::UiTx;
    use crate::tui::event::CoreEvent;

    pub(in crate::tui) fn patch(payload: String, ui: &UiTx) -> Result<()> {
        api::config::patch(payload)?;
        ui.emit(CoreEvent::ConfigChanged);
        Ok(())
    }
}

pub(in crate::tui) mod connections {
    use anyhow::Result;

    use crate::api;
    use crate::tui::bus::UiTx;
    use crate::tui::event::CoreEvent;

    pub(in crate::tui) fn close_all(ui: &UiTx) -> Result<()> {
        api::connection::terminate_all_connections()?;
        ui.emit(CoreEvent::ConnectionsClosed);
        Ok(())
    }
}

pub(in crate::tui) mod profile {
    use anyhow::Result;

    use crate::config::{CONFIG, database::Profile};
    use crate::profile::{self as file_profile, net_resource::NetResourceUpdate};
    use crate::tui::bus::UiTx;
    use crate::tui::event::FileEvent;

    /// Update local profile & provider files in the background.
    /// If the updated profile is currently active, notify App to apply it via `Commands`.
    pub(in crate::tui) async fn update(
        profile: Profile,
        with_proxy: bool,
        ui: UiTx,
    ) -> Result<Vec<NetResourceUpdate>> {
        let pf_for_update = profile.clone();
        let net_updates = tokio::task::spawn_blocking(move || {
            file_profile::update_profile_files(&pf_for_update, with_proxy)
        })
        .await??;
        ui.emit(FileEvent::ProfilesChanged);
        if CONFIG
            .current_profile(profile.core)
            .is_some_and(|cur| cur.name == profile.name)
        {
            ui.emit(FileEvent::ActiveProfileUpdated(profile));
        }
        Ok(net_updates)
    }
}
