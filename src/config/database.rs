use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::config::CoreType;

/// Group name -> provider_name -> URL.
pub type ProxyProviderGroups =
    std::collections::HashMap<String, std::collections::BTreeMap<String, String>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub core: CoreType,
    pub name: String,
    pub kind: ProfileType,
    pub no_pp: bool,
    pub update_with_proxy: bool,
}

#[cfg_attr(test, derive(PartialEq))]
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProfileData {
    pub kind: ProfileType,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_pp: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub update_with_proxy: bool,
}

impl ProfileData {
    pub fn new(kind: ProfileType) -> Self {
        Self {
            kind,
            no_pp: false,
            update_with_proxy: false,
        }
    }

    fn into_profile(self, core: CoreType, name: String) -> Profile {
        Profile {
            core,
            name,
            kind: self.kind,
            no_pp: self.no_pp,
            update_with_proxy: self.update_with_proxy,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ProfileType {
    #[default]
    File,
    Url(String),
    Template {
        template: String,
    },
}

type ProfileDataMap = std::collections::HashMap<String, ProfileData>;

#[cfg_attr(test, derive(PartialEq))]
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct CoreProfileData {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cur_profile: Option<String>,
    #[serde(default)]
    pub profiles: ProfileDataMap,
}

#[cfg_attr(test, derive(PartialEq))]
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
#[serde(default, deny_unknown_fields)]
/// Manage profiles with mihomo/sing-box sections.
pub struct ProfileManager {
    #[serde(default)]
    pub core_type: CoreType,
    #[serde(default)]
    pub mihomo: CoreProfileData,
    #[serde(default, rename = "sing-box")]
    pub singbox: CoreProfileData,
}

impl ProfileManager {
    fn section(&self, core: CoreType) -> &CoreProfileData {
        match core {
            CoreType::Mihomo => &self.mihomo,
            CoreType::Singbox => &self.singbox,
        }
    }

    fn section_mut(&mut self, core: CoreType) -> &mut CoreProfileData {
        match core {
            CoreType::Mihomo => &mut self.mihomo,
            CoreType::Singbox => &mut self.singbox,
        }
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        super::fs::write_yaml_atomic(path, self)
    }

    /// Persist a core switch for the next session without mutating in-memory state on failure.
    pub fn switch_next_core(&mut self, dst: CoreType, path: &Path) -> Result<()> {
        let prev = self.core_type;
        self.core_type = dst;
        if let Err(err) = self.save_to(path) {
            self.core_type = prev;
            return Err(err);
        }
        Ok(())
    }

    pub fn upsert<S: AsRef<str>>(&mut self, core: CoreType, name: S, kind: ProfileType) -> Profile {
        let key = name.as_ref().to_owned();
        let entry = self
            .section_mut(core)
            .profiles
            .entry(key.clone())
            .and_modify(|existing| existing.kind = kind.clone())
            .or_insert_with(|| ProfileData::new(kind))
            .clone();
        entry.into_profile(core, key)
    }

    pub fn get<S: AsRef<str>>(&self, core: CoreType, name: S) -> Option<Profile> {
        let name = name.as_ref();
        self.section(core)
            .profiles
            .get(name)
            .cloned()
            .map(|data| data.into_profile(core, name.to_owned()))
    }

    /// Return all profiles for the given core.
    pub fn all_for_core(&self, core: CoreType) -> Vec<Profile> {
        self.section(core)
            .profiles
            .iter()
            .map(|(name, data)| data.clone().into_profile(core, name.clone()))
            .collect()
    }

    pub fn remove<S: AsRef<str>>(&mut self, core: CoreType, name: S) -> Option<Profile> {
        let name = name.as_ref();
        let section = self.section_mut(core);
        if section.cur_profile.as_deref() == Some(name) {
            section.cur_profile = None;
        }
        section
            .profiles
            .remove(name)
            .map(|data| data.into_profile(core, name.to_owned()))
    }

    pub fn get_current(&self, core: CoreType) -> Option<Profile> {
        let name = self.section(core).cur_profile.as_ref()?;
        self.get(core, name)
    }

    pub fn cur_profile_name(&self, core: CoreType) -> Option<&str> {
        let name = self.section(core).cur_profile.as_deref()?;
        self.section(core)
            .profiles
            .contains_key(name)
            .then_some(name)
    }

    pub fn set_current(&mut self, core: CoreType, name: &str) -> Result<()> {
        ensure!(
            self.section(core).profiles.contains_key(name),
            "Selected profile '{name}' not found in {core} database"
        );
        self.section_mut(core).cur_profile = Some(name.to_owned());
        Ok(())
    }

    pub fn update_flags(
        &mut self,
        core: CoreType,
        name: &str,
        f: impl FnOnce(&mut ProfileData),
    ) -> Option<Profile> {
        let data = self.section_mut(core).profiles.get_mut(name)?;
        f(data);
        Some(data.clone().into_profile(core, name.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_next_core_persists_and_survives_later_saves() {
        let root = crate::test_support::TempDir::new("clashtui-switch");
        let path = root.join("clashtui.db");
        for (src, dst) in [
            (CoreType::Mihomo, CoreType::Singbox),
            (CoreType::Singbox, CoreType::Mihomo),
        ] {
            let mut db = ProfileManager {
                core_type: src,
                ..Default::default()
            };
            db.upsert(CoreType::Mihomo, "mihomo.yaml", ProfileType::File);
            db.set_current(CoreType::Mihomo, "mihomo.yaml").unwrap();
            db.upsert(CoreType::Singbox, "singbox.json", ProfileType::File);
            db.set_current(CoreType::Singbox, "singbox.json").unwrap();
            db.save_to(&path).unwrap();

            db.switch_next_core(dst, &path).unwrap();
            assert_eq!(db.core_type, dst);

            db.upsert(src, "later-save", ProfileType::File);
            db.save_to(&path).unwrap();
            let saved: ProfileManager =
                serde_yml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(saved.core_type, dst);
            assert_eq!(saved.mihomo, db.mihomo);
            assert_eq!(saved.singbox, db.singbox);
        }
    }

    #[test]
    fn failed_switch_does_not_commit_selection_or_leave_temporary_files() {
        let root = crate::test_support::TempDir::new("clashtui-switch-fail");
        let path = root.join("clashtui.db");
        let mut db = ProfileManager::default();
        db.save_to(&path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let blocked = root.join("blocked");
        std::fs::create_dir(&blocked).unwrap();
        assert!(db.switch_next_core(CoreType::Singbox, &blocked).is_err());
        assert_eq!(db.core_type, CoreType::Mihomo);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
        db.save_to(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn profile_manager_roundtrip_flag_toggles_and_core_isolation() {
        let mut db = ProfileManager::default();
        db.upsert(CoreType::Mihomo, "shared", ProfileType::File);
        db.upsert(
            CoreType::Mihomo,
            "pf2",
            ProfileType::Url("https://example.com".into()),
        );
        db.upsert(
            CoreType::Mihomo,
            "pf3",
            ProfileType::Template {
                template: "my-tpl.yaml".into(),
            },
        );
        db.update_flags(CoreType::Mihomo, "shared", |d| d.no_pp = true);
        db.update_flags(CoreType::Mihomo, "pf2", |d| d.update_with_proxy = true);
        assert_eq!(
            db.get(CoreType::Mihomo, "shared").unwrap().core,
            CoreType::Mihomo
        );
        assert!(db.get(CoreType::Mihomo, "shared").unwrap().no_pp);
        assert!(db.get(CoreType::Mihomo, "pf2").unwrap().update_with_proxy);

        // Re-upserting an existing profile updates kind without wiping user flags.
        let reimported = db.upsert(
            CoreType::Mihomo,
            "pf2",
            ProfileType::Url("https://example.com/v2".into()),
        );
        assert!(reimported.update_with_proxy);
        assert_eq!(
            reimported.kind,
            ProfileType::Url("https://example.com/v2".into())
        );

        // Missing profile returns error instead of panicking.
        assert!(db.set_current(CoreType::Mihomo, "missing").is_err());

        // Same profile name in sing-box is isolated from Mihomo.
        assert!(db.get(CoreType::Singbox, "shared").is_none());
        db.upsert(
            CoreType::Singbox,
            "shared",
            ProfileType::Url("https://sb.example.com".into()),
        );
        let sb_shared = db.get(CoreType::Singbox, "shared").unwrap();
        assert_eq!(sb_shared.core, CoreType::Singbox);
        assert_eq!(
            sb_shared.kind,
            ProfileType::Url("https://sb.example.com".into())
        );
        assert!(!sb_shared.no_pp);

        assert_eq!(
            db.get(CoreType::Mihomo, "shared").unwrap().kind,
            ProfileType::File
        );
        assert!(db.get(CoreType::Mihomo, "shared").unwrap().no_pp);

        let serialized = serde_yml::to_string(&db).unwrap();
        assert!(serialized.contains("sing-box:"));
        let deser: ProfileManager = serde_yml::from_str(&serialized).unwrap();
        assert_eq!(db, deser);

        let minimal: ProfileManager =
            serde_yml::from_str("core_type: mihomo\nmihomo:\n  profiles:\n    pf1: {kind: File}\n")
                .unwrap();
        let pf1 = minimal.get(CoreType::Mihomo, "pf1").unwrap();
        assert_eq!(pf1.core, CoreType::Mihomo);
        assert!(!pf1.no_pp);
        assert!(!pf1.update_with_proxy);

        // Unmigrated legacy fields must fail fast instead of silently wiping URLs/sections.
        for legacy in [
            "core_type: mihomo\nsingbox:\n  profiles:\n    sb: {kind: File}\n",
            "core_type: mihomo\nmihomo:\n  profiles:\n    sub: {dtype: !Url 'https://example.com'}\n",
            "core_type: mihomo\nmihomo:\n  profiles:\n    tpl: {kind: !Template {template: a.yaml}, proxy_provider_groups: {}}\n",
        ] {
            assert!(
                serde_yml::from_str::<ProfileManager>(legacy).is_err(),
                "expected unmigrated clashtui.db to fail: {legacy}"
            );
        }
    }
}
