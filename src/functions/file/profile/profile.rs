use super::extract_domain;
use std::{fs::File, path::PathBuf};

use crate::config::database::{Profile, ProfileType};

impl Profile {
    pub fn local_path(&self) -> PathBuf {
        use super::super::PROFILE_JSONS_PATH;
        use super::PROFILE_YAMLS_PATH;
        match super::profile_core(self) {
            crate::config::CoreType::Mihomo => {
                PROFILE_YAMLS_PATH.join(format!("{}.yaml", self.name))
            }
            crate::config::CoreType::Singbox => {
                PROFILE_JSONS_PATH.join(format!("{}.json", self.name))
            }
        }
    }

    pub fn load_local_profile(self) -> anyhow::Result<LocalProfile> {
        let path = self.local_path();
        let mut lpf = LocalProfile::from_pf(self, path);
        lpf.sync_from_disk()?;
        Ok(lpf)
    }
}

#[derive(Clone)]
pub struct LocalProfile {
    #[allow(dead_code)]
    pub name: String,
    pub dtype: ProfileType,
    pub path: PathBuf,
    pub content: Option<serde_yml::Mapping>,
}
impl Default for LocalProfile {
    fn default() -> Self {
        Self {
            name: "base".into(),
            dtype: ProfileType::File,
            path: Default::default(),
            content: Default::default(),
        }
    }
}

impl LocalProfile {
    /// Returns the time elapsed since [`LocalProfile::path`] was last modified.
    pub fn atime(&self) -> Option<core::time::Duration> {
        let meta = std::fs::metadata(&self.path).ok()?;
        if !meta.is_file() {
            return None;
        }
        std::time::SystemTime::now()
            .duration_since(meta.modified().ok()?)
            .ok()
    }

    /// Merge `core_override_config` into `self.content` (top-level keys overwrite).
    pub fn merge(&mut self, core_override_config: &serde_yml::Mapping) -> anyhow::Result<()> {
        if let Some(map) = self.content.as_mut() {
            for (key, value) in core_override_config {
                map.insert(key.clone(), value.clone());
            }
        }
        Ok(())
    }

    pub fn from_pf(pf: Profile, path: PathBuf) -> Self {
        Self {
            name: pf.name,
            dtype: pf.dtype,
            path,
            content: None,
        }
    }

    pub fn sync_from_disk(&mut self) -> anyhow::Result<()> {
        if self.path.is_file() {
            let fp = File::open(&self.path)?;
            self.content = Some(serde_yml::from_reader(fp)?);
        }
        Ok(())
    }
}

impl ProfileType {
    pub fn get_domain(&self) -> Option<String> {
        match self {
            ProfileType::File | ProfileType::Singbox | ProfileType::Template { .. } => None,
            ProfileType::Url(url) => extract_domain(url).map(|s| s.to_owned()),
        }
    }
}
