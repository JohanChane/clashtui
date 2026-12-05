//! Shared TUI domain operations that emit UI events on completion.

pub(in crate::tui) mod config {
    use anyhow::Result;

    use crate::functions::restful;
    use crate::tui::event::{CoreEvent, emit};

    pub(in crate::tui) fn patch(payload: String) -> Result<()> {
        restful::config::patch(payload)?;
        emit(CoreEvent::ConfigChanged);
        Ok(())
    }
}

pub(in crate::tui) mod connections {
    use anyhow::Result;

    use crate::functions::restful;
    use crate::tui::event::{CoreEvent, emit};

    pub(in crate::tui) fn close_all() -> Result<()> {
        restful::connection::terminate_all_connections()?;
        emit(CoreEvent::ConnectionsClosed);
        Ok(())
    }
}

pub(in crate::tui) mod profile {
    use anyhow::Result;

    use crate::config::database::Profile;
    use crate::functions::file::profile::{self as file_profile, UpdateResult};
    use crate::tui::event::{FileEvent, emit};

    /// Update local profile & provider files in the background.
    /// If the updated profile is currently active, notify App to apply it via `Commands`.
    pub(in crate::tui) async fn update(profile: Profile, with_proxy: bool) -> Result<UpdateResult> {
        let pf_for_update = profile.clone();
        let net_updates = tokio::task::spawn_blocking(move || {
            file_profile::update_profile_files(&pf_for_update, with_proxy)
        })
        .await??;
        let name = profile.name.clone();
        emit(FileEvent::ProfilesChanged);
        if file_profile::db::get_current().is_some_and(|cur| cur.name == name) {
            emit(FileEvent::ActiveProfileUpdated(profile));
        }
        Ok(UpdateResult {
            name,
            net_updates,
            selection: None,
        })
    }
}
