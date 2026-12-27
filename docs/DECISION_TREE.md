# R-2 Implementation Decision Tree & Revert Log

> **Purpose:** Every open architectural question (`Q-01`–`Q-16` from `ARCHITECTURE.md` §24.1) and concrete implementation choice made while building R-2 is recorded here as a structured decision tree. Each node records **what was chosen**, **why**, **alternatives not taken**, **affected packages/files**, and **how to revert or pivot** if the team decides to change direction later.
>
> **Language Pivot Note (`ADR-025`):** On 2026-12-26, the project owner approved pivoting the R-2 harness from Rust (`feat/r2-initial-implementation`, PR #1) to **TypeScript (Node 22 + strict TS + Zod + SQLite WAL + Ink TUI)** so R-2 can natively adopt first-party official agent SDKs (`@google/adk`, `@agentclientprotocol/sdk`, `@modelcontextprotocol/sdk`, `@google/genai`, OpenAI, Anthropic). The complete Rust implementation remains preserved on branch `feat/r2-initial-implementation` for one-command reversion.

## Decision Dependency Tree

```mermaid
flowchart TD
  ROOT[R-2 Implementation Baseline] --> D01[DEC-001v2: TypeScript Monorepo pnpm + Node 22]
  ROOT --> D02[DEC-002: Internal IDs = UUIDv7]
  ROOT --> D03[DEC-003: Canonical Hashing = RFC-8785 JCS + SHA-256]
  ROOT --> D04[DEC-004v2: Persistence = Node 22 node:sqlite WAL + Backup API]
  ROOT --> D05[DEC-005: Local IPC = Unix Socket NDJSON v1]
  ROOT --> D06[DEC-006v2: Team Network = Node HTTP + SSE + Bearer Tokens]

  D01 --> D07[DEC-007v2: Official SDK Adapters = @google/adk + @agentclientprotocol/sdk + MCP + REST + Mock + Manual]
  D01 --> D08[DEC-008: Sandbox = Rootless Container + Supervised Local Fallback]
  D01 --> D09[DEC-009v2: TUI = Ink React 19 MVU Reducer]
  D01 --> D10[DEC-010: Git Integration = System git/gh execFile argv wrapper]

  D04 --> D11[DEC-011: Artifact Store = Local CAS + Team HTTP Transport]
  D04 --> D12[DEC-012: Budget Accounting = Integer USD Micros + Unknown Holds]
  D04 --> D13[DEC-013: Cognitive Debt Defaults = 1 Critical / 3 Standard]

  D07 --> D14[DEC-014: Master Topology = 1 Master per Member/Project]
  D07 --> D15[DEC-015: Literature = arXiv + S2 + Local Import + Visible Handoff v1]
  D01 --> D16[DEC-016: Manuscript = Markdown/LaTeX + Sidecar Provenance + Markers]
  D08 --> D17[DEC-017: Sleep Mode = Strict Verified-Isolation Gate]
```

---

## Summary Table of Decisions

| Decision ID | Spec Ref | Topic | Chosen Option | Reversibility | Affected Packages |
|---|---|---|---|---|---|
| `DEC-001v2` | Q-04, ADR-025 | Language & workspace layout | **TypeScript (Node 22, strict ESM, pnpm monorepo, 12 packages `@r2/*`)** — *User-Confirmed Pivot* | Instant revert to Rust via `git checkout feat/r2-initial-implementation` | `package.json`, `packages/*` |
| `DEC-002` | §6.2, R2-002 | Internal ID format | UUIDv7 (RFC 9562 time-ordered) with domain prefixes (`prj-...`, `task-...`) | Easy (isolated in `@r2/core`) | `@r2/core`, `@r2/store` |
| `DEC-003` | §6.4, §18.5 | Canonical payload hashing | Deterministic sorted-key canonical JSON (JCS-aligned) + SHA-256 (`node:crypto`) | Easy (isolated in `@r2/core`) | `@r2/core` |
| `DEC-004v2` | §3.5, ADR-025 | SQLite engine | Node 22 built-in `node:sqlite` (`DatabaseSync`, WAL, `BEGIN IMMEDIATE`, native `backup()`) — zero `node-gyp` | Easy (isolated in `@r2/store`; swap to `better-sqlite3` or Postgres) | `@r2/store` |
| `DEC-005` | §18.3 | Local IPC framing & transport | Unix domain socket (`0600`), bounded NDJSON (max 4 MiB, `PROTOCOL_VERSION = 1`) | Easy (isolated in `@r2/protocol`, `@r2/runtime`) | `@r2/protocol`, `@r2/runtime` |
| `DEC-006v2` | Q-05, §18.3 | Team coordinator networking & auth | Node HTTP JSON + SSE (`/v1/...`), revocable SHA-256-hashed bearer tokens, TLS-ready | Easy (isolated in `@r2/runtime`) | `@r2/runtime`, `@r2/protocol` |
| `DEC-007v2` | Q-01, Q-02, ADR-025 | Provider SDKs & quota telemetry | **`@google/adk`**, **`@agentclientprotocol/sdk`** (ACP v1 for member native subscriptions), **`@modelcontextprotocol/sdk`** tool bridge, Gemini/OpenAI/Ollama/Anthropic REST, `MockAdapter`, `ManualAdapter`; explicit `Unknown` quota | Easy (pluggable `AgentAdapter` interface) | `@r2/agents` |
| `DEC-008` | Q-07, §12.4 | Execution sandbox backends | `SandboxBackend`: `RootlessContainerSandbox` (Docker/Podman) + `SupervisedLocalSandbox` (explicitly non-unattended) | Easy (interface-based) | `@r2/runtime` |
| `DEC-009v2` | Q-03, §17, ADR-025 | TUI framework | **Ink (React 19)** with pure deterministic MVU reducer; daemon protocol UI-agnostic | Easy (`@r2/tui` only depends on `@r2/core` & `@r2/protocol`) | `@r2/tui`, `@r2/cli` |
| `DEC-010` | Q-06, §4.2 | Git & GitHub integration | System `git` / `gh` via direct `execFileSync` argv arrays (zero shell interpolation) | Easy (isolated in `@r2/git`) | `@r2/git` |
| `DEC-011` | Q-08, §5.3 | Artifact store backend | Local SHA-256 CAS with staging + SecretScanner + RightsGate + SQLite ACL; team HTTP endpoints | Easy (`ArtifactCas` in `@r2/store`) | `@r2/store`, `@r2/runtime` |
| `DEC-012` | §11.1–11.3 | Monetary & budget accounting | Integer `UsdMicros` (`Number.isSafeInteger`, `>= 0`), `BEGIN IMMEDIATE` reservations + uncertainty holds | Moderate (core ledger invariant) | `@r2/core`, `@r2/store` |
| `DEC-013` | Q-11, §9.1 | Cognitive debt backpressure | Configurable defaults: `maxUnreviewedCritical = 1`, `maxUnreviewedStandard = 3` | Trivial (`r2.yaml`) | `@r2/core`, `@r2/policy` |
| `DEC-014` | Q-16, §8.1 | Master Agent topology | One Master per member/project; Coordinator is sole shared authority | Moderate (architectural) | `@r2/agents`, `@r2/runtime` |
| `DEC-015` | Q-09, Q-10, §14 | Literature & browser handoff | `ArxivSource`, `SemanticScholarSource`, local import, visible browser handoff v1 (default-deny restricted AI/sharing) | Easy (pluggable `LiteratureSource`) | `@r2/literature` |
| `DEC-016` | Q-15, §16 | Manuscript format & validation | Markdown/LaTeX drafts + sidecar provenance + `[[claim:...]]`/`[[metric:...]]` deterministic compiler/validator | Easy (isolated in `@r2/manuscript`) | `@r2/manuscript` |
| `DEC-017` | Q-13, §13 | Sleep Mode safety controls | Finite canonical-hash-pinned `SleepPlan`; blocks on unknown quota or unverified isolation; never auto-resumes | Easy (policy gate in `@r2/policy` & `@r2/runtime`) | `@r2/policy`, `@r2/runtime` |
| `DEC-018` | Q-12, Q-14 | Sprint reserves & fixtures | 8h reserve for 72h sprint (6h for 48h), conservative unset budgets in `r2 init`, zero-key deterministic test suite | Trivial (template/config) | `@r2/git`, tests |

---

## Key Revert & Pivot Guides

### Reverting `DEC-001v2` (TypeScript -> Rust)
- The full 12-crate Rust implementation (25/25 passing tests, 0 clippy warnings, live runtime verified) is preserved intact on branch `feat/r2-initial-implementation` ([PR #1](https://github.com/HealiumHub/R-2/pull/1)).
- To revert completely back to Rust: `git checkout feat/r2-initial-implementation`.

### Pivoting `DEC-004v2` (`node:sqlite` -> `better-sqlite3` or PostgreSQL)
- All SQL lives inside `packages/r2-store/src/db.ts`. Swap `DatabaseSync` to `better-sqlite3` or `pg` without touching `@r2/core`, `@r2/policy`, `@r2/runtime`, or `@r2/tui`.

### Pivoting `DEC-007v2` (Adding/Replacing Agent SDKs)
- Every provider implements the `AgentAdapter` interface in `packages/r2-agents/src/traits.ts`.
- Adding Claude Agent SDK (`@anthropic-ai/claude-agent-sdk`), OpenAI Agents SDK (`@openai/agents`), or Vercel AI SDK requires only adding one adapter file in `packages/r2-agents/src/` and registering it in the adapter catalog.

### Pivoting `DEC-009v2` (Ink TUI -> Web UI / Desktop Electron / Tauri)
- `@r2/tui` depends strictly on `@r2/core` and `@r2/protocol` (never SQLite). Any web/desktop UI can talk directly to `LocalIpcServer` (Unix socket) or `TeamHttpServer` (`/v1/...` + SSE) using the exact same TypeScript types.
