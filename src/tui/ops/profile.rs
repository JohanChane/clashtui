//! Profile updates with file events and deferred runtime apply for the active profile.

use anyhow::Result;
use std::sync::Mutex;

use crate::config::database::Profile;
use crate::functions::file::profile::{self as file_profile, UpdateResult};
use crate::tui::event::{FileEvent, emit};

static PENDING_APPLY: Mutex<Option<Profile>> = Mutex::new(None);

pub(in crate::tui) fn take_pending_apply() -> Option<Profile> {
    PENDING_APPLY.lock().unwrap().take()
}

/// Update local profile & provider files in the background.
/// If the updated profile is currently active, schedule a unified apply through `Commands`.
pub(in crate::tui) async fn update(profile: Profile, with_proxy: bool) -> Result<UpdateResult> {
    let net_updates = file_profile::update_profile_files(&profile, with_proxy).await?;
    let name = profile.name.clone();
    emit(FileEvent::ProfilesChanged);
    if file_profile::db::get_current().name == name {
        *PENDING_APPLY.lock().unwrap() = Some(profile);
    }
    Ok(UpdateResult {
        name,
        net_updates,
        selection: None,
    })
}
