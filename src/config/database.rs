use serde::{Deserialize, Serialize};

use crate::config::CoreType;

/// Group name -> provider_name -> URL.
pub type ProxyProviderGroups =
    std::collections::HashMap<String, std::collections::BTreeMap<String, String>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub core: CoreType,
    pub name: String,
    pub dtype: ProfileType,
    pub no_pp: bool,
    pub update_with_proxy: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            core: CoreType::default(),
            name: "Unknown".into(),
            dtype: ProfileType::File,
            no_pp: false,
            update_with_proxy: false,
        }
    }
}

#[cfg_attr(test, derive(PartialEq))]
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileData {
    pub dtype: ProfileType,
    pub no_pp: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub update_with_proxy: bool,
}

impl ProfileData {
    pub fn new(dtype: ProfileType) -> Self {
        Self {
            dtype,
            no_pp: false,
            update_with_proxy: false,
        }
    }

    fn into_profile(self, core: CoreType, name: String) -> Profile {
        Profile {
            core,
            name,
            dtype: self.dtype,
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
#[serde(default)]
pub struct CoreProfileData {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cur_profile: Option<String>,
    #[serde(default)]
    pub profiles: ProfileDataMap,
}

#[cfg_attr(test, derive(PartialEq))]
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
/// Manage profiles with mihomo/singbox sections.
pub struct ProfileManager {
    #[serde(default)]
    pub core_type: CoreType,
    #[serde(default)]
    pub mihomo: CoreProfileData,
    #[serde(default)]
    pub singbox: CoreProfileData,
    /// Persist this selection while the current session keeps using its original core.
    #[serde(skip)]
    next_core_type: Option<CoreType>,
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

    pub fn to_file(&self) -> anyhow::Result<()> {
        self.save_to(&super::config_dir_path().join(super::defs::DATA_FILE))
    }

    pub fn switch_core(&mut self, core: CoreType) -> anyhow::Result<()> {
        self.switch_core_at(core, &super::config_dir_path().join(super::defs::DATA_FILE))
    }

    fn switch_core_at(&mut self, core: CoreType, path: &std::path::Path) -> anyhow::Result<()> {
        let mut next = self.clone();
        next.next_core_type = Some(core);
        next.save_to(path)?;
        // Background saves and the final exit save must retain the new selection.
        self.next_core_type = Some(core);
        Ok(())
    }

    fn save_to(&self, path: &std::path::Path) -> anyhow::Result<()> {
        use anyhow::Context;

        if path.is_dir() {
            anyhow::bail!("Refusing to overwrite directory {}", path.display());
        }
        let mut snapshot = self.clone();
        snapshot.core_type = self.next_core_type.unwrap_or(self.core_type);
        let text = serde_yml::to_string(&snapshot)?;
        super::fs::atomic_write(path, text.as_bytes())
            .with_context(|| format!("Failed to save {}", path.display()))
    }

    pub fn insert<S: AsRef<str>>(&mut self, name: S, dtype: ProfileType) -> Option<Profile> {
        let core = self.core_type;
        let key = name.as_ref().to_owned();
        self.section_mut(core)
            .profiles
            .insert(key.clone(), ProfileData::new(dtype))
            .map(|data| data.into_profile(core, key))
    }

    pub fn get<S: AsRef<str>>(&self, name: S) -> Option<Profile> {
        let core = self.core_type;
        let name = name.as_ref();
        self.section(core)
            .profiles
            .get(name)
            .cloned()
            .map(|data| data.into_profile(core, name.to_owned()))
    }

    /// Return profile names for the active core only.
    pub fn all_for_core(&self) -> Vec<String> {
        self.section(self.core_type)
            .profiles
            .keys()
            .cloned()
            .collect()
    }

    pub fn remove<S: AsRef<str>>(&mut self, name: S) -> Option<Profile> {
        let core = self.core_type;
        let name = name.as_ref();
        self.section_mut(core)
            .profiles
            .remove(name)
            .map(|data| data.into_profile(core, name.to_owned()))
    }

    pub fn get_current(&self) -> Option<Profile> {
        let name = self.section(self.core_type).cur_profile.as_ref()?;
        self.get(name)
    }

    pub fn cur_profile_name(&self) -> Option<&str> {
        let core = self.core_type;
        let name = self.section(core).cur_profile.as_deref()?;
        self.section(core)
            .profiles
            .contains_key(name)
            .then_some(name)
    }

    pub fn set_current(&mut self, pf: Profile) {
        assert_eq!(pf.core, self.core_type, "Profile core mismatch");
        assert!(
            self.get(&pf.name).is_some(),
            "Selected profile not found in database"
        );
        self.section_mut(self.core_type).cur_profile = Some(pf.name);
    }

    fn get_mut(&mut self, name: &str) -> Option<&mut ProfileData> {
        let core = self.core_type;
        self.section_mut(core).profiles.get_mut(name)
    }

    pub fn set_no_pp<S: AsRef<str>>(&mut self, name: S, no_pp: bool) {
        if let Some(data) = self.get_mut(name.as_ref()) {
            data.no_pp = no_pp;
        }
    }

    pub fn set_update_with_proxy<S: AsRef<str>>(&mut self, name: S, val: bool) {
        if let Some(data) = self.get_mut(name.as_ref()) {
            data.update_with_proxy = val;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_core_persists_without_changing_runtime_and_survives_later_saves() {
        let root = std::env::temp_dir().join(format!("clashtui-switch-{}", fastrand::u64(..)));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("clashtui.db");
        for (src, dst) in [
            (CoreType::Mihomo, CoreType::Singbox),
            (CoreType::Singbox, CoreType::Mihomo),
        ] {
            let mut db = ProfileManager {
                core_type: src,
                ..Default::default()
            };
            db.mihomo.cur_profile = Some("mihomo.yaml".into());
            db.singbox.cur_profile = Some("singbox.json".into());
            db.save_to(&path).unwrap();
            db.switch_core_at(dst, &path).unwrap();
            assert_eq!(db.core_type, src);
            db.insert("later-save", ProfileType::File);
            db.save_to(&path).unwrap();
            let saved: ProfileManager =
                serde_yml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(saved.core_type, dst);
            assert_eq!(saved.mihomo, db.mihomo);
            assert_eq!(saved.singbox, db.singbox);
            assert!(saved.next_core_type.is_none());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_switch_does_not_commit_selection_or_leave_temporary_files() {
        let root = std::env::temp_dir().join(format!("clashtui-switch-fail-{}", fastrand::u64(..)));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("clashtui.db");
        let mut db = ProfileManager::default();
        db.save_to(&path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let blocked = root.join("blocked");
        std::fs::create_dir(&blocked).unwrap();
        assert!(db.switch_core_at(CoreType::Singbox, &blocked).is_err());
        assert_eq!(db.core_type, CoreType::Mihomo);
        assert!(db.next_core_type.is_none());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
        db.save_to(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn profile_manager_roundtrip_flag_toggles_and_core_isolation() {
        let mut db = ProfileManager::default();
        db.insert("shared", ProfileType::File);
        db.insert("pf2", ProfileType::Url("https://example.com".into()));
        db.insert(
            "pf3",
            ProfileType::Template {
                template: "my-tpl.yaml".into(),
            },
        );
        db.set_no_pp("shared", true);
        db.set_update_with_proxy("pf2", true);
        assert_eq!(db.get("shared").unwrap().core, CoreType::Mihomo);
        assert!(db.get("shared").unwrap().no_pp);
        assert!(db.get("pf2").unwrap().update_with_proxy);

        // Same profile name in sing-box is isolated from Mihomo.
        db.core_type = CoreType::Singbox;
        assert!(db.get("shared").is_none());
        db.insert("shared", ProfileType::Url("https://sb.example.com".into()));
        let sb_shared = db.get("shared").unwrap();
        assert_eq!(sb_shared.core, CoreType::Singbox);
        assert_eq!(
            sb_shared.dtype,
            ProfileType::Url("https://sb.example.com".into())
        );
        assert!(!sb_shared.no_pp);

        db.core_type = CoreType::Mihomo;
        assert_eq!(db.get("shared").unwrap().dtype, ProfileType::File);
        assert!(db.get("shared").unwrap().no_pp);

        let serialized = serde_yml::to_string(&db).unwrap();
        let deser: ProfileManager = serde_yml::from_str(&serialized).unwrap();
        assert_eq!(db, deser);

        let minimal: ProfileManager = serde_yml::from_str(
            "core_type: mihomo\nmihomo:\n  profiles:\n    pf1: {dtype: File}\n",
        )
        .unwrap();
        let pf1 = minimal.get("pf1").unwrap();
        assert_eq!(pf1.core, CoreType::Mihomo);
        assert!(!pf1.no_pp);
        assert!(!pf1.update_with_proxy);
    }
}
