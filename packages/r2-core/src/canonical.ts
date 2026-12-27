import { createHash } from 'node:crypto';
import { DomainError } from './error.js';
import type { Sha256Hex } from './id.js';

/**
 * Deterministic RFC-8785 (JCS-aligned) sorted-key canonical JSON encoding + SHA-256 (DEC-003, INV-12).
 * Rejects NaN / Infinity so hashes are strictly deterministic across runtimes.
 */
export function canonicalJson(value: unknown): string {
  return JSON.stringify(canonicalizeValue(value));
}

export function canonicalSha256(value: unknown): Sha256Hex {
  return sha256Bytes(Buffer.from(canonicalJson(value), 'utf8'));
}

export function sha256Bytes(data: Uint8Array | string): Sha256Hex {
  return createHash('sha256').update(data).digest('hex');
}

function canonicalizeValue(val: unknown): unknown {
  if (val === null || val === undefined) {
    return null;
  }
  if (typeof val === 'number') {
    if (!Number.isFinite(val)) {
      throw new DomainError('validation_failed', 'non-finite number forbidden in canonical hash');
    }
    return Object.is(val, -0) ? 0 : val;
  }
  if (typeof val === 'string' || typeof val === 'boolean') {
    return val;
  }
  if (Array.isArray(val)) {
    return val.map((item) => canonicalizeValue(item));
  }
  if (typeof val === 'object') {
    const obj = val as Record<string, unknown>;
    const keys = Object.keys(obj)
      .filter((k) => obj[k] !== undefined)
      .sort();
    const out: Record<string, unknown> = {};
    for (const k of keys) {
      out[k] = canonicalizeValue(obj[k]);
    }
    return out;
  }
  throw new DomainError('validation_failed', `unsupported canonical value type: ${typeof val}`);
}
