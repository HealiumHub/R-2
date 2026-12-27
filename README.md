# R-2 — Collaborative, Human-Supervised Research Operating System (TypeScript)

R-2 is a collaborative, human-supervised research harness and command center for small research teams (1–6 researchers) executing rigorous 48–72-hour research sprints under strict evidence, budget, rights, and human-approval constraints.

> **Architecture Specification:** [ARCHITECTURE.md](ARCHITECTURE.md)  
> **Decision Tree & Revert Guide:** [docs/DECISION_TREE.md](docs/DECISION_TREE.md)  
> **TypeScript Pivot Decision:** [docs/adr/ADR-025-typescript-pivot.md](docs/adr/ADR-025-typescript-pivot.md) (Rust baseline preserved on `feat/r2-initial-implementation` / PR #1)

## Workspace Structure (`pnpm` + Node 22 + Strict TypeScript)

```text
packages/
├── r2-core/        # UUIDv7 IDs, integer USD micros, canonical SHA-256 hashing, Zod r2.yaml validation, DAG & sprint planner, pure task/sleep reducers
├── r2-policy/      # RBAC + human-only enforcement, path guards, RightsGate, SecretScanner, canonical approval hashing, cognitive debt, Sleep Mode validation
├── r2-store/       # Node 22 built-in node:sqlite WAL, native online backup(), atomic BEGIN IMMEDIATE reservations & fencing, ArtifactCas
├── r2-protocol/    # Versioned IPC/HTTP command envelopes, snapshots, and bounded NDJSON framing
├── r2-agents/      # Official @google/adk, @agentclientprotocol/sdk (ACP v1), @modelcontextprotocol/sdk tools, OpenAI/Ollama REST, MockAdapter, ManualAdapter, MasterAgent context assembly
├── r2-git/         # §5.1 research repo scaffolding, safe direct-argv git/gh wrapper, member task worktrees, secret scanner, spec-impact checks
├── r2-literature/  # arXiv & Semantic Scholar sources, version-aware dedup, visible browser handoff v1, rights-aware local import, novelty matrix
├── r2-science/     # Frozen protocols, ExperimentRun validation, independent metric recomputation, claim-evidence invalidation, reproduction bundles
├── r2-manuscript/  # Section-scoped context, [[claim:...]]/[[metric:...]] compiler, NFR-06 validator, verified Markdown tables
├── r2-runtime/     # Authoritative Coordinator engine, SupervisedLocal & RootlessContainer sandboxes, 0600 Unix-socket daemon, HTTP + SSE Team Server
├── r2-tui/         # Ink (React 19) terminal command center with pure MVU reducer & ANSI sanitization
└── r2-cli/         # Unified `r2` CLI binary
```

## Quick Start

```bash
pnpm install
pnpm build
pnpm test

# Inspect runtime, sandboxes, and official BYOA SDK adapters (zero paid calls)
pnpm r2 doctor
pnpm r2 agent list

# Initialize a local research sprint
pnpm r2 --project-dir /tmp/demo-sprint init --name "Feature Reuse Sprint" --question "Does adaptive caching reduce latency?"
pnpm r2 --project-dir /tmp/demo-sprint budget set-usd --usd 15
pnpm r2 --project-dir /tmp/demo-sprint open
```

## Bring Your Own Agent (BYOA) — Subscriptions vs. API Keys

Each researcher brings their **own local account** (zero shared team credentials, `INV-04`):
1. **Official Google ADK (`@google/adk`)** — native `LlmAgent` + `InMemoryRunner` + policy-mediated `FunctionTool` with member-local `GEMINI_API_KEY`.
2. **Personal Subscription CLI via ACP (`@agentclientprotocol/sdk`)** — connect Claude Code, Codex, Gemini CLI, or Goose using native login while R-2 mediates `session/request_permission`.
3. **MCP Tool Bridge (`@modelcontextprotocol/sdk`)** — exposes only safe read/proposal tools (never human-only approvals or merges).
4. **OpenAI / Local Models (Ollama/vLLM)** — member API key or zero-cost local endpoint.
5. **Manual Handoff (`manual`)** — export scoped task prompt packet, run in any subscribed app, import structured JSON/YAML result.