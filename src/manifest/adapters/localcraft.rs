use super::super::{
    Manifest,
    schema::{
        internal::{HashAlgorithm, ManifestFile, MinecraftMetadata, UpdateSettings},
        legacy::*,
    },
};
use crate::error::LaunchError;
use std::collections::BTreeMap;

pub fn import(document: LocalCraftDocument) -> Result<Manifest, LaunchError> {
    let mut files = BTreeMap::new();
    for (path, file) in document.pack.manifest.files {
        let hash_algorithm = match file.hash.len() {
            40 => HashAlgorithm::Sha1,
            64 => HashAlgorithm::Sha256,
            n => {
                return Err(LaunchError::Other(format!(
                    "unsupported hash length {n} for {path}"
                )));
            }
        };
        files.insert(
            path,
            ManifestFile {
                hash: file.hash,
                size: file.size,
                hash_algorithm,
                url: None,
            },
        );
    }
    let client = document.pack.client.unwrap_or_default();
    let game = client.game.map(|g| MinecraftMetadata {
        name: g.name,
        dir: g.dir,
        minecraft: g.minecraft,
        loader: g.loader,
        loader_version: g.loader_version,
        java: g.java,
    });
    let update = client.update.unwrap_or_default();
    let mut metadata = BTreeMap::new();
    metadata.insert("legacy_format".into(), serde_json::json!({"format":"localcraft","launcher":client.launcher,"client_extra":client.extra,"pack_extra":document.pack.extra}));
    let result = Manifest {
        schema_version: 0,
        id: String::new(),
        name: document.pack.name,
        version: String::new(),
        minecraft: game,
        update: UpdateSettings {
            verify: update.verify.unwrap_or(false),
            replace: update.replace.unwrap_or(false),
        },
        files,
        metadata,
        source_format: super::super::ManifestFormat::LocalCraft,
    };
    super::super::validate_manifest(&result)?;
    Ok(result)
}

pub fn export(manifest: &Manifest) -> Result<LocalCraftDocument, LaunchError> {
    let mut files = BTreeMap::new();
    for (path, file) in &manifest.files {
        files.insert(
            path.clone(),
            LocalCraftFile {
                hash: file.hash.clone(),
                size: file.size,
                extra: BTreeMap::new(),
            },
        );
    }
    let game = manifest.minecraft.as_ref().map(|g| LocalCraftGame {
        name: g.name.clone(),
        dir: g.dir.clone(),
        minecraft: g.minecraft.clone(),
        loader: g.loader.clone(),
        loader_version: g.loader_version.clone(),
        java: g.java,
        extra: BTreeMap::new(),
    });
    let legacy = manifest.metadata.get("legacy_format");
    let launcher = legacy
        .and_then(|v| v.get("launcher"))
        .cloned()
        .and_then(|v| serde_json::from_value::<Option<LocalCraftLauncher>>(v).ok())
        .flatten();
    let client_extra = legacy
        .and_then(|v| v.get("client_extra"))
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let pack_extra = legacy
        .and_then(|v| v.get("pack_extra"))
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let client = LocalCraftClient {
        game,
        launcher,
        update: Some(LocalCraftUpdate {
            verify: Some(manifest.update.verify),
            replace: Some(manifest.update.replace),
            ..Default::default()
        }),
        extra: client_extra,
    };
    Ok(LocalCraftDocument {
        pack: LocalCraftPack {
            name: manifest.name.clone(),
            manifest: LocalCraftFiles { files },
            client: Some(client),
            extra: pack_extra,
        },
    })
}
