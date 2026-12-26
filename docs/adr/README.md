# Architecture Decision Records (ADRs)

This directory tracks architectural decisions for R-2. All baseline decisions (`ADR-001`–`ADR-020` from `ARCHITECTURE.md` §21) and concrete implementation baseline decisions (`ADR-021`–`ADR-024`) are indexed below. See [`../DECISION_TREE.md`](../DECISION_TREE.md) for the full dependency tree and revert guides.

| ID | Title | Status | Summary |
|---|---|---|---|
| ADR-001 | Local-first Rust TUI + separate daemon | Accepted | Ratatui TUI communicating over UI-independent daemon protocol |
| ADR-002 | Dual authority: Git common branch + Coordinator DB | Accepted | Accepted scientific records in Git; live leases/budgets/approvals in Coordinator SQLite |
| ADR-003 | Member-scoped task branches and worktrees | Accepted | Short-lived task branches from pinned accepted commit; no semantic auto-merge |
| ADR-004 | One Master Agent per member/project | Accepted | Single conversational surface per researcher; Coordinator mediates shared state |
| ADR-005 | Adapter abstraction over native agents and APIs | Accepted | Replaceable `AgentAdapter` trait; mock + manual + official APIs first |
| ADR-006 | Local owner-scoped BYOA credentials | Accepted | Zero shared model credentials; owner authorizes and revokes locally |
| ADR-007 | Deterministic authorization and budgets outside LLM | Accepted | Policy, RBAC, approvals, and reservations enforced in Rust harness |
| ADR-008 | Single coordinator + SQLite WAL initially | Accepted | Simple single-host hackathon deployment; explicit offline pause, no split-brain |
| ADR-009 | Content-addressed artifact store + Git manifests | Accepted | SHA-256 CAS with ACL and RightsGate; Git tracks lightweight manifests only |
| ADR-010 | Cognitive debt as review-backpressure proxy | Accepted | Unreviewed critical/standard packets gate dependent discretionary work |
| ADR-011 | Sleep Mode as finite hash-pinned plan + revocable lease | Accepted | Default off; exact task list, caps, expiry, deterministic offline kill switch |
| ADR-012 | Full-text-first rights-aware multi-source literature | Accepted | Explicit access/review status, RightsGate, visible browser handoff v1 |
| ADR-013 | Frozen protocols, immutable run manifests, claim graph | Accepted | Protocol revisions versioned; negative runs preserved; claims linked to evidence |
| ADR-014 | Narrative-first manuscript and section-scoped context | Accepted | Deterministic claim/metric/citation validation; selective scientific argument |
| ADR-015 | Deadline-aware planning with verification reserve | Accepted | Backwards planning from UTC deadline; narrow claims rather than drop rigor |
| ADR-016 | Explicit unknown usage and termination states | Accepted | Never encode unknown quota or unconfirmed stop as zero/stopped |
| ADR-017 | Verified sandbox isolation with supervised fallback | Accepted | Rootless container isolation for unattended work; supervised local fallback |
| ADR-018 | Private local state separated from team records | Accepted | Private chats/sessions stay local; chosen redacted summaries shared |
| ADR-019 | Human-controlled merges and external publication | Accepted | No bot merge to protected branch or autonomous submission |
| ADR-020 | Walking skeleton and deterministic mock first | Accepted | FIFO/priority scheduler + scripted mock adapter before speculative complexity |
| ADR-021 | Crate layout, UUIDv7 IDs, and RFC-8785 canonical hashing | Accepted | 12 focused workspace crates, UUIDv7 newtypes, sorted-key JSON + SHA-256 |
| ADR-022 | `rusqlite` bundled WAL persistence layer | Accepted | Synchronous `BEGIN IMMEDIATE` transactions and native SQLite Backup API |
| ADR-023 | Unix socket NDJSON IPC and Axum HTTP+SSE team API | Accepted | Owner-only `0600` local socket; revocable bearer-token HTTP+SSE team server |
| ADR-024 | Conservative provider integration and rights defaults | Accepted | Subscription CLI automation off by default; restricted content default-deny |
