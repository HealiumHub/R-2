# Architecture Decision Records (ADRs)

See [`../DECISION_TREE.md`](../DECISION_TREE.md) for the complete decision dependency tree and revert guides.

| ID | Title | Status | Summary |
|---|---|---|---|
| ADR-001..020 | Baseline architecture decisions (`ARCHITECTURE.md` §21) | Adopted (ADR-001 language superseded by ADR-025) | Dual authority (Git + Coordinator SQLite), BYOA, deterministic controls, cognitive debt backpressure, Sleep Mode, claim-evidence graph |
| ADR-021..024 | Initial Rust workspace baseline | Preserved on `feat/r2-initial-implementation` (PR #1) | Reference Rust implementation kept intact as revert point |
| **ADR-025** | **Pivot R-2 Harness to TypeScript (Node 22 + Official SDKs)** | **Accepted (Active)** | Strict TS pnpm monorepo, `zod@^4`, Node 22 `node:sqlite` WAL + backup, `@google/adk`, `@agentclientprotocol/sdk`, `@modelcontextprotocol/sdk`, Ink TUI |
