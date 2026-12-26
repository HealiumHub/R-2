# R-2 — Collaborative, Human-Supervised Research Operating System

R-2 is a native Rust harness and command center for small research teams (1–6 researchers) executing rigorous, reproducible research sprints under strict evidence, budget, rights, and human-approval constraints.

> **Architecture Specification:** [ARCHITECTURE.md](ARCHITECTURE.md)  
> **Decision Tree & Revert Guide:** [docs/DECISION_TREE.md](docs/DECISION_TREE.md)  
> **Architecture Decision Records:** [docs/adr/README.md](docs/adr/README.md)

## Workspace Structure

```text
crates/
├── r2-core/        # Typed UUIDv7 IDs, integer USD micros, canonical SHA-256 hashing, domain models, DAG & sprint planner, pure task/sleep reducers
├── r2-policy/      # RBAC, human-only authority enforcement, path guards, RightsGate, SecretScanner, exact approval hashing, cognitive debt backpressure, Sleep Mode validation
├── r2-store/       # SQLite WAL persistence, online Backup API, atomic BEGIN IMMEDIATE budget reservations & lease fencing, idempotency receipts, content-addressed ArtifactCas
├── r2-protocol/    # Versioned IPC/HTTP command envelopes, snapshots, and bounded NDJSON framing
├── r2-agents/      # AgentAdapter trait, MockAdapter, ManualAdapter, AcpAdapter (ACP v1 JSON-RPC with tool permission mediation), Gemini/OpenAI/Ollama/Anthropic adapters, MasterAgent context assembly
├── r2-git/         # Research repository scaffolding, safe direct-argv git/gh wrapper, member task worktrees, secret scanning, spec-impact analysis
├── r2-literature/  # arXiv & Semantic Scholar adapters, version-aware deduplication, full-text resolver, visible browser handoff v1, local import, novelty uncertainty matrix
├── r2-science/     # Frozen protocols, immutable run & metrics validation, independent recomputation, cache keys, claim-evidence graph invalidation, rights-filtered reproduction bundles
├── r2-manuscript/  # Section-scoped writing context, [[claim:...]]/[[metric:...]] compiler, deterministic numeric/citation/counterevidence validation, verified tables
├── r2-runtime/     # Authoritative Coordinator engine, SupervisedLocal & RootlessContainer sandboxes, 0600 Unix-socket local daemon, Axum HTTP + SSE team server
├── r2-tui/         # Ratatui + Crossterm native TUI (pure MVU reducer, F1-F5/F12 views, ANSI sanitization, headless tests)
└── r2-cli/         # Unified `r2` CLI binary
```

## Quick Start

```bash
# Build & run all unit and integration tests (zero external API keys required)
cargo test --workspace

# Inspect environment, sandbox backends, and BYOA adapters (zero paid calls)
cargo run --bin r2 -- doctor
cargo run --bin r2 -- agent list

# Initialize a local research project
cargo run --bin r2 -- --project-dir /tmp/demo-sprint init --name "Feature Reuse Sprint" --question "Does adaptive caching reduce latency without accuracy loss?"

# Configure explicit project budget ($10)
cargo run --bin r2 -- --project-dir /tmp/demo-sprint budget set-usd --usd 10

# Propose, approve, and run a deterministic mock task
cargo run --bin r2 -- --project-dir /tmp/demo-sprint task propose --alias EXP-0001 --objective "Verify baseline under frozen protocol"
cargo run --bin r2 -- --project-dir /tmp/demo-sprint status

# Launch the interactive Ratatui command center
cargo run --bin r2 -- --project-dir /tmp/demo-sprint open
```

## Bring Your Own Agent (BYOA) — Subscriptions vs. API Keys

Each team member uses their **own local account** (no shared team credentials, `INV-04`):

1. **Personal subscription via ACP (`acp`):** Connect any local ACP-compatible CLI agent (Claude Code, Codex, Gemini CLI, Goose) over stdio JSON-RPC using your native login while R-2 mediates every tool permission.
2. **Member API keys (`gemini-api`, `openai-api`, `anthropic-api`):** Set `GEMINI_API_KEY`, `OPENAI_API_KEY`, or `ANTHROPIC_API_KEY` locally for observable token usage and bounded unattended Sleep Mode.
3. **Local models (`local-model`):** Point `OpenAiApiAdapter::local_ollama` at Ollama/vLLM/LM Studio with zero API cost.
4. **Manual handoff (`manual`):** Export a scoped task prompt bundle, run it in your subscribed app, and import the structured result back.