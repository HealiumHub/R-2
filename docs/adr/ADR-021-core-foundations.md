# ADR-021: Workspace Crate Layout, UUIDv7 Identifiers, and Canonical JSON Hashing

- **Status:** Accepted (baseline implementation; reversible via `docs/DECISION_TREE.md` DEC-001, DEC-002, DEC-003)
- **Date:** 2026-12-26
- **Related:** `R2-001`, `R2-002`, `Q-04`, `INV-12`, §6.2, §18.1, §18.5

## Context
R-2 requires strict dependency boundaries (domain types independent of DB/UI/providers, UI independent of DB internals), sortable globally unique internal IDs, and deterministic canonical hashes for approvals, specs, protocols, and sleep plans that do not depend on YAML formatting.

## Decision
1. **Workspace Layout:** Create 12 focused crates matching `ARCHITECTURE.md` §18.1 (`r2-core`, `r2-policy`, `r2-store`, `r2-protocol`, `r2-agents`, `r2-git`, `r2-literature`, `r2-science`, `r2-manuscript`, `r2-runtime`, `r2-tui`, `r2-cli`), with zero empty stub crates.
2. **Identifiers:** Use UUIDv7 (`uuid` crate with `v7` feature) wrapped in strongly typed newtype structs (`ProjectId`, `TaskId`, `AttemptId`, etc.). Human-readable aliases (`TASK-0001`, `EXP-0001`) are separate non-authoritative fields.
3. **Canonical Hashing:** Serialize payloads via `serde_json::Value`, recursively sort object keys lexicographically, reject non-finite numbers, encode compact UTF-8 JSON without whitespace, and hash with SHA-256 (`sha2`).

## Consequences
- Compile-time enforcement prevents `r2-tui` from reading SQLite directly or `r2-core` from pulling in network/DB crates.
- UUIDv7 provides monotonic B-tree index locality in SQLite.
- Approval payload hashes are invariant across YAML/JSON formatting differences.
