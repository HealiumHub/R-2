# ADR-024: Conservative Provider, Sandbox, and Rights Defaults

- **Status:** Accepted (reversible via `docs/DECISION_TREE.md` DEC-007, DEC-008, DEC-015, DEC-017)
- **Date:** 2026-12-26
- **Related:** `Q-01`, `Q-02`, `Q-07`, `Q-09`, `Q-10`, `INV-04`, `INV-07`, `INV-11`, `ADR-017`

## Context
Several external integrations carry legal, security, or billing uncertainties: personal subscription CLI automation, unobservable vendor quota balances, host-level code execution isolation, and institutional library PDF licensing.

## Decision
1. **Providers:** Ship deterministic `mock`, safe `manual` export/import fallback, and official API adapters (`openai-api`, `anthropic-api`). Keep personal subscription CLI automation disabled by default until verified. Report missing quota telemetry as `ObservationQuality::Unknown`.
2. **Sandbox:** Implement `RootlessContainerSandbox` (Docker/Podman hardened flags) and `SupervisedLocalSandbox` (process-group + cleared env, explicitly marked unverified isolation). Block unattended Sleep Mode unless verified isolation is active.
3. **Rights:** Enforce `RightsGate` at retrieval, storage, context assembly, external model call, Git staging, and export boundaries; default-deny external AI processing and redistribution for unknown/restricted content.
4. **Visible Browser Handoff:** Launch/display authorized URL for human login and manual import; never capture passwords/MFA or export browser cookies.

## Consequences
- Zero hidden charges, zero silent credential leaks, zero false safety claims.
- Every disabled/restricted capability can be cleanly enabled behind explicit conformance tests and user approval.
