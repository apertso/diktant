use crate::{azure, fail, CoreError};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

// Keep this allowlist independent of device settings and the native credentials stores.
#[derive(Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
pub struct AzureCredential {
    pub resource: String,
    pub key: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
pub struct SyncData {
    pub groq: Option<String>,
    pub azure: Option<AzureCredential>,
    pub use_azure: bool,
    pub editor: String,
    pub bar: bool,
    pub check_updates: bool,
    pub dictionary: HashMap<String, String>,
}

impl Default for SyncData {
    fn default() -> Self {
        Self {
            groq: None, azure: None, use_azure: true, editor: "raw".into(),
            bar: true, check_updates: true, dictionary: HashMap::new(),
        }
    }
}

impl SyncData {
    pub(super) fn validate(&self) -> Result<(), CoreError> {
        fn valid(key: &str) -> bool {
            (1..=1024).contains(&key.len()) && key.bytes().all(|c| c.is_ascii_graphic())
        }
        if self.groq.as_deref().is_some_and(|k| !valid(k)) {
            return Err(fail("Check the saved Groq key before syncing."));
        }
        if let Some(a) = &self.azure {
            if !valid(&a.key) || azure::resource_name(&a.resource).as_ref() != Some(&a.resource) {
                return Err(fail("Check the saved Azure resource and key before syncing."));
            }
        }
        if !matches!(self.editor.as_str(), "raw" | "groq" | "ollama") {
            return Err(fail("Unknown editing mode. Update Diktant before syncing."));
        }
        if self.dictionary.iter().any(|(k, v)| k.trim().is_empty() || k.contains(['=', '\0', '\n', '\r']) || v.contains(['\0', '\n', '\r'])) {
            return Err(fail("Invalid dictionary entry. Check your dictionary before syncing."));
        }
        Ok(())
    }
}

#[derive(Default, Serialize, Deserialize, PartialEq)]
pub(super) struct Snapshot {
    pub data: SyncData,
    // A computer joining with an old key must not silently restore a removed credential.
    pub groq_deleted: bool,
    pub azure_deleted: bool,
}

impl Snapshot {
    pub fn updated(&self, data: SyncData) -> Self {
        Self {
            groq_deleted: data.groq.is_none() && (self.groq_deleted || self.data.groq.is_some()),
            azure_deleted: data.azure.is_none() && (self.azure_deleted || self.data.azure.is_some()),
            data,
        }
    }

    // Merge each preference, key/resource pair and dictionary entry against the
    // last successful sync. On first connection, local defaults yield to Drive.
    pub fn merge(&self, base: Option<&SyncData>, local: &SyncData) -> (SyncData, Option<SyncData>, String) {
        let defaults = SyncData::default();
        let first = base.is_none();
        let base = base.unwrap_or(&defaults);
        let remote = &self.data;
        let mut drive = remote.clone();
        let mut keep = remote.clone();
        let mut conflicts = Vec::new();
        macro_rules! field {
            ($name:ident, $label:literal, $removed:expr) => {
                if local.$name != remote.$name && local.$name != base.$name {
                    if remote.$name == base.$name && !(first && $removed) {
                        drive.$name = local.$name.clone();
                    } else {
                        conflicts.push($label);
                    }
                    keep.$name = local.$name.clone();
                }
            };
        }
        field!(groq, "Groq key", self.groq_deleted);
        field!(azure, "Azure credentials", self.azure_deleted);
        field!(editor, "editing mode", false);
        field!(use_azure, "recognition", false);
        field!(bar, "floating bar", false);
        field!(check_updates, "updates", false);
        let words: HashSet<_> = base.dictionary.keys().chain(local.dictionary.keys()).collect();
        for word in words {
            let old = base.dictionary.get(word);
            let here = local.dictionary.get(word);
            let there = remote.dictionary.get(word);
            if here == old || here == there { continue; }
            let apply = |data: &mut SyncData| {
                if let Some(value) = here {
                    data.dictionary.insert(word.clone(), value.clone());
                } else {
                    data.dictionary.remove(word);
                }
            };
            apply(&mut keep);
            if there == old {
                apply(&mut drive);
            } else if !conflicts.contains(&"dictionary") {
                conflicts.push("dictionary");
            }
        }
        let alternative = (!conflicts.is_empty()).then_some(keep);
        (drive, alternative, conflicts.join(", "))
    }
}
