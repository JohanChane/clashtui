//! Profile selection and updates with core and file events.

use anyhow::Result;

use crate::config::{
    CONFIG, CoreType,
    database::{Profile, ProfileType},
};
use crate::functions::file::profile::{self as file_profile, SelectionOutcome, UpdateResult};
use crate::tui::event::{CoreEvent, FileEvent, emit};

/// Save the selection and ask the core to reload its configuration (Mihomo HTTP API path).
pub(in crate::tui) async fn select(profile: Profile) -> Result<()> {
    file_profile::select(profile).await?;
    emit(CoreEvent::ConfigChanged);
    emit(FileEvent::ProfilesChanged);
    Ok(())
}

/// Update a profile.
///
/// For Mihomo, updating the current profile reloads via HTTP API directly.
/// For sing-box, updating the current profile validates and atomically writes `config.json`
/// without running service scripts from this background task; the caller schedules a reload
/// through `Commands` when `selection` returns `Ok(SelectionOutcome::Saved)`.
pub(in crate::tui) async fn update(profile: Profile, with_proxy: bool) -> Result<UpdateResult> {
    let is_singbox =
        matches!(profile.dtype, ProfileType::Singbox) || CONFIG.core_type() == CoreType::Singbox;
    let result = if is_singbox {
        file_profile::update_profile_with_check(profile, with_proxy, || false).await?
    } else {
        file_profile::update_profile(profile, with_proxy).await?
    };
    emit(FileEvent::ProfilesChanged);
    if matches!(result.selection, Some(Ok(SelectionOutcome::Reloaded))) {
        emit(CoreEvent::ConfigChanged);
    }
    Ok(result)
}
