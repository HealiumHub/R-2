# ADR-022: SQLite Persistence via `rusqlite` Bundled WAL

- **Status:** Accepted (reversible via `docs/DECISION_TREE.md` DEC-004)
- **Date:** 2026-12-26
- **Related:** `R2-002`, `R2-005`, `INV-13`, `ADR-008`, §3.5, §11.3, §18.2

## Context
The Coordinator is the sole writer for shared runtime state (tasks, leases, atomic budget reservations, approvals, events, idempotency receipts, and outbox). §11.3 explicitly calls for SQLite `BEGIN IMMEDIATE` transactions and §18.2 requires SQLite's online Backup API rather than raw WAL file copies.

## Decision
Use `rusqlite` with `bundled` and `backup` features behind `crates/r2-store`. Configure `PRAGMA journal_mode = WAL`, `PRAGMA foreign_keys = ON`, `PRAGMA synchronous = NORMAL`, and `PRAGMA busy_timeout = 5000`. Wrap write transactions in `TransactionBehavior::Immediate`.

## Alternatives
- `sqlx` SQLite: async ergonomic API, but lacks direct SQLite online backup API bindings and adds compile-time macro database friction.

## Consequences
- Single self-contained binary with bundled SQLite 3 on Linux and macOS.
- Atomic budget reservation and lease fencing are trivially serialized without SQLITE_BUSY upgrade deadlocks.
- Easy to swap inside `r2-store` if PostgreSQL is needed in Profile C.
