# ADR-023: Local Unix Socket NDJSON IPC and Team Axum HTTP+SSE API

- **Status:** Accepted (reversible via `docs/DECISION_TREE.md` DEC-005, DEC-006)
- **Date:** 2026-12-26
- **Related:** `R2-006`, `R2-018`, `R2-043`, `Q-05`, §3.3, §18.3

## Context
R-2 requires one semantic command/event API across both Profile A (local daemon) and Profile B (team hackathon coordinator), with no exposed localhost admin listener by default and verified server-side actor identity in team mode.

## Decision
1. **Local IPC (`r2d`):** Unix domain socket created with `0600` file permissions, carrying bounded newline-delimited JSON frames (max 4 MiB) using versioned `r2-protocol` envelopes (`PROTOCOL_VERSION = 1`).
2. **Team Coordinator (`r2 coordinator serve`):** Axum HTTPS/HTTP JSON command + snapshot + worker + artifact endpoints and SSE event stream (`GET /v1/projects/{id}/events?after=N`). Authentication uses cryptographically random bearer tokens stored as SHA-256 digests in SQLite and mapped server-side to member/worker identities.

## Consequences
- Identical `CommandEnvelope` and `Event` contracts across local and team deployments.
- Client-supplied actor headers/fields are never trusted; revoked tokens fail immediately.
- Reconnecting UI clients resume cleanly from `(snapshot, cursor)`.
