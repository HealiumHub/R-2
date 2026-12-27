# ADR-025: Pivot R-2 Harness Implementation from Rust to TypeScript (Node 22 + Official Agent SDKs)

- **Status:** Accepted — User-Confirmed (supersedes Rust-specific aspects of ADR-001 / ADR-021 / ADR-022 for active development; Rust baseline preserved on `feat/r2-initial-implementation` / PR #1)
- **Date:** 2026-12-26
- **Related:** `DEC-001v2`, `DEC-004v2`, `DEC-007v2`, `DEC-009v2`, `Q-01`, `Q-03`, `Q-04`, `ARCHITECTURE.md` §17.5

## Context
The initial baseline in `ARCHITECTURE.md` proposed Rust for the harness and TUI while noting (§17.5) that *"actual research throughput will generally be constrained by model latency and experiments, not UI language alone."* In practice, every major first-party AI and agent ecosystem SDK — Google ADK (`@google/adk`), Agent Client Protocol (`@agentclientprotocol/sdk`), Model Context Protocol (`@modelcontextprotocol/sdk`), Google GenAI (`@google/genai`), Claude Agent SDK, and OpenAI Agents SDK — ships natively and first-class in TypeScript.

## Decision
Implement R-2 as a strict TypeScript ESM monorepo (`pnpm` workspace, Node 22+) preserving the exact 12-package modular architecture and all 15 non-negotiable invariants (`INV-01`–`INV-15`):
1. **Runtime & Typing:** Node 22+, TypeScript `strict: true`, and `zod@^4` runtime schema validation at every boundary.
2. **Persistence:** Built-in `node:sqlite` (`DatabaseSync` with WAL mode, `PRAGMA foreign_keys = ON`, `BEGIN IMMEDIATE` atomic budget reservations, and native SQLite online `backup()`), avoiding native C++ `node-gyp` build issues.
3. **Agent SDKs (`@r2/agents`):** First-party `@google/adk`, `@agentclientprotocol/sdk` (for member personal subscription CLIs over ACP v1 with R-2 tool mediation), `@modelcontextprotocol/sdk` tool bridge, official Gemini/OpenAI/Ollama/Anthropic adapters, plus deterministic `MockAdapter` and `ManualAdapter`.
4. **TUI (`@r2/tui`):** Ink (React 19) with a pure deterministic MVU reducer, zero direct DB coupling, and ANSI sanitization.

## Alternatives
- Keep pure Rust (`feat/r2-initial-implementation`): higher native binary efficiency, slower SDK integration for Google ADK / MCP / Claude / OpenAI ecosystems.
- Hybrid Rust core + TypeScript sidecar: adds two-language build/packaging complexity for a small team.

## Consequences & Revert Path
- First-party SDKs plug directly into `@r2/agents` with zero language-bridge boilerplate.
- All invariants (`INV-01`–`INV-15`) remain deterministically enforced outside the LLM in `@r2/core`, `@r2/policy`, `@r2/store`, and `@r2/runtime`.
- Instant revert to the verified Rust implementation at any time via `git checkout feat/r2-initial-implementation` (PR #1).
