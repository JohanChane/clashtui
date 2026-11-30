use serde::{Deserialize, Serialize};

/// Group name -> provider_name -> URL.
pub type ProxyProviderGroups =
    std::collections::HashMap<String, std::collections::BTreeMap<String, String>>;

#[derive(Clone)]
pub struct Profile {
    pub name: String,
    pub dtype: ProfileType,
    pub no_pp: bool,
    pub update_with_proxy: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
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

    fn into_profile(self, name: String) -> Profile {
        Profile {
            name,
            dtype: self.dtype,
            no_pp: self.no_pp,
            update_with_proxy: self.update_with_proxy,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum ProfileType {
    #[default]
    File,
    Url(String),
    Template {
        template: String,
    },
    Singbox,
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
    pub core_type: crate::config::CoreType,
    #[serde(default)]
    pub mihomo: CoreProfileData,
    #[serde(default)]
    pub singbox: CoreProfileData,
    /// Persist this selection while the current session keeps using its original core.
    #[serde(skip)]
    next_core_type: Option<crate::config::CoreType>,
}

impl ProfileManager {
    fn section(&self, core: crate::config::CoreType) -> &CoreProfileData {
        match core {
            crate::config::CoreType::Mihomo => &self.mihomo,
            crate::config::CoreType::Singbox => &self.singbox,
        }
    }

    fn section_mut(&mut self, core: crate::config::CoreType) -> &mut CoreProfileData {
        match core {
            crate::config::CoreType::Mihomo => &mut self.mihomo,
            crate::config::CoreType::Singbox => &mut self.singbox,
        }
    }

    pub fn to_file(&self) -> anyhow::Result<()> {
        self.save_to(&super::config_dir_path().join(super::defs::DATA_FILE))
    }

    pub fn switch_core(&mut self, core: crate::config::CoreType) -> anyhow::Result<()> {
        self.switch_core_at(core, &super::config_dir_path().join(super::defs::DATA_FILE))
    }

    fn switch_core_at(
        &mut self,
        core: crate::config::CoreType,
        path: &std::path::Path,
    ) -> anyhow::Result<()> {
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
        super::util::atomic_write(path, text.as_bytes())
            .with_context(|| format!("Failed to save {}", path.display()))
    }

    pub fn contains_in_singbox(&self, name: &str) -> bool {
        self.singbox.profiles.contains_key(name)
    }

    pub fn insert<S: AsRef<str>>(&mut self, name: S, dtype: ProfileType) -> Option<Profile> {
        let target_core = match dtype {
            ProfileType::Singbox => crate::config::CoreType::Singbox,
            ProfileType::Template { .. } | ProfileType::Url(_)
                if self.core_type == crate::config::CoreType::Singbox =>
            {
                crate::config::CoreType::Singbox
            }
            _ => crate::config::CoreType::Mihomo,
        };
        let key = name.as_ref().to_owned();
        self.section_mut(target_core)
            .profiles
            .insert(key.clone(), ProfileData::new(dtype))
            .map(|data| data.into_profile(key))
    }

    pub fn get<S: AsRef<str>>(&self, name: S) -> Option<Profile> {
        let name = name.as_ref();
        self.mihomo
            .profiles
            .get(name)
            .or_else(|| self.singbox.profiles.get(name))
            .cloned()
            .map(|data| data.into_profile(name.to_owned()))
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
        let name = name.as_ref();
        self.mihomo
            .profiles
            .remove(name)
            .or_else(|| self.singbox.profiles.remove(name))
            .map(|data| data.into_profile(name.to_owned()))
    }

    pub fn get_current(&self) -> Option<Profile> {
        let name = self.section(self.core_type).cur_profile.as_ref()?;
        self.get(name)
    }

    pub fn set_current(&mut self, pf: Profile) {
        assert!(
            self.get(&pf.name).is_some(),
            "Selected profile not found in database"
        );
        self.section_mut(self.core_type).cur_profile = Some(pf.name);
    }

    fn get_mut(&mut self, name: &str) -> Option<&mut ProfileData> {
        self.mihomo
            .profiles
            .get_mut(name)
            .or_else(|| self.singbox.profiles.get_mut(name))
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
    use crate::config::CoreType;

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
            db.insert("later-save.yaml", ProfileType::File);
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
    fn profile_manager_roundtrip_and_flag_toggles() {
        let mut db = ProfileManager::default();
        db.insert("pf1", ProfileType::File);
        db.insert("pf2", ProfileType::Url("https://example.com".into()));
        db.insert(
            "pf3",
            ProfileType::Template {
                template: "my-tpl.yaml".into(),
            },
        );
        db.set_no_pp("pf1", true);
        db.set_update_with_proxy("pf2", true);
        assert!(db.get("pf1").unwrap().no_pp);
        assert!(db.get("pf2").unwrap().update_with_proxy);

        let serialized = serde_yml::to_string(&db).unwrap();
        let deser: ProfileManager = serde_yml::from_str(&serialized).unwrap();
        assert_eq!(db, deser);

        let minimal: ProfileManager = serde_yml::from_str(
            "core_type: mihomo\nmihomo:\n  profiles:\n    pf1: {dtype: File}\n",
        )
        .unwrap();
        let pf1 = minimal.get("pf1").unwrap();
        assert!(!pf1.no_pp);
        assert!(!pf1.update_with_proxy);
    }
}
