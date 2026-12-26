# R-2 Implementation Decision Tree & Revert Log

> **Purpose:** Every open architectural question (`Q-01`–`Q-16` from `ARCHITECTURE.md` §24.1) and concrete implementation choice made while building R-2 is recorded here as a structured decision tree. Each node records **what was chosen**, **why**, **alternatives not taken**, **affected crates/files**, and **how to revert or pivot** if the team decides to change direction later.

## Decision Dependency Tree

```mermaid
flowchart TD
  ROOT[R-2 Implementation Baseline] --> D01[DEC-001: Workspace Crate Layout]
  ROOT --> D02[DEC-002: Internal IDs = UUIDv7]
  ROOT --> D03[DEC-003: Canonical Hashing = RFC-8785 JCS + SHA-256]
  ROOT --> D04[DEC-004: Persistence = rusqlite bundled + WAL]
  ROOT --> D05[DEC-005: Local IPC = Unix Socket NDJSON v1]
  ROOT --> D06[DEC-006: Team Network = Axum HTTP + SSE + Bearer Tokens]

  D01 --> D07[DEC-007: Agent Adapters = Mock + Manual + OpenAI/Anthropic API]
  D01 --> D08[DEC-008: Sandbox = Rootless Container + Supervised Local Fallback]
  D01 --> D09[DEC-009: TUI = Ratatui + Crossterm MVU Reducer]
  D01 --> D10[DEC-010: Git Integration = System git/gh argv wrapper]

  D04 --> D11[DEC-011: Artifact Store = Local CAS + Team HTTP Transport]
  D04 --> D12[DEC-012: Budget Accounting = Integer USD Micros + Unknown Holds]
  D04 --> D13[DEC-013: Cognitive Debt Defaults = 1 Critical / 3 Standard]

  D07 --> D14[DEC-014: Master Topology = 1 Master per Member/Project]
  D07 --> D15[DEC-015: Literature = arXiv + S2 + Crossref/Unpaywall + Visible Handoff v1]
  D01 --> D16[DEC-016: Manuscript = Markdown/LaTeX + Sidecar Provenance + Markers]
  D08 --> D17[DEC-017: Sleep Mode = Strict Verified-Isolation Gate]
```

---

## Summary Table of Decisions

| Decision ID | Spec Ref | Topic | Chosen Option | Reversibility | Affected Crates |
|---|---|---|---|---|---|
| `DEC-001` | Q-04, §18.1 | Workspace crate count & boundaries | 12 focused crates matching §18.1 (`r2-core`..`r2-cli`), zero empty crates | Easy (Cargo workspace refactor) | `Cargo.toml`, `crates/*` |
| `DEC-002` | §6.2, R2-002 | Internal ID format | UUIDv7 (`uuid` crate with `v7` feature) + newtype wrappers | Moderate (ID type alias in `r2-core`) | `r2-core`, `r2-store` |
| `DEC-003` | §6.4, §18.5 | Canonical payload hashing | Deterministic sorted-key canonical JSON (JCS-compatible) + SHA-256 | Easy (isolated in `r2-core::canonical`) | `r2-core` |
| `DEC-004` | §3.5, R2-002 | SQLite crate | `rusqlite` (`bundled`, `backup`) wrapped in `Mutex`/blocking pool | Moderate (isolated in `r2-store`) | `r2-store` |
| `DEC-005` | §18.3 | Local IPC framing & transport | Unix domain socket (`0600`), bounded newline-delimited JSON (max 4 MiB) | Easy (isolated in `r2-protocol` + `r2-runtime::ipc`) | `r2-protocol`, `r2-runtime` |
| `DEC-006` | Q-05, §18.3 | Team coordinator networking & auth | Axum REST JSON + SSE (`/v1/...`), revocable SHA-256-hashed bearer tokens, TLS-ready | Easy (isolated in `r2-runtime::server`) | `r2-runtime`, `r2-protocol` |
| `DEC-007` | Q-01, Q-02 | First provider adapters & quota telemetry | `mock` (CI), `manual` (safe fallback), `openai-api`, `anthropic-api`; explicit `Unknown` quota | Easy (pluggable `AgentAdapter` trait) | `r2-agents` |
| `DEC-008` | Q-07, §12.4 | Execution sandbox backends | `SandboxBackend` trait: `RootlessContainerSandbox` (Docker/Podman) + `SupervisedLocalSandbox` (no unattended!) | Easy (trait-based backend) | `r2-runtime::sandbox` |
| `DEC-009` | Q-03, §17 | UI framework | Ratatui + Crossterm TUI with pure MVU reducer; daemon API UI-agnostic | Easy (UI only depends on `r2-protocol`) | `r2-tui`, `r2-cli` |
| `DEC-010` | Q-06, §4.2 | Git & GitHub integration | System `git` / `gh` via direct `Command::args` (zero shell interpolation); warn/fail-closed on missing branch protection | Easy (isolated in `r2-git`) | `r2-git` |
| `DEC-011` | Q-08, §5.3 | Artifact store backend | Local SHA-256 CAS with staging + RightsGate + ACL table; team HTTP upload/download endpoints | Easy (`ArtifactStore` trait in `r2-store`) | `r2-store`, `r2-runtime` |
| `DEC-012` | §11.1–11.3 | Monetary & budget accounting | Integer `UsdMicros(u64)` (1e-6 USD), checked math, `BEGIN IMMEDIATE` reservations + uncertainty holds | Moderate (core ledger invariant) | `r2-core`, `r2-store` |
| `DEC-013` | Q-11, §9.1 | Cognitive debt backpressure thresholds | Configurable defaults: `max_unreviewed_critical = 1`, `max_unreviewed_standard = 3` | Trivial (config field in `r2.yaml`) | `r2-core`, `r2-policy` |
| `DEC-014` | Q-16, §8.1 | Master Agent topology | One Master per member/project; Coordinator is sole shared authority | Moderate (architectural) | `r2-agents`, `r2-runtime` |
| `DEC-015` | Q-09, Q-10, §14 | Literature sources & browser handoff | `arXiv` + `SemanticScholar` + `Crossref` + `Unpaywall` + local import; visible browser handoff v1 (open URL + manual import, deny unknown AI/redistribution) | Easy (pluggable `LiteratureSource` trait) | `r2-literature` |
| `DEC-016` | Q-15, §16 | Manuscript format & validation | Markdown + LaTeX templates, BibTeX, sidecar provenance map, `[[claim:...]]` / `[[metric:...]]` markers compiled & checked deterministically | Easy (isolated in `r2-manuscript`) | `r2-manuscript` |
| `DEC-017` | Q-13, §13 | Sleep Mode safety & autonomous planning | Bounded DAG + exact hash-pinned `SleepPlan`; blocks on unknown quota or unverified isolation; never auto-resumes after restart | Easy (policy gate in `r2-policy` / `r2-runtime`) | `r2-policy`, `r2-runtime` |
| `DEC-018` | Q-12, Q-14 | Default sprint reserve & benchmark fixture | Default 8h reserve for 72h sprint (6h for 48h), conservative unset budgets in `r2 init`, deterministic mock + Python mini-benchmark fixtures | Trivial (template/config) | `r2-git`, `fixtures/` |

---

## Detailed Decision Records & Revert Guides

### DEC-001: Workspace Crate Layout (Addresses Q-04)
- **Decision:** Implement the full 12-crate workspace from `ARCHITECTURE.md` §18.1 (`r2-core`, `r2-policy`, `r2-store`, `r2-protocol`, `r2-agents`, `r2-git`, `r2-literature`, `r2-science`, `r2-manuscript`, `r2-runtime`, `r2-tui`, `r2-cli`), with real, non-empty, tested implementations in every crate.
- **Alternatives Considered:**
  1. Single monolithic crate (faster initial setup, weaker enforcement of dependency direction such as `r2-tui` never touching SQLite).
  2. 5-crate combined workspace (`core`, `store`, `runtime`, `agents`, `cli`).
- **Why Chosen:** Enforces §18.1's strict acyclic dependency boundaries at compile time (`r2-core` has zero DB/UI/HTTP deps; `r2-tui` cannot import `r2-store`).
- **How to Revert:** Merge domain crates (`r2-git`, `r2-literature`, `r2-science`, `r2-manuscript`) as modules under `r2-runtime` or `r2-core` and update workspace `Cargo.toml` members.

### DEC-002: Internal Identifier Format (Addresses §6.2, R2-002)
- **Decision:** Use **UUIDv7** (`uuid` crate with `v7`, `serde` features) wrapped in distinct strongly-typed newtype structs (`ProjectId`, `TaskId`, `AttemptId`, etc.) formatted with readable prefixes in debug/display where helpful, alongside centrally allocated human aliases (e.g., `TASK-0001`, `EXP-0001`).
- **Alternatives Considered:** ULID (`ulid` crate), opaque random UUIDv4.
- **Why Chosen:** UUIDv7 is time-ordered (B-tree friendly in SQLite), RFC 9562 standardized, and widely interoperable with SQL/JSON tooling.
- **How to Revert:** Change the inner field of the `define_id!` macro in `crates/r2-core/src/id.rs` from `uuid::Uuid` to `ulid::Ulid` and update string parsing; all public types remain strongly typed newtypes.

### DEC-003: Canonical Payload Hashing (Addresses §6.4, §18.5, INV-12)
- **Decision:** Canonicalize any `Serialize` struct to a deterministic UTF-8 JSON byte sequence with lexicographically sorted object keys, no insignificant whitespace, and explicit rejection of non-finite floats (NaN/Infinity), then compute SHA-256 (`sha2` crate).
- **Alternatives Considered:** CBOR canonical encoding, hashing raw YAML text (explicitly forbidden by §18.5).
- **Why Chosen:** Human-inspectable, RFC 8785 (JCS) aligned, zero YAML formatting sensitivity, deterministic across platforms.
- **How to Revert:** Replace `canonical_json_bytes` in `crates/r2-core/src/canonical.rs` and bump `schema_version` / hash algorithm tag (`sha256-jcs-v1` -> `sha256-cbor-v1`).

### DEC-004: SQLite Access Crate (Addresses §3.5, R2-002)
- **Decision:** Use `rusqlite` with `bundled` and `backup` features behind a clean repository layer (`Store`) using WAL mode, `PRAGMA foreign_keys = ON`, `BEGIN IMMEDIATE` for write transactions, and `tokio::task::spawn_blocking` when invoked from async runtimes.
- **Alternatives Considered:** `sqlx` (async compile-time checked SQLite).
- **Why Chosen:** `rusqlite` provides direct access to SQLite's `BEGIN IMMEDIATE` transaction control (critical for atomic budget reservations under §11.3), native access to SQLite's online Backup API (§18.2), zero compile-time `DATABASE_URL` friction, and bundled SQLite 3 with predictable behavior across macOS and Linux.
- **How to Revert:** Because all SQL lives strictly inside `crates/r2-store`, swap `Store` internals to `sqlx::SqlitePool` without touching any other crate.

### DEC-005: Local IPC Protocol (Addresses §18.3)
- **Decision:** Local daemon (`r2d`) listens on a Unix domain socket with `0600` owner-only permissions (`$XDG_RUNTIME_DIR/r2/r2d.sock` or `<project>/.r2/local/r2d.sock`). Wire format is newline-delimited JSON (`NDJSON`) with a hard 4 MiB frame cap and explicit `protocol_version: 1`.
- **Alternatives Considered:** Length-prefixed binary framing, gRPC/tonic, localhost TCP.
- **Why Chosen:** §3.5 explicitly forbids an exposed localhost admin listener by default. NDJSON over Unix socket is trivial to debug, zero-dependency, and supports streaming event subscriptions naturally.
- **How to Revert:** Swap framing codec in `crates/r2-protocol/src/framing.rs` and transport listener in `crates/r2-runtime/src/ipc.rs`.

### DEC-006: Team Coordinator API & Authentication (Addresses Q-05, §18.3)
- **Decision:** Axum HTTP JSON + Server-Sent Events (SSE) implementing the exact `/v1/...` routes from §18.3. Member and worker tokens are cryptographically random bearer tokens stored hashed (SHA-256) in SQLite, mapped server-side to verified member/worker identities (never trusting client-supplied `actor_id`), with administrator-issued invitations and immediate revocation. Supports TLS termination via reverse proxy or direct rustls config.
- **Alternatives Considered:** mTLS client certificates, WebSockets, OAuth device flow inside coordinator.
- **Why Chosen:** Simple single-host hackathon deployment (§3.3 Profile B), easy to test deterministically in-process, directly supports `r2 join` and worker revocation without external identity SaaS.
- **How to Revert:** Replace auth middleware in `crates/r2-runtime/src/server.rs` with GitHub OAuth / mTLS extractor while keeping the exact `Coordinator` command engine intact.

### DEC-007: Provider Adapters & Quota Telemetry (Addresses Q-01, Q-02, §10) — *User-Confirmed*
- **Decision:** Keep R-2's deterministic harness in pure Rust (zero third-party agent framework lock-in) and ship 6 pluggable `AgentAdapter` implementations in `r2-agents`:
  1. `MockAdapter` — deterministic scripted fixtures (success, failure, timeout, cancel, unknown usage, prompt injection) for zero-network CI.
  2. `ManualAdapter` — exports a scoped task prompt bundle to disk and imports/validates structured JSON/YAML results; safe fallback for any personal subscription that cannot legally be automated.
  3. `AcpAdapter` — Agent Client Protocol (ACP v1 JSON-RPC 2.0 over stdio, interoperable with `agent-client-protocol` v1 schema) so members can connect local ACP-compatible coding agents (Claude Code, Codex, Gemini CLI, Goose) using their own native subscription login without sharing keys (`INV-04`), with R-2 mediating every tool/permission request.
  4. `GeminiApiAdapter` — official Google Gemini `generateContent` REST API using member-local `GEMINI_API_KEY`.
  5. `OpenAiApiAdapter` — official OpenAI Chat Completions API (and local Ollama/vLLM/LM Studio endpoints via custom `base_url`) using member-local `OPENAI_API_KEY` (optional for local models).
  6. `AnthropicApiAdapter` — official Anthropic Messages HTTP API using member-local `ANTHROPIC_API_KEY`.
  Unattended Sleep Mode for subscription CLIs remains gated off by default unless explicitly verified and opted-in, and missing vendor quota telemetry is always reported as `ObservationQuality::Unknown` (never fabricated).
- **Alternatives Considered:** Adopting `adk-rust`, running official Google ADK (Python/TypeScript) as a sidecar worker, or shelling out to subscription CLIs without ACP permission mediation.
- **Why Chosen:** Confirmed by user — keeps a single fast native Rust binary, avoids framework coupling, lets members bring subscriptions (ACP/Manual), local models (Ollama), or API keys (Gemini/OpenAI/Anthropic), and strictly obeys `INV-04`, `INV-07`, and `ADR-007`.
- **How to Revert / Extend:** Add an `adk-rust` or Python Google ADK sidecar implementing `r2_agents::AgentAdapter` in `crates/r2-agents/src/` without touching any other crate.

### DEC-008: Execution Sandbox Strategy (Addresses Q-07, §12.4)
- **Decision:** Define `SandboxBackend` trait with two implementations:
  1. `RootlessContainerSandbox` — invokes `docker` or `podman` with `--network=none`, `--read-only`, `--cap-drop=ALL`, `--security-opt=no-new-privileges`, explicit `--memory`/`--cpus`, read-only input mounts, and writable staging output mount. Reports `is_verified_isolation() = true` only after passing a runtime capability probe.
  2. `SupervisedLocalSandbox` — runs in an isolated process group (`setsid` + `killpg` cleanup), cleared environment (`env_clear()`, no ambient secrets/HOME), bounded wall-clock timeout, bounded stdout/stderr capture, and symlink-safe path checks. Explicitly reports `is_verified_isolation() = false` so **Sleep Mode / unattended execution refuses to use it** unless `allow_unattended_without_verified_isolation: true` is explicitly approved.
- **Alternatives Considered:** Treating Git worktrees as isolation (forbidden by §12.4), Linux-only `bubblewrap`/`nsjail`.
- **Why Chosen:** Works cleanly on both Linux and macOS, passes canary-secret isolation tests, and never makes false isolation claims (`ADR-017`).
- **How to Revert / Extend:** Implement `SandboxBackend` for `bubblewrap` (Linux) or Apple Virtualization / Lima (macOS) in `crates/r2-runtime/src/sandbox.rs`.

### DEC-009: Native Rust TUI & UI Independence (Addresses Q-03, §17)
- **Decision:** Implement Ratatui + Crossterm TUI (`r2-tui`) using a pure Elm/MVU reducer (`UiState` + `UiAction` -> state update + `UiEffect`), completely decoupled from SQLite (`r2-tui` depends only on `r2-core` and `r2-protocol`). All critical screens (`Conversation`, `Status`, `Evidence`, `Team`, `Budget`, `Sleep`, `Emergency Stop`) and keyboard shortcuts (`F1`–`F5`, `F12`, `A`/`R`/`D`) work without mouse or LLM calls. Untrusted output is stripped of ANSI/control escape sequences before rendering.
- **Alternatives Considered:** `egui` desktop GUI, web SPA.
- **Why Chosen:** Matches `ADR-001` and §17.4; pure reducer allows full headless unit/snapshot testing.
- **How to Revert:** Build an `egui` or web frontend crate that speaks the exact same `r2-protocol` commands/events to `r2d`.

### DEC-010: Git & GitHub Adapter (Addresses Q-06, §4.2–4.3)
- **Decision:** Wrap system `git` and optional `gh` binaries via `std::process::Command` with explicit argument arrays (never `sh -c`). `r2 init` defaults to `--local-only` or requires explicit preview + confirmation for remote GitHub creation (defaulting to `private`). Branch protection check probes repository rulesets; in local-only mode warns and uses local convention; in strict team mode fails closed if protection is unsupported.
- **Alternatives Considered:** `git2` (libgit2 C bindings), Octocrab GitHub REST client.
- **Why Chosen:** Matches §3.5 ("System `git`, optionally `gh` — reuse mature auth workflows; no shell interpolation") and avoids OpenSSL/libgit2 cross-compilation/SSH-agent issues.
- **How to Revert:** Swap internals of `crates/r2-git` to `gix` (gitoxide) or `octocrab` behind the existing `GitAdapter` trait.

### DEC-011: Content-Addressed Artifact Store (Addresses Q-08, §5.3)
- **Decision:** Local filesystem CAS (`<data_dir>/artifacts/blobs/<sha256_prefix>/<sha256>`) with staging directory, mandatory SHA-256 verification, configurable max byte limit, secret scan, RightsGate check, and per-artifact SQLite ACL rows. Team mode exposes authenticated HTTP `/v1/artifacts/stage` and `/v1/artifacts/{id}` endpoints over the same store.
- **Alternatives Considered:** S3/MinIO object storage from day 1, Git LFS.
- **Why Chosen:** Zero external infrastructure for local and single-host team hackathons (`ADR-009`, `NFR-07`).
- **How to Revert:** Implement `BlobBackend` for S3-compatible object storage in `crates/r2-store/src/artifacts.rs`.

### DEC-012: Budget Accounting & Reservation Semantics (Addresses §11)
- **Decision:** Represent API money exclusively as `UsdMicros(u64)` (1 USD = 1,000,000 micros), tokens and bytes as `u64`, durations as `u64` seconds, with checked integer arithmetic throughout (`checked_add`/`checked_sub`). Reservations execute inside SQLite `BEGIN IMMEDIATE` transactions; unknown quotas block unattended/Sleep Mode dispatch (`unknown_budget_policy: block_unattended`). Overruns are explicitly recorded and freeze further spending on that account without falsifying ledger amounts.
- **Alternatives Considered:** `f64` dollars (explicitly forbidden by §6.2), optimistic concurrency retries.
- **Why Chosen:** Guarantees `INV-07` and `INV-13` with zero floating-point drift.
- **How to Revert:** Ledger schema is versioned; migrating to PostgreSQL `SERIALIZABLE` transactions keeps identical domain semantics.

### DEC-013: Cognitive Debt Backpressure Thresholds (Addresses Q-11, §9.1)
- **Decision:** Default to `max_unreviewed_critical_packets_per_member = 1` and `max_unreviewed_standard_packets_per_member = 3`, configurable per project in `r2.yaml`. Exceeding either threshold blocks **new dependent discretionary work** while allowing already-approved independent leases to finish and never suppressing safety/stop/cost alerts.
- **Alternatives Considered:** Blocking all tasks globally, or notification-only without dispatch gating.
- **Why Chosen:** Directly implements `FR-08` and `ADR-010`.
- **How to Revert:** Adjust values in `r2.yaml` or extend `CognitiveDebtPolicy` in `crates/r2-policy/src/review.rs`.

### DEC-014: Master Agent Topology (Addresses Q-16, §8.1)
- **Decision:** One conversational `MasterAgentService` per member per project, backed by deterministic layered context assembly (Policy -> Project -> Task -> Recent State -> On-Demand Retrieval) and typed tool dispatch through the Coordinator. Lead's Master gets team-coordination read visibility, not root bypass privileges.
- **Alternatives Considered:** Single shared global Master chat room.
- **Why Chosen:** Prevents conversation interleaving noise and preserves member credential/privacy boundaries (`ADR-004`, `ADR-018`).
- **How to Revert:** Add a shared-thread conversation ID in `r2-agents::master` if team evaluation shows demand for a shared chat channel.

### DEC-015: Literature Discovery & Visible Browser Handoff (Addresses Q-09, Q-10, §14)
- **Decision:** Implement `LiteratureSource` trait with:
  - `ArxivSource` (Atom API XML parsing)
  - `SemanticScholarSource` (Academic Graph JSON API)
  - `CrossrefSource` (DOI metadata reconciliation)
  - `UnpaywallResolver` (legal OA location discovery)
  - `LocalImportSource` (user-provided files with SHA-256 and mandatory data-class selection)
  - `VisibleBrowserHandoff` v1: opens authorized landing URL in user's browser (or emits exact URL for manual opening), awaits human login/manual download/import and explicit rights declaration. Never scrapes behind paywalls, never exports cookies, and defaults restricted/unknown content to `external_model_processing: Denied` and `team_redistribution: Denied`.
- **Alternatives Considered:** Headless Playwright/CDP scraper (violates §14.7 & publisher terms).
- **Why Chosen:** Strictly upholds `INV-11`, `FR-12`, `FR-13`, `FR-14`, and `ADR-012`.
- **How to Revert / Extend:** Add `ConsensusSource` or `OpenAlexSource` implementing `LiteratureSource` in `crates/r2-literature/src/`.

### DEC-016: Manuscript Architecture & Provenance Validation (Addresses Q-15, §16)
- **Decision:** Support Markdown and LaTeX section drafts with sidecar provenance mapping and inline drafting markers `[[claim:<id>]]` and `[[metric:<run_id>/<metric_name>]]`. The deterministic validator verifies every claim reference is approved and non-stale, every numeric metric matches its immutable run artifact, required counterevidence is included, BibTeX keys exist in verified `PaperRecord`s, and flags unsupported superlatives (e.g., "SOTA", "100% novel") and undefined abbreviations as editorial warnings. Compiler strips internal markers into clean exportable source + generated tables.
- **Alternatives Considered:** Mandatory PDF compilation via TeXLive on every check.
- **Why Chosen:** Keeps core validation 100% deterministic and zero-TeX-dependency (`Q-15`); PDF builds remain optional external steps on the validated source bundle.
- **How to Revert:** Add a `tectonic`/`latexmk` isolated build runner in `crates/r2-manuscript/src/build.rs`.

### DEC-017: Sleep Mode Safety & Bounded Execution (Addresses Q-13, §13)
- **Decision:** Sleep Mode is **default OFF** and requires an immutable, canonical-hash-pinned `SleepPlan` listing exact `(task_id, task_revision, max_attempts)`, `expires_at_utc`, hard resource/cost limits, `allowed_workers`, `allowed_adapter_accounts`, and `forbidden_effects`. Activation fails closed if any budget is `Unknown` (`block_unattended`), isolation is unverified, or any task revision is stale. On stop/expiry/daemon restart, dispatch halts deterministically without calling any LLM, controllable jobs are cancelled, unconfirmed remote jobs are marked `TerminationUnknown`, and automatic resume is forbidden.
- **Alternatives Considered:** Open-ended overnight research loop with soft prompt guardrails.
- **Why Chosen:** Strictly satisfies `INV-01`, `INV-02`, `INV-10`, `FR-17`, and `ADR-011`.
- **How to Revert:** Policy flags in `r2.yaml` allow relaxing `allow_unattended_without_verified_isolation` for controlled local dev testing (explicitly warned), while core invariants remain enforced.

### DEC-018: Sprint Reserve Defaults & Benchmark Fixtures (Addresses Q-12, Q-14, §7.2)
- **Decision:** `r2 init` creates conservative templates with unset paid budgets (requiring explicit human authorization before paid/unattended spend), 8-hour verification reserve for 72h sprints (6h for 48h sprints), and ships a deterministic local benchmark fixture in `fixtures/` for E2E rehearsal without external API keys.
- **Alternatives Considered:** Pre-populating `$50` default spending limits (explicitly forbidden by §6.3!).
- **Why Chosen:** Prevents accidental spending authorization (`§6.3`) and guarantees offline deterministic E2E testing (`NFR-04`).
- **How to Revert:** Edit project templates in `crates/r2-git/src/templates.rs` or override per-project in `r2.yaml`.
