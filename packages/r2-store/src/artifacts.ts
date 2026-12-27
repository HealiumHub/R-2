import fs from 'node:fs';
import path from 'node:path';
import {
  type ArtifactManifest,
  DomainError,
  type IsoTimestamp,
  newId,
  type RightsDecision,
  type Sha256Hex,
  sha256Bytes,
} from '@r2/core';
import { checkRightsGate, type RightsBoundary, SecretScanner } from '@r2/policy';
import type { Store } from './db.js';

export interface StageArtifactRequest {
  project_id: string;
  owner_member_id: string;
  producer_attempt_id: string | null;
  media_type: string;
  expected_sha256: Sha256Hex | null;
  input_lineage: string[];
  rights: RightsDecision;
  bytes: Uint8Array;
  now: IsoTimestamp;
}

/** Local Content-Addressed Artifact Store with staging, SHA-256 verification, secret scan, ACL & RightsGate (§5.3, R2-016). */
export class ArtifactCas {
  constructor(
    private readonly root: string,
    private readonly maxArtifactBytes: number,
    private readonly store: Store,
  ) {
    fs.mkdirSync(path.join(root, 'staging'), { recursive: true });
    fs.mkdirSync(path.join(root, 'blobs'), { recursive: true });
  }

  stageAndCommit(req: StageArtifactRequest, scanner: SecretScanner): ArtifactManifest {
    const size = req.bytes.byteLength;
    if (size > this.maxArtifactBytes) {
      throw new DomainError(
        'validation_failed',
        `artifact size ${size} exceeds limit ${this.maxArtifactBytes}`,
      );
    }
    const text = Buffer.from(req.bytes).toString('utf8');
    scanner.assertClean(text, 'artifact staging');

    const actualHash = sha256Bytes(req.bytes);
    if (req.expected_sha256 && req.expected_sha256 !== actualHash) {
      throw new DomainError(
        'validation_failed',
        `artifact hash mismatch: expected ${req.expected_sha256}, actual ${actualHash}`,
      );
    }

    const artifactId = newId('art');
    const stagePath = path.join(this.root, 'staging', `${artifactId}.tmp`);
    fs.writeFileSync(stagePath, req.bytes);

    const prefix = actualHash.slice(0, 2);
    // Restricted data is scoped by owner so restricted blobs never silently deduplicate across users (§5.2)
    const blobDir =
      req.rights.classification === 'restricted_private' ||
      req.rights.classification === 'licensed_institutional'
        ? path.join(this.root, 'blobs', 'private', req.owner_member_id, prefix)
        : path.join(this.root, 'blobs', 'shared', prefix);
    fs.mkdirSync(blobDir, { recursive: true });

    const finalPath = path.join(blobDir, actualHash);
    if (!fs.existsSync(finalPath)) {
      fs.renameSync(stagePath, finalPath);
    } else {
      fs.rmSync(stagePath, { force: true });
    }

    const manifest: ArtifactManifest = {
      id: artifactId,
      project_id: req.project_id,
      sha256: actualHash,
      size_bytes: size,
      media_type: req.media_type,
      producer_attempt_id: req.producer_attempt_id,
      owner_member_id: req.owner_member_id,
      input_lineage: req.input_lineage,
      rights: req.rights,
      storage_path: finalPath,
      created_at: req.now,
      tombstoned: false,
    };
    this.store.insertArtifactManifest(manifest);
    this.store.grantArtifactAcl(artifactId, req.owner_member_id, 'owner', req.owner_member_id, req.now);
    return manifest;
  }

  readAuthorized(
    artifactId: string,
    requesterMemberId: string,
    boundary: RightsBoundary,
  ): { manifest: ArtifactManifest; bytes: Buffer } {
    const manifest = this.store.getArtifactManifest(artifactId);
    if (manifest.tombstoned) {
      throw new DomainError('rights_denied', `artifact ${artifactId} tombstoned after rights revocation`);
    }
    const hasAcl =
      manifest.owner_member_id === requesterMemberId ||
      this.store.hasArtifactAcl(artifactId, requesterMemberId);
    if (!hasAcl) {
      checkRightsGate(manifest.rights, 'team_redistribution');
    }
    checkRightsGate(manifest.rights, boundary);

    if (!fs.existsSync(manifest.storage_path)) {
      throw new DomainError('not_found', `artifact blob missing: ${manifest.storage_path}`);
    }
    const bytes = fs.readFileSync(manifest.storage_path);
    const computed = sha256Bytes(bytes);
    if (computed !== manifest.sha256) {
      throw new DomainError('security_violation', `artifact ${artifactId} hash integrity mismatch`);
    }
    return { manifest, bytes };
  }

  tombstone(artifactId: string): ArtifactManifest {
    const manifest = this.store.getArtifactManifest(artifactId);
    fs.rmSync(manifest.storage_path, { force: true });
    const updated: ArtifactManifest = { ...manifest, tombstoned: true };
    this.store.insertArtifactManifest(updated);
    return updated;
  }
}
