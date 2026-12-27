import { randomBytes } from 'node:crypto';

/**
 * Generates an RFC 9562 UUIDv7 string (time-ordered, monotonic B-tree locality for SQLite, DEC-002).
 */
export function uuidv7(): string {
  const bytes = randomBytes(16);
  const nowMs = BigInt(Date.now());
  bytes[0] = Number((nowMs >> 40n) & 0xffn);
  bytes[1] = Number((nowMs >> 32n) & 0xffn);
  bytes[2] = Number((nowMs >> 24n) & 0xffn);
  bytes[3] = Number((nowMs >> 16n) & 0xffn);
  bytes[4] = Number((nowMs >> 8n) & 0xffn);
  bytes[5] = Number(nowMs & 0xffn);
  bytes[6] = ((bytes[6] ?? 0) & 0x0f) | 0x70; // version 7
  bytes[8] = ((bytes[8] ?? 0) & 0x3f) | 0x80; // variant 10
  const hex = bytes.toString('hex');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20, 32)}`;
}

export function newId(prefix: string): string {
  return `${prefix}-${uuidv7()}`;
}

export type IsoTimestamp = string;
export type Sha256Hex = string;

/** Integer USD micro-units (1 USD = 1_000_000 micros). Never use floating point for money (§6.2). */
export type UsdMicros = number;

export function assertSafeNonNegInt(val: number, field: string): number {
  if (!Number.isSafeInteger(val) || val < 0) {
    throw new Error(`${field} must be a non-negative safe integer, got ${val}`);
  }
  return val;
}

export function formatUsdMicros(micros: UsdMicros): string {
  const dollars = Math.floor(micros / 1_000_000);
  const cents = Math.floor((micros % 1_000_000) / 10_000);
  return `$${dollars}.${String(cents).padStart(2, '0')}`;
}

/** Deterministic Clock interface enabling fake-clock tests without sleeping (R2-008). */
export interface Clock {
  nowUtc(): Date;
  nowIso(): IsoTimestamp;
}

export class SystemClock implements Clock {
  nowUtc(): Date {
    return new Date();
  }
  nowIso(): IsoTimestamp {
    return new Date().toISOString();
  }
}

export class FakeClock implements Clock {
  private ms: number;
  constructor(startIso: string) {
    this.ms = Date.parse(startIso);
  }
  advanceSecs(secs: number): void {
    this.ms += secs * 1000;
  }
  set(iso: string): void {
    this.ms = Date.parse(iso);
  }
  nowUtc(): Date {
    return new Date(this.ms);
  }
  nowIso(): IsoTimestamp {
    return new Date(this.ms).toISOString();
  }
}
