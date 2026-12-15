use super::{
    adapters::localcraft,
    schema::{
        internal::{HashAlgorithm, OpenManifest},
        legacy::LocalCraftDocument,
    },
};
use crate::error::LaunchError;
use std::{collections::BTreeMap, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestFormat {
    LocalCraft,
    OpenLauncher,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    pub minecraft: Option<super::schema::internal::MinecraftMetadata>,
    pub update: super::schema::internal::UpdateSettings,
    pub files: BTreeMap<String, super::schema::internal::ManifestFile>,
    pub metadata: BTreeMap<String, serde_json::Value>,
    pub source_format: ManifestFormat,
}
impl Manifest {
    pub(crate) fn new_internal(
        id: impl Into<String>,
        name: impl Into<String>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            schema_version: 1,
            id: id.into(),
            name: name.into(),
            version: version.into(),
            minecraft: None,
            update: Default::default(),
            files: BTreeMap::new(),
            metadata: BTreeMap::new(),
            source_format: ManifestFormat::OpenLauncher,
        }
    }

    pub fn from_json(json: &str) -> Result<Self, LaunchError> {
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|e| LaunchError::json("manifest", e))?;
        if value.get("pack").is_some() {
            let legacy: LocalCraftDocument = serde_json::from_value(value)
                .map_err(|e| LaunchError::json("LocalCraft manifest", e))?;
            return localcraft::import(legacy);
        }
        let open: OpenManifest = serde_json::from_value(value)
            .map_err(|e| LaunchError::json("Open Launcher manifest", e))?;
        if open.schema_version != 1 {
            return Err(LaunchError::Other(format!(
                "unsupported manifest schema_version {}",
                open.schema_version
            )));
        }
        let result = Self {
            schema_version: open.schema_version,
            id: open.id,
            name: open.name,
            version: open.version,
            minecraft: open.minecraft,
            update: open.update,
            files: open.files,
            metadata: open.metadata,
            source_format: ManifestFormat::OpenLauncher,
        };
        super::validate_manifest(&result)?;
        Ok(result)
    }

    pub async fn from_file(path: impl AsRef<Path>) -> Result<Self, LaunchError> {
        let p = path.as_ref();
        let text = tokio::fs::read_to_string(p)
            .await
            .map_err(|e| LaunchError::fs("read", p, e))?;
        Self::from_json(&text)
    }

    pub async fn from_url(url: &str) -> Result<Self, LaunchError> {
        let response = reqwest::Client::new()
            .get(url)
            .send()
            .await
            .map_err(|e| LaunchError::http(url, e))?;
        if !response.status().is_success() {
            return Err(LaunchError::HttpStatus {
                url: url.to_string(),
                status: response.status().as_u16(),
            });
        }
        let text = response
            .text()
            .await
            .map_err(|e| LaunchError::http(url, e))?;
        Self::from_json(&text)
    }

    pub fn to_json(&self) -> Result<String, LaunchError> {
        let open = self.to_open_schema()?;
        serde_json::to_string_pretty(&open)
            .map_err(|e| LaunchError::json("Open Launcher manifest export", e))
    }

    pub fn to_localcraft_json(&self) -> Result<String, LaunchError> {
        let legacy = localcraft::export(self)?;
        serde_json::to_string_pretty(&legacy)
            .map_err(|e| LaunchError::json("LocalCraft manifest export", e))
    }
    fn to_open_schema(&self) -> Result<OpenManifest, LaunchError> {
        let mut m = OpenManifest {
            schema_version: 1,
            id: self.id.clone(),
            name: self.name.clone(),
            version: self.version.clone(),
            minecraft: self.minecraft.clone(),
            update: self.update.clone(),
            files: self.files.clone(),
            metadata: self.metadata.clone(),
        };
        for (p, f) in &mut m.files {
            let expected = match f.hash_algorithm {
                HashAlgorithm::Sha1 => 40,
                HashAlgorithm::Sha256 => 64,
            };
            if f.hash.len() != expected {
                return Err(LaunchError::Other(format!("invalid hash for {p}")));
            }
        }
        Ok(m)
    }

    pub async fn write_file(&self, path: impl AsRef<Path>) -> Result<(), LaunchError> {
        let p = path.as_ref();
        let tmp = p.with_extension("manifest.tmp");
        let json = self.to_json()?;
        tokio::fs::write(&tmp, json)
            .await
            .map_err(|e| LaunchError::fs("write", &tmp, e))?;
        tokio::fs::rename(&tmp, p)
            .await
            .map_err(|e| LaunchError::fs("rename", p, e))
    }
}
