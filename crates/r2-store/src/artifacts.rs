use crate::db::Store;
use r2_core::*;
use r2_policy::{RightsBoundary, RightsGate, SecretScanner};
use std::fs;
use std::path::{Path, PathBuf};

/// Content-addressed artifact store with staging, SHA-256 verification, size limits,
/// secret scanning, and ACL/RightsGate enforcement (§5.3, R2-016, ADR-009).
#[derive(Clone)]
pub struct ArtifactCas {
    root: PathBuf,
    max_artifact_bytes: u64,
    store: Store,
}

pub struct StageArtifactRequest {
    pub project_id: ProjectId,
    pub owner_member_id: MemberId,
    pub producer_attempt_id: Option<AttemptId>,
    pub media_type: String,
    pub expected_sha256: Option<Sha256Hash>,
    pub input_lineage: Vec<ArtifactId>,
    pub rights: RightsDecision,
    pub bytes: Vec<u8>,
    pub now: Timestamp,
}

impl ArtifactCas {
    pub fn new(
        root: impl AsRef<Path>,
        max_artifact_bytes: u64,
        store: Store,
    ) -> Result<Self, DomainError> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(root.join("staging"))
            .map_err(|e| DomainError::Internal(format!("create staging dir failed: {e}")))?;
        fs::create_dir_all(root.join("blobs"))
            .map_err(|e| DomainError::Internal(format!("create blobs dir failed: {e}")))?;
        Ok(Self {
            root,
            max_artifact_bytes,
            store,
        })
    }

    /// Stages bytes, verifies size, SHA-256, secrets, and atomically publishes blob + manifest.
    pub fn stage_and_commit(
        &self,
        req: StageArtifactRequest,
        scanner: &SecretScanner,
    ) -> Result<ArtifactManifest, DomainError> {
        let size = req.bytes.len() as u64;
        if size > self.max_artifact_bytes {
            return Err(DomainError::Validation(format!(
                "artifact size {size} exceeds max limit {} bytes",
                self.max_artifact_bytes
            )));
        }

        // Scan UTF-8 text payloads for leaked secrets/canaries (FR-24, NFR-03)
        if let Ok(text) = std::str::from_utf8(&req.bytes) {
            scanner.assert_clean(text, "artifact staging")?;
        }

        let actual_hash = sha256_bytes(&req.bytes);
        if let Some(expected) = &req.expected_sha256 {
            if &actual_hash != expected {
                return Err(DomainError::Validation(format!(
                    "artifact hash mismatch: expected {}, actual {}",
                    expected, actual_hash
                )));
            }
        }

        // Write to staging file first, then atomically rename into CAS (never publish partial upload!)
        let artifact_id = ArtifactId::new();
        let stage_path = self
            .root
            .join("staging")
            .join(format!("{}.tmp", artifact_id));
        fs::write(&stage_path, &req.bytes)
            .map_err(|e| DomainError::Internal(format!("write staging blob failed: {e}")))?;

        let prefix = &actual_hash.as_str()[..2];
        // Note (§5.2): Scope physical blob path by project+owner for restricted data so
        // restricted bytes are never silently deduplicated across users!
        let blob_dir = if matches!(
            req.rights.classification,
            DataClass::RestrictedPrivate | DataClass::LicensedInstitutional
        ) {
            self.root
                .join("blobs")
                .join("private")
                .join(req.owner_member_id.as_str())
                .join(prefix)
        } else {
            self.root.join("blobs").join("shared").join(prefix)
        };
        fs::create_dir_all(&blob_dir)
            .map_err(|e| DomainError::Internal(format!("create blob dir failed: {e}")))?;

        let final_path = blob_dir.join(actual_hash.as_str());
        if !final_path.exists() {
            fs::rename(&stage_path, &final_path)
                .map_err(|e| DomainError::Internal(format!("atomic publish blob failed: {e}")))?;
        } else {
            let _ = fs::remove_file(&stage_path);
        }

        let manifest = ArtifactManifest {
            id: artifact_id.clone(),
            project_id: req.project_id,
            sha256: actual_hash,
            size_bytes: size,
            media_type: req.media_type,
            producer_attempt_id: req.producer_attempt_id,
            owner_member_id: req.owner_member_id.clone(),
            input_lineage: req.input_lineage,
            rights: req.rights,
            storage_path: final_path.to_string_lossy().to_string(),
            created_at: req.now,
            tombstoned: false,
        };
        self.store.insert_artifact_manifest(&manifest)?;
        self.store.grant_artifact_acl(
            &artifact_id,
            &req.owner_member_id,
            "owner",
            &req.owner_member_id,
            req.now,
        )?;
        Ok(manifest)
    }

    /// Reads artifact bytes after enforcing ACL, tombstone, RightsGate, and content hash integrity.
    pub fn read_authorized(
        &self,
        artifact_id: &ArtifactId,
        requester: &MemberId,
        boundary: RightsBoundary,
    ) -> Result<(ArtifactManifest, Vec<u8>), DomainError> {
        let manifest = self.store.get_artifact_manifest(artifact_id)?;
        if manifest.tombstoned {
            return Err(DomainError::RightsDenied(format!(
                "artifact {} was tombstoned after rights revocation",
                artifact_id
            )));
        }

        let is_owner = &manifest.owner_member_id == requester;
        let has_acl = is_owner || self.store.has_artifact_acl(artifact_id, requester)?;

        if !has_acl {
            // Non-owner reads require team_redistribution rights (§5.2, INV-11)
            RightsGate::check(&manifest.rights, RightsBoundary::TeamRedistribution)?;
        }
        RightsGate::check(&manifest.rights, boundary)?;

        let bytes = fs::read(&manifest.storage_path)
            .map_err(|e| DomainError::NotFound(format!("artifact blob missing: {e}")))?;
        let computed = sha256_bytes(&bytes);
        if computed != manifest.sha256 {
            return Err(DomainError::SecurityViolation(format!(
                "artifact {} integrity violation: expected {}, got {}",
                artifact_id, manifest.sha256, computed
            )));
        }
        Ok((manifest, bytes))
    }

    /// Removes accessible bytes on rights revocation while retaining audit tombstone (§5.3).
    pub fn tombstone(&self, artifact_id: &ArtifactId) -> Result<ArtifactManifest, DomainError> {
        let mut manifest = self.store.get_artifact_manifest(artifact_id)?;
        let _ = fs::remove_file(&manifest.storage_path);
        manifest.tombstoned = true;
        self.store.insert_artifact_manifest(&manifest)?;
        Ok(manifest)
    }
}
