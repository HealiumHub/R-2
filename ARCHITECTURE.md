# R-2 — Architecture and Implementation Specification

**Version:** 0.1.0 (proposed baseline)  
**Date:** 2026-12-08  
**Status:** Design draft; ready for decomposition into implementation issues, not a claim of an implemented or validated system.  
**Audience:** Project maintainers, research team leads, software engineers, and AI coding agents implementing R-2.  
**Primary objective:** Help small research teams complete credible, competitive research and a submission-ready manuscript within a 48–72-hour research hackathon, subject to evidence, compute, time, and human approval constraints.

> **Design thesis:** R-2 is a collaborative, human-supervised research operating system. The LLM proposes and interprets; deterministic software controls permissions, execution, budgets, and state. GitHub is the team's shared research record; a native Rust application is the researcher's command center.

## Contents

1. [Product definition and scope](#1-product-definition-and-scope)
2. [Requirements and invariants](#2-requirements-and-invariants)
3. [System architecture and deployment](#3-system-architecture-and-deployment)
4. [Users, identity, collaboration, and GitHub](#4-users-identity-collaboration-and-github)
5. [Repository and data ownership](#5-repository-and-data-ownership)
6. [Domain model and contracts](#6-domain-model-and-contracts)
7. [Research orchestration and sprint planning](#7-research-orchestration-and-sprint-planning)
8. [Master agent and specialist workers](#8-master-agent-and-specialist-workers)
9. [Cognitive debt and human review](#9-cognitive-debt-and-human-review)
10. [Provider adapters and authentication](#10-provider-adapters-and-authentication)
11. [Budgets and research taste](#11-budgets-and-research-taste)
12. [Execution, scheduling, and compute](#12-execution-scheduling-and-compute)
13. [Sleep Mode and safety controls](#13-sleep-mode-and-safety-controls)
14. [Literature discovery and full-text review](#14-literature-discovery-and-full-text-review)
15. [Scientific method, experiments, and evidence](#15-scientific-method-experiments-and-evidence)
16. [Manuscript architecture](#16-manuscript-architecture)
17. [Native Rust UI and CLI](#17-native-rust-ui-and-cli)
18. [Persistence, interfaces, and implementation layout](#18-persistence-interfaces-and-implementation-layout)
19. [Security, failure handling, and observability](#19-security-failure-handling-and-observability)
20. [Quality targets and validation](#20-quality-targets-and-validation)
21. [Architecture decision records](#21-architecture-decision-records)
22. [Implementation backlog and dependency graph](#22-implementation-backlog-and-dependency-graph)
23. [Reference scenario and acceptance walkthrough](#23-reference-scenario-and-acceptance-walkthrough)
24. [Open questions, risks, and external references](#24-open-questions-risks-and-external-references)

## How to use this document as an implementation agent

- Treat **MUST / MUST NOT** as required behavior, **SHOULD** as a default that needs justification to change, and **MAY** as optional. Unless otherwise indicated, requirements describe target R-2, not capabilities already shipped.
- Implement the smallest vertical slice in the backlog. Do not implement every subsystem in a single branch. Use interfaces, fake implementations and fixtures to unblock dependent work.
- Requirement IDs (`FR-*`, `NFR-*`), invariants (`INV-*`), ADR IDs (`ADR-*`), and backlog IDs (`R2-*`) are stable traceability keys. Link changes to these IDs in PRs.
- Code and YAML examples are **illustrative internal contracts** to formalize into versioned schemas. They are not promises about third-party API shapes, provider limits, or actual scientific results.
- Resolve open decisions that are critical to a task via a short ADR and human review; do not silently invent credentials, APIs, budget readings, access rights, or scientific results.
- Preserve simplicity: initially prefer a modular Rust workspace, SQLite, ordinary Git, a single coordinator, subprocesses and typed messages. Avoid speculative microservices, a distributed consensus protocol, a vector DB, or a custom agent framework unless a measured requirement justifies them.
- For each issue deliver: implementation, tests, minimal user documentation, known limitations, and a concise review packet. A human must be able to understand the diff without reading agent transcripts.

---

## 1. Product definition and scope

### 1.1 Problem statement

Existing autonomous-research tools can generate ideas, code, experiments, and papers rapidly. This creates problems for a small team working under a deadline:

- Researchers cannot review outputs as quickly as agents produce them. Decisions and assumptions become buried in chats or huge reports.
- A team may have different model subscriptions, API accounts, local machines, institutional library access and scientific preferences; a centralized model account wastes that diversity and creates billing/security problems.
- A weak idea can consume the entire hackathon budget before a useful result exists.
- Agents may overstate novelty from abstracts, silently change evaluation criteria, report favorable results only, or generate a polished paper with weak scientific evidence.
- Writing agents often expose too much internal implementation knowledge too early, use unnecessary forward references, and indiscriminately include metrics rather than build a coherent scientific argument.
- Unbounded overnight agents may exhaust quotas, access data incorrectly, or perform irreversible changes before the researcher can intervene.

R-2 aims to solve these problems through a reliable harness around existing research and coding agents rather than a new foundation model.

### 1.2 Product experience

The lead initializes a GitHub project from a research brief. The team agrees on a shared specification, research taste, deadline, budget, scientific controls and access rules. Members join with their own model access and optional compute workers. Each interacts with a single Master Agent, which delegates specialized work and communicates through small evidence-backed review packets. Research progress is shared through approved Git artifacts and a runtime coordinator. Members can authorize a bounded Sleep Mode plan. The team finishes by selecting defensible claims, writing a coherent manuscript, and reproducing the essential results.

### 1.3 Intended initial users and scale

| Dimension | Initial design envelope (proposed) |
|---|---|
| Team | 1–6 researchers; one lead, optional designated reviewers |
| Sprint | 48 or 72 hours; configurable deadlines for other projects |
| Projects | One active project per local UI session; multiple projects can exist |
| Compute | Member laptops, CPU workstation, optional GPU server and edge device |
| Research | Computational AI/ML, software engineering, systems, public-data experiments |
| Platforms | macOS arm64 and Linux first; Windows later unless contributed and tested |
| Manuscripts | Markdown/LaTeX templates, BibTeX, figures and tables; human-controlled submission |

The design envelope is an engineering target, not a measured capacity limit. Experiments with human subjects, restricted clinical data, hazardous labs, and high-stakes deployment need separate governance; they are out of scope for the MVP.

### 1.4 Goals and non-goals

**Goals**

- Produce defensible research contributions quickly, including well-supported negative results when hypotheses fail.
- Enable Bring Your Own Agent (BYOA) and Bring Your Own Compute (BYOC), with shared project state but independent credential ownership.
- Keep humans aware of what has changed, why, and what must be decided next.
- Enforce authorized work, bounded retries, budget reservations, controlled parallelism, and emergency stopping outside the model.
- Search multiple scholarly sources, prefer legally accessible full text, and connect claims to original evidence.
- Preserve experiment lineage, reproducibility, and editorial integrity.
- Ship a small, fast native Rust TUI backed by a daemon, usable from a terminal and scriptable through a CLI.

**Non-goals**

- Guaranteeing SOTA, positive results, novelty, publication, or conference acceptance within 72 hours.
- Training a foundation model or replacing Claude Code/Codex/general coding harnesses.
- Reselling or pooling personal AI subscriptions, extracting session cookies or bypassing provider restrictions.
- Becoming a general cloud compute marketplace, Git hosting service, or full LaTeX IDE.
- Automatically purchasing compute, merging protected branches, uploading restricted documents, or submitting manuscripts without explicit authorization.
- Replacing independent scientific peer review, research ethics approval, or researcher responsibility.
- Building Kubernetes, Temporal, a distributed DB or a generalized multi-agent framework in the first release.

### 1.5 Research inspiration

ScientistTwo ([arXiv:2609.19644](https://arxiv.org/abs/2609.19644), provided as an inspiration for this project) motivates iterative research stages, critique and refinement. R-2 is a distinct proposed system: team-first, GitHub-native, budget-constrained, and designed around human control. The reference is not a dependency and R-2 does not promise to reproduce its reported performance or architecture. R-2's own scientific and engineering claims require evaluation.

## 2. Requirements and invariants

### 2.1 Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| FR-01 | Initialize or attach a local project and optionally create a private GitHub repo using authorized user credentials. | P0 |
| FR-02 | Store the shared research specification, policy, approved decisions, experiments and claims as versioned reviewable artifacts. | P0 |
| FR-03 | Support member/task branches, worktrees, pull requests, and a common protected branch. | P0 |
| FR-04 | Provide a single Master Agent conversation per researcher per project; specialists do not interrupt users directly. | P0 |
| FR-05 | Delegate typed, scoped tasks to replaceable provider/agent adapters, including a deterministic fake for tests. | P0 |
| FR-06 | Enforce task state, approvals, scoped tool permissions, budgets, deadlines and cancellation in the harness. | P0 |
| FR-07 | Produce concise review packets with expandable evidence; preserve detailed raw outputs separately. | P0 |
| FR-08 | Stop advancement of research direction when unreviewed critical decisions accumulate; resume context after interruptions. | P0 |
| FR-09 | Define project and member budgets for money, provider usage, compute, time, disk and review capacity. | P0 |
| FR-10 | Register per-member capabilities and permitted compute resources; never require shared model credentials. | P1 |
| FR-11 | Execute experiments in isolated environments with recorded inputs, code, configuration, metrics and artifacts. | P0 |
| FR-12 | Record literature queries, deduplicate papers, track access level, rights and source locations; prefer full text. | P0 |
| FR-13 | Support arXiv, Semantic Scholar, user files, and progressively Consensus, OpenAlex, Crossref, Unpaywall and browser-based access. | P0/P1 |
| FR-14 | Hand off visible institutional browser authentication to the human, resume only within authorized access and licensing. | P1 |
| FR-15 | Maintain hypothesis, protocol, result and claim/evidence records; preserve negative and inconclusive findings. | P0 |
| FR-16 | Plan research backwards from submission deadline; support pilot experiments, parallel exploration and scope reduction. | P0 |
| FR-17 | Support bounded Sleep Mode with a human-approved, version-pinned plan, revocable lease and deterministic stop. | P1; unsafe until enforcement complete |
| FR-18 | Construct manuscript narrative, approved claim selection, section-scoped writing, verified numbers/citations and editorial review. | P0 |
| FR-19 | Expose status, decisions, evidence, team, budget, sleep controls and emergency stop through TUI and CLI. | P0 |
| FR-20 | Support crash recovery, idempotent commands, resumable runs and inspectable audit history. | P0 |
| FR-21 | Coordinate shared compute via authenticated single-coordinator scheduling and worker leases. | P1 |
| FR-22 | Export a reproducibility bundle and human-readable sprint retrospective without publishing externally. | P0 |
| FR-23 | Support changing provider mid-project without losing research history or assuming provider session portability. | P1 |
| FR-24 | Prevent secret, personal data and licensed-content leakage through worker inputs, logs, artifacts, Git and external model calls. | P0 |

P0 = required for controlled end-to-end MVP; P1 = required for the intended multi-user hackathon release; P2 = later extension. A feature is not safe to enable simply because its UI exists.

### 2.2 Non-functional requirements

| ID | Target |
|---|---|
| NFR-01 | Native interface remains responsive while streaming worker output; target p95 input-to-render latency below 100 ms on a supported development laptop in a mock load test. |
| NFR-02 | UI/daemon reconnect restores authoritative state without requiring repeated AI calls. |
| NFR-03 | No credential values in project Git, shared DB, worker reports, telemetry or exported artifacts. |
| NFR-04 | Deterministic controls are testable without external model/network access. |
| NFR-05 | Explicit failure states, no silent dropping of tasks or metrics, auditable approvals. |
| NFR-06 | All scientific numbers in final manuscript link to validated evidence or verified cited source locations. |
| NFR-07 | Shared coordinator can operate on a small local/server deployment; no mandatory cloud SaaS. |
| NFR-08 | A standard decision packet should be readable in about 2–5 minutes; make details opt-in, not inaccessible. |
| NFR-09 | A disconnected worker cannot obtain new work or extend its own authorization. |
| NFR-10 | Core schemas, migrations and protocol versions are checked in CI; dependency and OS compatibility are documented. |

These are measurable targets for release validation, not performance guarantees.

### 2.3 Non-negotiable invariants

| ID | Invariant |
|---|---|
| INV-01 | Model output is an untrusted proposal, never an authorization or a source of privileges. |
| INV-02 | Every execution attempt refers to a concrete task, input snapshot, authorized actor, permission scope, budget reservation and lease. |
| INV-03 | The protected common branch is the source of **accepted scientific/project artifacts**, not live execution locks or secret state. |
| INV-04 | Shared model credentials are forbidden by default. A member authorizes use of their own account on a supported integration and can revoke it. |
| INV-05 | Agents cannot grant themselves privileges, extend an expired lease, approve their own scientific decisions, or merge into the protected branch. |
| INV-06 | A scientific protocol change creates a new version. Old experiments retain their original protocol and comparability status. |
| INV-07 | Missing evidence, unverified access, unknown cost and uncertain state are explicit; they are never encoded as zero, success or confirmed. |
| INV-08 | Raw results are immutable after ingestion; corrections create superseding records with provenance. Negative runs are preserved. |
| INV-09 | A manuscript claim cannot be upgraded merely by rewriting or simulated peer review. It must reference supporting evidence and review state. |
| INV-10 | A stop or expiry disables further dispatch; controllable jobs are cancelled or killed, and any unconfirmed remote termination remains visibly unknown. |
| INV-11 | Full text and personal data are processed/shared only under the relevant access and processing rights; repository visibility alone is not a license. |
| INV-12 | Human approval binds the action and material inputs shown to the human. Material changes invalidate approval. |
| INV-13 | The scheduler uses atomic resource reservations and fencing so stale/retried workers cannot publish authoritative results. |
| INV-14 | Exploratory and confirmatory experiments are distinguished; test-set leakage and post-hoc selection must not be concealed. |
| INV-15 | A failed or incomplete sprint may export an honest partial result; it never fabricates a success to satisfy the deadline. |

## 3. System architecture and deployment

### 3.1 Logical architecture

```mermaid
flowchart TB
  subgraph Member[Researcher-controlled machine]
    U[Researcher] --> UI[Rust TUI / CLI]
    UI <--> D[Local R-2 daemon]
    D <--> M[One Master Agent session per project]
    D --> A[Agent adapter supervisor]
    A --> N[Native CLI / supported model API / local model]
    D --> W[Local compute worker]
    D --> B[Visible browser handoff]
    D --> K[OS credential store / native provider login]
  end
  subgraph Shared[Team collaboration]
    C[Single project coordinator]
    DB[(Runtime DB)]
    G[(GitHub research repository)]
    S[(Artifact store)]
    C <--> DB
    C <--> G
    C <--> S
  end
  subgraph Resources[Authorized external services]
    L[Scholarly source adapters]
    R[Other registered member workers]
    X[Isolated experiment runtime]
  end
  D <-->|Authenticated commands and events| C
  C <-->|Leased jobs and heartbeats| R
  W --> X
  R --> X
  D --> L
  D <-->|Authorized artifact transfer| S
```

The logical responsibilities remain consistent in single-user and team deployments. The Master Agent is a reasoning and communication component; it cannot bypass the local daemon or coordinator to grant approvals, budget, or publish results.

### 3.2 Responsibility boundaries

| Component | Owns | Does not own |
|---|---|---|
| TUI/CLI | Input, display, human confirmations, local keybindings | Authorization decisions, execution locks |
| Local daemon | UI RPC, local process supervision, local adapter invocation, worker capabilities, local caches | Shared project authority in team mode |
| Master Agent | Interpreting user intent, proposing plans, delegating scoped tasks, synthesizing findings | Credentials, direct admin/merge rights, enforcement |
| Coordinator | Accepted runtime transitions, RBAC, task leases, budget ledger, review gating, stop state | Member subscription tokens, raw licensed papers by default |
| GitHub adapter | Repository, branch, PR and accepted artifact synchronization | Job queue, real-time locks, quota enforcement |
| Worker | Executing authorized task, reporting progress/results, cancelling on lease expiry | Choosing its own permissions/budget or writing main |
| Artifact store | Authorized content-addressed blobs and manifests | Scientific validity or approval status |
| Literature subsystem | Retrieval, dedup, source records, rights and access status | Bypassing authentication, declaring novelty certain |
| Evidence/claim subsystem | Provenance links, verification and review status | Deciding that a result is true solely from an LLM report |

### 3.3 Deployment profiles

**Profile A — local controlled MVP:** `r2` TUI and `r2d` daemon run on one machine. The daemon embeds the coordinator and SQLite. A local worker executes mock and real approved tasks; artifacts are local. GitHub may be attached. The same command/event contracts as team mode are used. No network listener by default.

**Profile B — team hackathon:** lead launches one coordinator process on a trusted reachable host. Each member runs a local daemon and connects to the coordinator through authenticated TLS (or an explicitly secured private tunnel). Workers connect outbound; no inbound shell service is required on members' laptops. Shared SQLite lives on the coordinator host's local disk, not a network-mounted database. Authorized shared artifacts live in a controlled store. A coordinator can serve as a worker only if separately registered and isolated.

**Profile C — later:** managed coordinator, object storage, optional PostgreSQL, stronger identity federation, remote GPU scheduling and native desktop front-end. Introduce only when scale, operations or durability evidence justifies it.

### 3.4 Shared authority and offline semantics

The coordinator is the sole writer for shared runtime task/lease/approval/budget state. An accepted Git commit is the sole authority for the version of the common research specification and reviewed scientific artifacts. Local state is a cache or private draft. Store the `accepted_commit` and `spec_revision` used for each action. A new accepted commit updates the coordinator's pointer only after validation and audit; there is no implicit rewriting of in-flight task snapshots.

If the coordinator is unavailable, local users MAY draft or inspect local artifacts. They MUST NOT acquire new shared jobs, spend shared budget, approve on behalf of others, or publish authoritative results. Existing lease holders stop at their local monotonic expiry or earlier if policy demands. On reconnection the coordinator reconciles evidence, usage and process status. There is no active-active failover in MVP. Single coordinator outage pauses shared progress rather than risking split brain. Recovery requires a new coordinator epoch and fencing of prior leases.

### 3.5 Technology selection (proposed)

| Concern | Default choice | Rationale / alternative |
|---|---|---|
| Core | Rust stable, Cargo workspace | Native speed, type-safe state, structured errors, predictable packaging |
| TUI | Ratatui + Crossterm | Start from minimal async template; no giant fork |
| Async | Tokio, bounded channels, cancellation tokens | Event-driven UI, subprocesses, timers |
| Serialization | Serde, JSON / YAML at boundary | Typed contracts; canonical JSON for hashes; YAML for authoring |
| Persistence | SQLite, transactions, WAL on local disk | Small team and low operational overhead; PostgreSQL later |
| DB library | `sqlx` SQLite or `rusqlite` with blocking isolation | Choose one after spike; do not mix casually |
| Agent integration | ACP v1 where supported, native CLI/app-server adapters, direct API adapters | Reuse existing loops; no assumption of universal support |
| Network (team mode) | HTTPS JSON commands + SSE event feed (e.g. Axum/Rustls) | Simple typed REST; optional WebSockets later |
| Local IPC | Unix-domain socket with user-only permissions | No exposed localhost admin listener by default |
| Git | System `git`, optionally `gh`; GitHub API when needed | Reuse mature auth workflows; no shell interpolation |
| Artifact storage | Local content-addressed storage; team server or authorized S3-compatible backend | Git tracks manifests, not big blobs |
| Secrets | OS keychain / native provider login / secret handle | No plaintext Git config or project DB secrets |
| Experiment language | Python and arbitrary approved executables | Reuse PyTorch/NumPy and existing research code |
| Sandboxing | Rootless container or separate VM/limited OS account with verified controls | Worktrees alone are not security boundaries |
| Browser | User-visible dedicated browser profile/extension or approved automation bridge | Human login; no cookie export; adapter spike required |
| Tracing | `tracing` structured events and local spans | Optional OpenTelemetry export, redacted and opt-in |

Use official [Ratatui templates](https://ratatui.rs/templates/) and inspect [ACP Rust SDK](https://github.com/agentclientprotocol/rust-sdk). Codex and Goose can be architectural references. Do not fork a full agent unless the integration spike proves necessary. Pin exact compatible versions and verify licenses, supported OS, authentication and cancellation behavior before adopting each dependency. No dependency line-count or runtime benchmark has been measured for this design.

## 4. Users, identity, collaboration, and GitHub

### 4.1 Roles and authority

| Capability | Lead | Contributor | Designated reviewer | Worker identity |
|---|---:|---:|---:|---:|
| Initialize project, invite members | Yes | No | No | No |
| Propose task/hypothesis/protocol | Yes | Yes | Yes | Through scoped output only |
| Approve project-wide spec/budget changes | Yes, subject to policy | No by default | Only delegated scope | No |
| Approve member-owned routine work | Own/delegated scope | Own assigned scope | If delegated | No |
| Verify scientific result | If assigned; independence where required | If assigned | Yes, if eligible | Automated checks only |
| Authorize use of own provider/worker | Yes | Yes | Yes | No |
| Start Sleep Mode | Own session with approved plan | Own session with approved plan | Own session | No |
| Stop own tasks/worker/session | Yes | Yes | Yes | Self-stop |
| Stop project (emergency) | Yes | Configurable designated safety role | Configurable | No |
| Merge into common branch | Human via GitHub policy | If explicitly granted | If explicitly granted | No |

A reviewer can be a contributor with a designated review role. Where feasible, a confirmatory result must be reviewed by someone other than its author. Single-user mode may allow explicitly labeled self-review, never claim independent review. Agents have service identities scoped to a task, not human approval rights.

### 4.2 Project bootstrap and join

```mermaid
sequenceDiagram
  actor Lead
  participant CLI as R-2
  participant GH as GitHub
  participant C as Coordinator
  actor Member
  Lead->>CLI: init project + choose private repo
  CLI->>Lead: show repo owner, visibility, branch policy, files
  Lead->>CLI: confirm exact creation
  CLI->>GH: create repo or attach authorized existing repo
  CLI->>GH: commit initial spec, constitution and templates
  CLI->>C: register project, accepted commit and policy
  Lead->>GH: invite collaborator through authorized flow
  Member->>CLI: join repo and coordinator
  CLI->>GH: verify authorized project membership
  CLI->>C: register authenticated member and capabilities
  Member->>CLI: configure own provider and optional compute
  CLI->>C: advertise capability and quota class, not secrets
```

Implementation rules:

- `r2 init` supports `--local-only`, `--attach <repo-url>`, and a deliberate remote creation flow. Default to private repository; never change existing visibility automatically. Show exact organization/repository, branch name, and initial changes before writes.
- Reuse GitHub permissions and authenticated `gh` or scoped OAuth/GitHub App mechanisms. The team-mode coordinator must validate server-side membership and map a stable GitHub actor ID to internal member ID. Do not trust a CLI-supplied username as authentication.
- For early team deployments, use an administrator-approved invitation bound to verified GitHub identity, exchange it for a revocable member credential over TLS. Worker credentials are distinct, scoped and expiring. A human credential is required to approve tasks. Do not ship a remote coordinator with only unauthenticated LAN access.
- GitHub branch protection/rulesets depend on repository visibility and plan. Validate support during initialization. If protection is unavailable, warn and use an explicit local review convention in local-only mode. Do not claim equivalent server enforcement; strict team mode MUST fail closed or require a supported repository configuration.
- Repository admins can sometimes bypass branch rules; document this residual risk and require appropriate settings/no bypass where supported. Never elevate the bot to make an inconvenient policy disappear.
- Revoking membership disables further dispatch/approvals, cancels that member's active leases subject to policy, and preserves prior attributed records.

### 4.3 Branch and PR workflow

Use `main` (configurable `common_branch`) as the agreed research state. Each member owns a namespace rather than a long-lived branch that diverges indefinitely.

```text
main
  +-- anh/exp-0001-baseline
  +-- member-b/hyp-0002-method
  +-- member-c/lit-0003-related-work
  +-- anh/exp-0004-ablation
```

A member's optional personal integration branch is permitted, but task branches are the primary review unit. The coordinator creates a task branch/worktree from a pinned accepted commit. Every submitted branch has the task identifier, spec/protocol digest, authorship metadata, artifact references, and human-readable change summary. No agent silently rebases, force pushes, or resolves semantic scientific conflicts. Human review decides conflicts; updated spec or protocol invalidates material approvals.

**PR categories:** specification/policy change; literature evidence; hypothesis; experiment implementation; result/evidence promotion; manuscript. Use path-aware required checks and reviewers. Each PR should have one scientific intent. Large logs remain artifacts, not PR diffs. CI verifies schema validity, IDs, missing references, policy constraints, and lightweight reproducibility checks; it does not run untrusted PR code with secrets. See [GitHub secure use](https://docs.github.com/en/actions/reference/security/secure-use).

**Concurrent specification edits:** if lead changes primary metric or test protocol while two branches are active, the old experiments are not deleted. They remain pinned to the old revision. Mark comparability as `stale_spec` or `requires_review`, generate an impact report, and require reapproval before new confirmatory execution. Some literature or implementation work may remain reusable. Merges update accepted state atomically at the coordinator after validation; do not infer acceptance from an unmerged PR.

### 4.4 Cross-member task delegation

A Master Agent may propose work for another member, but may not spend their credentials or compute without a standing resource authorization or their direct approval. Cross-member requests go through the coordinator as tasks, not arbitrary agent-to-agent commands. Members can opt in to specific project resources and set a cap, available hours, permitted data classes and allowed task types. Declining a task never implies project withdrawal. The lead sees coarse capacity and task state, not private provider chat histories or keys.

## 5. Repository and data ownership

### 5.1 Research project repository template

```text
research-project/                  # Separate from the R-2 source repository
├── README.md                      # Goal, how to reproduce, entry point
├── SPEC.md                        # Human-readable agreed scientific problem
├── CONSTITUTION.md                # Non-negotiable scientific principles
├── STATUS.md                      # Generated accepted-state digest, not runtime DB
├── r2.yaml                        # Versioned shared project policy (no secrets)
├── .r2/
│   ├── schema-version
│   ├── spec.yaml                  # Typed research spec, validated against SPEC.md
│   ├── team.yaml                  # Public role references (not access credentials)
│   ├── sprint.yaml                # Deadline, gates, milestone plan
│   └── templates/                 # Review packet, hypothesis, protocol, PR templates
├── decisions/                     # Accepted ADR/research decisions with IDs
├── literature/
│   ├── searches/                  # Search intent, filters, timestamps, sources
│   ├── records/                   # Bibliographic records + rights/access metadata
│   ├── reviews/                   # Permitted notes and verified source locations
│   └── references.bib
├── hypotheses/                    # Proposed, rejected, selected, tested hypotheses
├── protocols/                     # Versioned metrics, splits, baselines, controls
├── experiments/
│   ├── plans/                     # Approved experiment specs and configurations
│   ├── runs/                      # Accepted immutable run manifests, not raw blobs
│   └── comparisons/               # Verified comparable summaries
├── src/                           # Research implementation
├── notebooks/                     # Inspectable experiment notebooks
├── datasets/                      # Version/checksum/access manifests only by default
├── findings/                      # Claims and evidence registry, reviewed findings
├── manuscript/
│   ├── narrative.md               # Scientific argument and intended audience
│   ├── outline.yaml               # Ordered section objectives and claim IDs
│   ├── sections/                  # Markdown or LaTeX source
│   ├── figures/                   # Permitted selected figures or artifact manifests
│   ├── tables/                    # Generated from reviewed metric sources
│   └── supplement/
├── reports/                       # Accepted milestones and sprint retrospective
├── environment/                   # Lockfiles, container recipes, execution setup
├── scripts/                       # Reproduction and analysis entrypoints
└── .github/                       # PR template, CODEOWNERS, validation workflows
```

The typed `.r2/spec.yaml` is authoritative for machine decisions; `SPEC.md` is the human-readable projection plus explanation. Generate the projection or validate its revision marker to avoid two divergent sources. `STATUS.md` is a generated snapshot, not a second editable state machine. A repo initialized before advanced features exist may contain a minimal subset; add directories when used.

### 5.2 Where data lives

| Data | Authority / location | Sharing default |
|---|---|---|
| Accepted spec, policy, claim and evidence records | Git common branch | Team |
| Proposed task changes and reports | Task branch / coordinator task records | Team scope or author until reviewed |
| Queue, approvals, reservations, leases, live status | Coordinator SQLite | Authorized project members |
| Personal settings, private conversations, native agent sessions | Member local state | Private; share chosen summaries only |
| API credentials, subscription sessions, browser cookies | OS/native provider auth or dedicated browser profile | Never shared through R-2 |
| Open or team-licensed large artifacts | Content-addressed store | Per ACL and license |
| Restricted PDFs / research data | Owner-controlled local cache when permitted | Private unless explicit rights permit transfer |
| Provider usage | Local authoritative observation + sanitized coordinator ledger | Aggregate/capacity; personal account details private |
| Raw logs and transcripts | Restricted attempt-scoped storage | Redacted summaries by default; retention policy |

A content hash proves byte identity, not ownership, validity, or permission to distribute. Access checks apply even for known hashes. Do not deduplicate restricted data across users in a way that leaks content or its existence. Only share a portable reference if allowed; a claim supported by a private source must expose review limitations.

### 5.3 Artifact conventions

- Use stable IDs, content SHA-256, size, media type, producer/run, input lineage, access classification, source license/rights decision, and optional expiry in manifests.
- Upload to staging; verify hash/size; atomically publish a manifest only after authorization and validation. Partial uploads are not evidence.
- Large files never committed by default. Limit size and types in Git hooks/CI. Git LFS is optional, not a default substitute for rights-controlled storage.
- `gitignore` local credentials, caches, temp outputs, datasets, checkpoints, browser profiles, `.r2/local/`, and full raw logs. `.gitignore` is convenience, not a security boundary. Run secret and restricted-artifact checks before commit/push.
- Deleting a local cache must not rewrite accepted research records. Rights revocation may require removing accessible bytes; retain only permitted audit metadata/tombstone and mark evidence no longer available for independent review.

## 6. Domain model and contracts

### 6.1 Entity relationships

```mermaid
erDiagram
  PROJECT ||--o{ MEMBER : includes
  PROJECT ||--o{ SPEC_REVISION : accepts
  PROJECT ||--o{ SPRINT : schedules
  SPRINT ||--o{ TASK : contains
  SPEC_REVISION ||--o{ TASK : pins
  TASK ||--o{ ATTEMPT : executes
  TASK ||--o{ APPROVAL : requires
  ATTEMPT ||--o{ RESERVATION : spends
  ATTEMPT ||--o{ ARTIFACT : produces
  MEMBER ||--o{ WORKER : authorizes
  WORKER ||--o{ ATTEMPT : executes
  PROJECT ||--o{ HYPOTHESIS : investigates
  HYPOTHESIS ||--o{ PROTOCOL : tests
  PROTOCOL ||--o{ EXPERIMENT_RUN : governs
  ATTEMPT ||--o| EXPERIMENT_RUN : records
  PROJECT ||--o{ CLAIM : evaluates
  CLAIM ||--o{ EVIDENCE_LINK : supports_or_refutes
  PROJECT ||--o{ PAPER_RECORD : discovers
  PROJECT ||--o{ SLEEP_PLAN : authorizes
  TASK ||--o{ REVIEW_PACKET : summarizes
```

### 6.2 Shared types and semantics

| Type | Key fields | Notes |
|---|---|---|
| `Project` | id, repo_id, common_branch, accepted_commit, policy_rev, coordinator_epoch | ID is stable even if repo renamed |
| `Member` | id, external_identity, roles, status | Verified by coordinator; not a display name |
| `SpecRevision` | id, git_commit, canonical_hash, question, scope, success_criteria | Immutable version |
| `Sprint` | id, deadline_utc, phase, gates, reserve_time | Deadline explicit UTC; display local timezone |
| `Task` | id, kind, owner, snapshot, dependencies, required_scopes, budget, state, revision | Logical work unit |
| `Attempt` | id, task_id, worker_id, adapter_id, lease_id, attempt_no, timestamps, terminal_reason | One execution; retries separate |
| `Approval` | id, actor, action, payload_hash, scope, expires_at, status | Single exact authorization or scoped standing grant |
| `Reservation` | id, account, dimensions, reserved, actual, status | Atomic, per-attempt budget ledger |
| `Worker` | id, owner, capabilities, labels, data_policy, heartbeat, state | Advertised capabilities are validated |
| `Lease` | id, epoch, fence, issued_at, deadline, scope_hash | Reject stale attempts; no self-extension |
| `Artifact` | id, sha256, size, location_ref, producer, rights | Content-addressed; ACL-aware |
| `Hypothesis` | id, statement, falsifier, expected_effect, status | Not a confirmed fact |
| `Protocol` | id, revision, splits, metric, baseline, analysis, stopping_rule | Frozen confirmatory contract |
| `ExperimentRun` | id, attempt_id, protocol, config, metrics, artifacts, validity | Never silently overwrite |
| `PaperRecord` | id, identifiers, version, access, rights, retrievals | Dedup but preserve source versions |
| `Claim` | id, text, scope, evidence_links, status, review | Immutable revision |
| `ReviewPacket` | id, task, summary, decisions, evidence, urgency, review_state | Links to full details |
| `SleepPlan` | id, owner, exact_plan_hash, limits, expiry, tasks, stop_conditions | One bounded authorization |
| `Event` | event_id, sequence, actor, project, type, payload, time, correlation_id | Append-only logical audit trail |

Use UUIDv7 or ULID for internal IDs (choose one); user-visible IDs such as `EXP-0004` are aliases allocated centrally, never authority. Use UTC timestamps for audit; use monotonic time for local lease expiry and timeouts. Store money as integer micro-units (e.g. USD micros), tokens and byte counts as integers, durations in explicitly named units. Use decimal or documented precision for scientific metrics and canonical representations. Avoid binary floating point for monetary accounting. Unknown values have explicit status, never invented defaults.

### 6.3 Example shared project configuration

```yaml
schema_version: 1
project:
  id: prj-example
  name: Example research sprint
  common_branch: main
  visibility: private
sprint:
  deadline_utc: '2026-12-11T07:00:00Z' # illustrative, not an actual deadline
  submission_reserve_minutes: 480
  max_parallel_tasks: 4
policy:
  require_human_for:
    - change_spec
    - select_hypothesis
    - approve_confirmatory_protocol
    - modify_budget
    - enable_sleep
    - promote_claim
    - export_restricted_artifact
    - merge_or_submit
  max_unreviewed_critical_packets_per_member: 1
  max_unreviewed_standard_packets_per_member: 3
  unknown_budget_policy: block_unattended
  allow_external_submission: false
budget:
  project_cost_usd_micros: 50000000
  gpu_seconds: 43200
  cpu_seconds: 288000
  review_minutes: 180
research_taste:
  prefer:
    - principled lightweight methods
    - reproducible baselines
    - clear failure analysis
  avoid:
    - expensive unmotivated search
    - arbitrary metric selection
  communication:
    language: en
    plain_english_first: true
    default_review_minutes: 3
    maximum_summary_bullets: 5
literature:
  providers: [arxiv, semantic_scholar, consensus, crossref, unpaywall, user_upload]
  full_text_first: true
  restricted_content_default: deny_external_processing
execution:
  network_default: deny
  max_retries: 1
  max_task_wall_seconds: 3600
  allow_unattended_without_verified_isolation: false
```

Illustrative budgets and dates are not default spending authorization. Ship conservative templates with unset budgets requiring human input for paid/unattended work. The policy parser rejects unknown required fields, invalid units, negative limits and incompatible versions; optional extension fields live in a namespaced extension map. Configuration never contains secret values or session tokens.

### 6.4 Task and approval contracts

```yaml
schema_version: 1
id: task-0004
kind: experiment
owner_member_id: member-a
snapshot:
  accepted_commit: '<git-sha>'
  spec_hash: '<sha256>'
  policy_hash: '<sha256>'
  protocol_id: protocol-001-v1
objective: Compare approved caching method with frozen baseline on validation split.
inputs:
  - artifact_id: dataset-manifest-001
  - artifact_id: baseline-checkpoint-001
outputs_required: [run_manifest, metrics, review_packet]
depends_on: [task-0001]
allowed_tools: [read_project, write_worktree, run_approved_experiment]
allowed_write_paths: [src/cache, experiments/runs, reports]
resources:
  wall_seconds: 1800
  cpu_cores: 4
  ram_bytes: 8589934592
  gpu_count: 0
budget_ceiling:
  api_cost_usd_micros: 2000000
  input_tokens: 30000
  output_tokens: 8000
  cpu_seconds: 7200
  review_minutes: 3
retry_policy:
  max_attempts: 2
  retry_on: [transient_provider_error, transient_worker_error]
acceptance:
  - metrics_schema_valid
  - protocol_unchanged
  - artifacts_hashed
  - negative_results_preserved
approval_required: true
```

Approvals are stored separately and bind a canonical hash of the complete action: project, actor, task revision, input snapshot, command/allowed effects, provider/account scope, resource limits, expiry and policy revision. If the payload changes, a new approval is required. Preview must show all material effects. Repeated confirmation commands use an idempotency key. A human can reject, ask for revision, or narrow the scope. Rejecting an approval is not a task failure.

### 6.5 Normalized event and result contracts

```json
{
  "schema_version": 1,
  "event_id": "evt-example",
  "sequence": 42,
  "project_id": "prj-example",
  "correlation_id": "task-0004",
  "actor": {"kind": "worker", "id": "worker-a"},
  "type": "attempt.progress",
  "occurred_at": "2026-12-08T07:00:00Z",
  "payload": {"attempt_id": "attempt-0004-1", "message": "Validation run started"}
}
```

Use a versioned tagged enum. Distinguish durable state-changing events from ephemeral streaming chunks. State events have coordinator-assigned monotonic sequence within project; worker clocks are informational. Consumers resume from last sequence and deduplicate by ID. Do not treat stdout as trusted state or persist arbitrary model text as an approval.

A task result has: `attempt_id`, `fence`, `status`, `artifact_refs`, `structured_findings`, `claims_proposed`, `observed_usage`, `errors`, `unknowns`, `review_packet_draft`, and a validated provenance manifest. A successful process exit is necessary for some task kinds, but not sufficient for scientific validity. Separate `execution_status` from `scientific_validity` and `review_status`.

## 7. Research orchestration and sprint planning

### 7.1 Research lifecycle

```mermaid
flowchart LR
  A[Initialize] --> B[Scope and literature]
  B --> C[Hypothesis candidates]
  C --> D[Approve hypothesis and pilot protocol]
  D --> E[Pilot and baseline]
  E --> F{Feasible?}
  F -->|No| C
  F -->|Yes| G[Approve confirmatory protocol]
  G --> H[Experiments and ablations]
  H --> I[Verify findings]
  I --> J{Sufficient evidence?}
  J -->|No, within budget| G
  J -->|Yes or narrow claim| K[Freeze evidence and claims]
  K --> L[Write and edit]
  L --> M[Reproduce and audit]
  M --> N[Human-approved export]
```

This is a phase model, not a rigid serial workflow. Literature search, baseline setup, drafting templates, and dataset preparation can proceed in parallel when dependencies allow. A decision gate protects scientific changes rather than forcing everyone to idle. The master proposes a graph; the coordinator validates that it is acyclic for a plan revision and does not allow an agent to create an unbounded loop. Feedback creates a new versioned plan or an approved bounded retry.

### 7.2 Planning algorithm

Inputs: accepted research specification; deadline; remaining reserved resources; member skills/taste; approved research hypotheses; evidence availability; dependency graph; worker capabilities; remaining review capacity; uncertainties.

1. Establish a submission deadline and reserve a final verification/writing window. In a proposed 72-hour sprint, reserve at least 8 hours by default; in a 48-hour sprint, reserve 6 hours. Human can revise the reserve with rationale.
2. Identify the minimal scientific claim worth testing, including its falsifier and feasibility constraints. Reject ideas that cannot plausibly obtain data, baseline, or verification before the cutoff.
3. Ask the Master Agent to propose several candidate plans with estimated time, cost, information gain, methodological risk, and dependencies. Estimates include ranges and confidence; no invented token availability.
4. Use the deterministic planner to filter by policy, remaining budget, worker availability and critical path. Reserve resources for necessary baselines, independent checks, and manuscript verification before optional experiments.
5. Rank feasible candidates by expected scientific value and risk. The LLM's value estimate is a heuristic, not a proven probability. In early releases use a transparent weighted score rather than a sophisticated optimizer.
6. Present the preferred plan, a cheaper fallback, and major uncertainties to the human. Obtain approvals required by policy.
7. Dispatch the ready DAG nodes within reservation and concurrency limits. Replan only affected nodes after results arrive, and require approval for material scientific changes.
8. When there is no feasible plan, suggest reducing scope or reporting negative/inconclusive findings. Do not silently omit required verification, shrink test samples, switch primary metrics or exceed limits.

Suggested ranking heuristic for feasible task `t`:

```text
priority(t) = w1 * information_gain_estimate
            + w2 * critical_path_unblocking
            + w3 * methodological_necessity
            + w4 * research_taste_fit
            - w5 * normalized_cost
            - w6 * normalized_wall_time
            - w7 * uncertainty_risk
```

The coefficients, input score rationale and selected alternatives must be visible. Hard feasibility/authorization checks precede scoring. `methodological_necessity` prevents optional novelty experiments from displacing required controls. Default simple FIFO with required-control priority is acceptable until estimates are calibrated. Re-evaluate estimates with actual usage after each attempt; never treat estimated completion as a guarantee.

### 7.3 Example 72-hour sprint schedule

| Hours | Phase | Parallel work | Gate / exit condition |
|---|---|---|---|
| 0–4 | Kickoff | Search, baseline install, dataset checks | Lead approves question, deadline, budget, methodology boundaries |
| 4–12 | Discovery | Related work, feasibility, baseline smoke test | Choose one defensible contribution and approved pilot |
| 12–24 | Pilot | Compare small validation subsets, profile compute, challenge novelty | Baseline credible; method feasible or scope reduced |
| 24–48 | Main execution | Confirmatory runs, ablation, robustness checks | Frozen protocol; core measurements completed or explicitly missing |
| 48–60 | Verification | Independent rerun, data checks, evidence assembly | Reviewed claims; resolve contradictions and exclusions |
| 60–68 | Writing | Narrative, figures, tables, manuscript edits | Evidence freeze; no unsupported numbers/citations |
| 68–72 | Final checks | Reproduction bundle, submission checklist, human read | Human decides whether to submit |

For 48 hours, compress exploration and prioritize a single contribution, fewer justified experimental variants, reused valid baselines and a protected verification window. Timings are starting estimates, not evidence that SOTA can be achieved.

### 7.4 Task lifecycle and retries

```mermaid
stateDiagram-v2
  [*] --> Draft
  Draft --> AwaitingApproval: approval required
  Draft --> Ready: validated and preauthorized
  AwaitingApproval --> Ready: valid approval
  AwaitingApproval --> Rejected: human rejects
  Ready --> Reserved: dependencies satisfied and resources reserved
  Reserved --> Running: worker acknowledges lease
  Reserved --> Ready: reservation timeout and release
  Running --> AwaitingReview: result staged and validated
  Running --> Failed: terminal error
  Running --> Blocked: dependency or permission required
  Running --> Cancelling: stop or revoke
  Cancelling --> Cancelled: termination confirmed
  Cancelling --> TerminationUnknown: confirmation unavailable
  AwaitingReview --> Accepted: required review complete
  AwaitingReview --> NeedsRevision: reviewer requests change
  NeedsRevision --> Draft: new task revision
  Failed --> Ready: allowed retry, new attempt
  Blocked --> Ready: resolved and authorization still valid
  Draft --> Cancelled: cancel
  Ready --> Cancelled: cancel
  Reserved --> Cancelled: lease revoked before start
```

States are coordinator-owned. Transitions run in transactions with expected task revision, current policy, role, budget, dependency and lease checks. `Accepted` means the required workflow review occurred; a separate scientific outcome may be `supported`, `negative`, `invalid` or `inconclusive`. A task that produces a legitimate negative result can be accepted. An incomplete or corrupted result cannot be silently promoted.

A retry requires a new attempt ID, new reservation and valid approval. Retry only a defined transient error, with backoff, maximum attempts and remaining deadline. Do not retry a poor scientific result until it becomes favorable. Parameter variations are new experiments under an authorized protocol, not operational retries. Terminal states are immutable except reconciliation annotations; a revised task gets a new revision and linked history.

### 7.5 Task kinds and standard outputs

| Kind | Minimum output | Review gate |
|---|---|---|
| `literature_search` | Query log, normalized candidates, coverage limits | Before novelty synthesis |
| `paper_review` | Rights-aware source record and location-linked observations | Before using paper to support claims |
| `hypothesis_proposal` | Hypothesis, rationale, falsifier, alternatives, cost | Human selection |
| `protocol_design` | Frozen metrics, split, controls, seeds, analysis, stopping rule | Human approval for confirmatory work |
| `implementation` | Code diff, tests, reproducibility instructions | Code review before accepted branch |
| `experiment` | Run manifest, metrics, artifacts, validity checks | Evidence review |
| `verification` | Independent checks, discrepancies and limitations | Lead/reviewer disposition |
| `manuscript_section` | Section draft, claim map, citations, uncertainties | Editorial review |
| `report` | Concise packet and source links | Acknowledge or review according to risk |

## 8. Master Agent and specialist workers

### 8.1 Master Agent behavior

One conversational Master Agent per member/project is the only default AI conversational surface. The lead's Master has coordination visibility and can propose cross-member task assignments; it is not a root agent with unlimited authority. A project may have multiple members simultaneously talking to their own Masters. The coordinator, not a global LLM, resolves shared state. Session reset or provider swap must rebuild from the accepted snapshot, active task state and private decision history.

Master responsibilities:

- Translate user intent into a plan or explicit question; do not infer authorization for spending or sensitive actions from general intent.
- Explain the scientific problem and current state first, using accessible language. Offer detail, equations, logs or diffs on demand.
- Delegate typed tasks with a clear objective, non-goals, evidence requirements, budgets, permissions, stopping rules and context bundle.
- Aggregate long specialist reports into short review packets. Surface negative findings, contradictions, unknowns, and decisions; avoid dumping internal chatter.
- Maintain the researcher's working mental model: what was believed, what changed, what it means, and what to decide next.
- Route commands to the harness through typed tools, not direct arbitrary shell/HTTP/Git administration. The Master may reason and draft while a requested action waits for approval.
- On `what happened while I was away?`, restore context from approved decisions and durable events, not a fabricated memory recap.

The Master MUST NOT act as a proxy for hidden specialist approvals. Tool calls that fail policy produce an explicit blocked state and human explanation. A conversation message is never an approval unless the UI presents and validates the exact action with a human identity.

### 8.2 Specialist catalog

Specialists are **roles/task templates**, not mandatory long-lived processes. Use one agent instance per bounded task, parallel where useful. A small sprint can run many roles using the same provider without spawning a swarm.

| Role | Inputs | Outputs | Default permissions |
|---|---|---|---|
| Literature researcher | Question, query budget, corpus sources | Search record, relevant papers, source locations | Read permitted metadata/text, call approved search adapters |
| Scientific ideator | Reviewed evidence, spec, taste, budget | Ranked hypotheses, falsifiers, trade-offs | Read evidence, draft proposals |
| Methodologist | Hypothesis, dataset manifests, constraints | Protocol, controls, statistics, acceptance criteria | Draft protocol; cannot activate it |
| Engineer | Approved task/branch, interfaces, tests | Code diff, tests, implementation notes | Write assigned worktree; approved commands only |
| Experimenter | Frozen protocol, code snapshot, compute lease | Immutable run artifacts, metrics, failure report | Execute scoped isolated jobs |
| Analyst | Validated raw metrics, protocol | Effect sizes, uncertainty, comparisons, limitations | Read runs; approved analysis commands |
| Skeptic/reviewer | Claim candidates, evidence, independent context | Counterexamples, leakage checks, missing controls | Read evidence; no self-promotion |
| Scientific writer | Approved narrative, claim set, section context | Draft and claim/citation map | Write assigned manuscript section only |
| Manuscript editor | Draft + evidence map + style/venue rules | Structure, concision, consistency, integrity review | Propose edits; cannot upgrade claim status |
| Reproducer | Frozen environment and reproduction manifest | Rerun outcome, variance/discrepancies | Approved isolated reproduction run |

An optional specialist may challenge a candidate hypothesis using a different provider when available, but model agreement is not independent empirical verification. Avoid automatic infinite generator/critic cycles. Each critique is classified into actionable defect, alternative, uncertainty or non-blocking style suggestion; the human or approved plan decides whether to revise.

### 8.3 Master-to-worker contract

```text
TaskEnvelope
  task_id, task_revision, attempt_id
  objective and definition_of_done
  spec/protocol/policy snapshot IDs
  selected context references and access classes
  constraints and explicit non-goals
  allowed tools/paths/network/resource lease
  budget and retry ceiling
  output schema and artifact requirements
  uncertainty/reporting requirements

WorkerResult
  status and terminal reason
  artifact IDs and provenance
  structured findings (support/refute/unknown)
  evidence links and source locations
  proposed changes, not applied approvals
  resource usage observations
  blockers and unresolved uncertainty
  detailed report (bounded and redacted)
```

A specialist may produce a lengthy report because technical details are valuable to the Master and reviewer. Bound report size and tool usage; store raw artifacts separately. A worker cannot directly spawn further agents unless the exact subdelegation is allowed by the harness. For MVP, all subtask requests return to the coordinator/Master, which applies the same scheduling and permissions.

### 8.4 Context assembly and memory

Use layered context, not a giant prompt:

1. **Policy layer:** system instructions and immutable constraints, separate from untrusted evidence.
2. **Project layer:** accepted question, spec hash, research taste and current stage.
3. **Task layer:** exact objective, relevant code/docs, protocol and evidence subset.
4. **Recent state:** small digest of approved decisions, unresolved issues and relevant prior attempts.
5. **On-demand retrieval:** indexed Git records, search results, authorized artifact readers; log which inputs were supplied.

Use deterministic metadata filtering and SQLite full-text search initially. Embeddings are optional and must honor rights and provider privacy. Summaries are derived views with provenance; they do not replace original records or silently overwrite approvals. Record prompt template revision, selected source hashes, adapter/model identifier when available and context truncation. Do not require capture of hidden chain-of-thought; record observable tool calls, outputs, rationale summaries and decisions. Never send a restricted source to a model just because it appears in retrieved context.

### 8.5 Tool surface

Proposed typed Master tools: `get_project_status`, `read_spec`, `list_tasks`, `propose_task`, `propose_plan`, `request_approval`, `request_cancel`, `get_budget`, `search_literature`, `read_evidence`, `propose_claim`, `get_review_packet`, `draft_manuscript_section`. Each call has project scope, actor/session identity and correlation ID. Read tools return redacted, rights-filtered data. Write tools create proposals or validated commands. Separate human-only tools (`approve`, `change_policy`, `enable_sleep`, `merge`, `grant_access`) are not exposed as model-executable privileges. A stop request may safely narrow execution without requiring a costly second model turn.

## 9. Cognitive debt and human review

### 9.1 Product behavior: backpressure rather than notification overload

Cognitive debt is a **proxy for unreviewed meaningful changes**, not a measurement of a person's intelligence or actual understanding. Track reviewable units by impact and owner. Do not use an LLM to claim that a person understands something merely because they clicked a button.

| Class | Examples | Default behavior |
|---|---|---|
| Critical | New hypothesis, primary metric/split change, budget change, claim promotion, publication, new access | Explicit approval; block dependent direction-changing work |
| Standard | Experiment result, literature synthesis, code review, non-material plan update | Batch into review packet; require acknowledgement or review based on policy |
| Informational | Worker heartbeat, progress percentage, routine logs | Keep in status or details, not individual interruptions |

A proposed initial debt model is a count of unresolved critical packets and weighted standard packets per member/project, plus age. Configurable default: one critical packet or three standard packets awaiting attention blocks **new dependent discretionary work**. Already approved independent tasks can continue within their leases. Mandatory cancellation, failure, security, deadline and cost warnings are never suppressed. The TUI shows the packet queue and why dispatch is paused. The human may batch review standard packets, but not batch critical approvals with materially different scopes into an opaque confirmation.

### 9.2 Review packet schema

```yaml
schema_version: 1
packet_id: review-exp-004
owner_member_id: member-a
impact: critical
read_time_minutes_estimate: 3
objective: Test whether adaptive caching improves efficiency without accuracy loss.
summary:
  - Compared the frozen baseline and proposed method on the approved split.
  - Speed improved; accuracy preservation remains uncertain.
what_changed: The fixed-cache variant did not satisfy the predefined accuracy criterion.
why_it_matters: The current hypothesis needs a narrower or adaptive method.
key_evidence:
  - run_id: exp-run-004
    artifact_id: metrics-004
    location: 'validation/summary.json#/primary_metric'
    relation: refutes
uncertainties:
  - Need the preapproved repeat before making a robustness claim.
options:
  - id: option-a
    label: Run preapproved adaptive pilot
    cost_estimate: '$2; 25 minutes (illustrative)'
  - id: option-b
    label: Stop this direction and preserve the negative result
recommendation: option-a
required_action: choose_option
approval_payload_hash: '<exact proposed action hash>'
details_refs: [artifact-review-004, code-diff-004]
```

The master must separate observed facts, interpretation, recommendation and uncertainty. A summary cannot drop an important contradiction simply because it exceeds a length target. Default human-facing packet: one-line context, at most five key points, one decision (or explicitly linked decisions), cost/time consequences and evidence links. If no decision, say so. The estimate is only reading time, not a user performance score.

### 9.3 Human review and context restoration

- Review types: acknowledge information; approve exact action; reject; request changes; escalate to reviewer; record disagreement. Record actor, time, packet revision, decision and optional rationale.
- Opening an artifact is not approval. Closing a packet is not proof of comprehension. Use plain-English recap and optional user explanation when a critical scientific misunderstanding is detected, without mandatory quizzes for routine work.
- Each member has a last-seen event sequence and last-reviewed milestones. On resume, show changes since that point: progress, changed assumptions, rejected hypotheses, unresolved decisions, remaining resources and deadline.
- The UI supports drilling into original worker report, source location, diff or run manifest without needing a second model call. Master explanation requests are separately budgeted.
- During Sleep Mode, decisions remain queued; only explicitly preapproved independent tasks proceed. No bypass of critical gates on the basis that the researcher is absent.

### 9.4 Measuring whether R-2 reduces cognitive debt

Track packet length, median review time (opt-in measurement), critical backlog age, decisions reopened due to confusion, and ability to recover the project narrative. For evaluation, compare human understanding of a fixed research task with/without R-2 summaries using consented participants or a solo structured self-review (clearly label method and limitations). Do not optimize purely for shorter summaries; evaluate omission of material facts and correctness of evidence links. Never claim the proxy proves understanding.

## 10. Provider adapters and authentication

### 10.1 Adapter strategy

R-2 is not a credential broker. The provider adapter runs on the account owner's trusted worker/local daemon and exposes capabilities and sanitized usage status. Separate reasoning adapters (chat/tool calls) from full coding-agent adapters (native agent runtime). A single common domain contract handles both without forcing identical features.

| Adapter | Integration candidate | Auth / constraints |
|---|---|---|
| `mock` | Deterministic scripted events | No credentials; required CI fixture |
| `manual` | Export task prompt, human runs preferred tool, import structured output | Safe fallback for unsupported programmatic subscription integration |
| `claude-native` | Official Claude Code CLI or supported Agent SDK mode | Only approved usage/auth under current provider rules; do not assume subscription CLI automation is permitted |
| `codex-native` | Official Codex CLI/app-server, supported ACP bridge if available | Use documented native login/API or approved integration; no custom token scraping |
| `openai-api` | Official API | Member API key / scoped endpoint |
| `anthropic-api` | Official API | Member API key / authorized enterprise endpoint |
| `gemini-api` | Official API | Member API key / authorized endpoint |
| `local-model` | Ollama or compatible local HTTP endpoint | Local ownership; enforce endpoint trust and data policy |
| `acp` | Stable supported Agent Client Protocol | Negotiate protocol/capabilities; permissions are still checked by R-2 |

Do not infer that use of an executable with a personal subscription permits unattended third-party orchestration. For Claude Code, the CLI and Agent SDK exist ([CLI reference](https://code.claude.com/docs/en/cli-reference), [Agent SDK overview](https://code.claude.com/docs/en/agent-sdk/overview)); review applicable provider terms and supported authentication modes as a release gate. For Codex, the [app-server integration documentation](https://developers.openai.com/blog/codex-as-a-platform) is a useful starting point. If a provider's integration or quota interface is unavailable, use an authorized API, native interactive/manual workflow, or local model. Do not fabricate account access, pool subscriptions, bypass rate limits, or extract opaque OAuth/session credentials. This document does not grant any third-party rights.

### 10.2 Proposed Rust interface

Illustrative, not compilable until dependent domain types are implemented. Use `async_trait` or a boxed future strategy selected during implementation to support dynamic adapters.

```rust
#[async_trait::async_trait]
pub trait AgentAdapter: Send + Sync {
    fn id(&self) -> AdapterId;
    async fn probe(&self) -> Result<AdapterCapabilities, AdapterError>;
    async fn budget_status(&self) -> Result<BudgetObservation, AdapterError>;
    async fn start(&self, req: AuthorizedAgentRequest)
        -> Result<AgentRunHandle, AdapterError>;
    async fn cancel(&self, run: &AgentRunHandle)
        -> Result<CancellationReceipt, AdapterError>;
    async fn reconcile(&self, run: &AgentRunHandle)
        -> Result<ObservedRunState, AdapterError>;
}

pub struct AdapterCapabilities {
    pub supports_streaming: bool,
    pub supports_structured_output: bool,
    pub supports_tool_mediation: bool,
    pub supports_usage_observation: bool,
    pub supports_bounded_unattended: bool,
    pub supports_cancel: bool,
    pub supports_resume: bool,
    // Add a tested protocol version and supported auth/data classes.
}
```

`AuthorizedAgentRequest` is issued by the harness after approval/reservation. It contains a lease, bounded input context, tool grants, output schema, local workspace path and execution deadline. `AgentRunHandle` includes an attempt ID, opaque adapter-local run/session ID, normalized event receiver, cancellation token and completion receiver. The adapter never returns secret values as capabilities. A `true` capability must be backed by conformance tests; unknown/unsupported is safe-default false. An adapter that cannot mediate tool calls or enforce the necessary isolation cannot run privileged or unattended tasks. It may still be used read-only with non-sensitive input if policy permits.

### 10.3 Integration lifecycle

1. Discover installed binary/endpoint, version and supported protocol; check expected executable path and license.
2. Human selects an authorized authentication flow. Credentials stay in native auth or OS keychain, not in R-2 project config.
3. Probe capability through a harmless read-only test and display limitations. No hidden paid test.
4. For every request create an attempt, minimal scoped environment, isolated worktree and deadline. Use direct process argv, no interpolated shell strings. Limit stdout/stderr, parse bounded framed events and redact.
5. Normalize provider event/usage/error fields. Preserve provider-specific metadata in redacted extension fields, not in core state.
6. Handle permission requests through harness. Reject unknown requests and unsafe tool modes. Cancellation is issued by the supervisor; a provider acknowledgement is not proof that remote billing immediately stopped.
7. Validate final structured result against schema; permit a bounded repair request only if budget and task policy allow it. Never mark invalid output as success.
8. Record version, session reference (local only), observed model ID/usage, task scope and output artifact hashes. On provider switch, rebuild context from R-2 records instead of attempting to transfer provider-native hidden state.

### 10.4 Provider error taxonomy

`AuthRequired`, `AccessDenied`, `UnsupportedCapability`, `RateLimited`, `QuotaExhausted`, `BudgetUnknown`, `ProviderUnavailable`, `InvalidResponse`, `ContextTooLarge`, `ToolRequestDenied`, `TimedOut`, `Cancelled`, `TerminationUnknown`, `ProtocolMismatch`, `InternalError`. Preserve retryability, whether usage was incurred, safe human message, provider request ID if allowed, and machine details without secrets. On auth failure, pause and ask the member to reauthenticate; never automatically switch billing accounts.

### 10.5 Key handling

Use separate processes/identities for model connection and untrusted generated code. Model adapters may need provider secrets; experiment processes must not inherit them, browser profiles, Git tokens, coordinator admin credentials or home-directory access. A tool broker gives the adapter narrowly authorized execution operations. When an existing native agent cannot be isolated to this standard, disable its unsafe tool execution and use manual/read-only mode or an approved isolated environment. Secret values never pass over shared task messages. Avoid logging environment dumps and raw HTTP headers. Test with canary credentials.

## 11. Budgets and research taste

### 11.1 Resource dimensions

| Dimension | Unit / accounting | Observation source |
|---|---|---|
| API money | integer USD micros, per billing account; configurable conversion if needed | Actual API usage where supplied, versioned price schedule, conservative estimate |
| Model usage | input/output/cached tokens, request count, time-window quotas | Provider observations; may be unavailable or delayed |
| Subscription capacity | provider-defined quota class/window; not equivalent to API dollars | Official quota endpoint if supported, otherwise user-declared estimate/unknown |
| CPU | core-seconds reserved; measured use when possible | Runtime/cgroup or worker telemetry |
| GPU | device-seconds and concurrency | Worker lease and telemetry; provider cloud charges separate |
| RAM/disk | bytes, concurrency/reservation and actual high water | Runtime measurement |
| Wall time | seconds and deadline | Monotonic timers / UTC coordinator deadline |
| Human review | estimated minutes, critical queue depth | Review policy/optional observed review duration |

Budget scopes: project-wide, member-owned, provider account, worker/resource, sprint phase, task, Sleep session. A task must fit **all applicable ceilings**; a member's private plan may be tighter than team limits. Different provider quotas are not fungible. Local models may have no marginal API charge but still consume compute/time. Subscription sunk cost is not a reason to assume unlimited usage.

### 11.2 Budget observations

```rust
pub enum ObservationQuality { Exact, Estimated, Unknown, Stale }
pub struct BudgetObservation {
    // Amounts carry units and applicable windows; unknown has no numeric value.
    pub dimension: BudgetDimension,
    pub remaining: Option<u64>,
    pub quality: ObservationQuality,
    pub observed_at: Timestamp,
    pub resets_at: Option<Timestamp>,
    pub provenance: ObservationSource,
}
```

No invented conversion from Claude Code subscription usage to token balance. If quota is unknown, display unknown and provide a safe manual workflow. Unknown does not mean infinite or zero. Unattended paid/model work must have a conservative enforceable bound; if the adapter cannot establish one, block that action in Sleep Mode. Humans may approve limited interactive use with explicit uncertainty, without overriding hard project caps. Use user-supplied estimates as estimates, not authoritative vendor balances.

### 11.3 Atomic reservation algorithm

```text
reserve(task_attempt, ceilings):
  BEGIN IMMEDIATE (SQLite) / serializable transaction
  validate task revision, current policy, approval, lease eligibility
  for each applicable budget account + dimension:
      available = limit - committed_actual - active_reservations - unreconciled_hold
      require known enforceable bound and requested <= available
  insert reservation rows with unique attempt/account/dimension keys
  acquire required worker slots and issue fenced lease in same transaction
  append durable event and commit
  return lease

reconcile(attempt, usage):
  validate lease/fence and idempotency key
  record observed actual + confidence; release only known-unused reservation
  retain uncertainty hold for unreconciled remote charges
  if actual exceeds estimate/ceiling, record overrun, freeze further spending
  append audit event; never falsify amounts to fit cap
```

Handle integer overflow and negative values; ensure nonnegative available semantics except explicit overrun status. Reservation and dispatch are separate: dispatch failure releases or expires unused reservations after reconciliation. Apply per-call ceilings in the adapter and runtime resource constraints; a database reservation alone cannot stop a remote provider from charging. External provider caps and cancellation behavior may be imperfect. Report residual overshoot risk, use safety margin and supported provider-side spend controls when available, and avoid claiming mathematically exact money caps across remote services.

### 11.4 Planning with resources

Maintain a per-phase allocation envelope, a final verification reserve, and cost estimates (lower/expected/upper where feasible). A candidate plan that exceeds the high-confidence available budget should be downgraded or blocked. Run small pilots to estimate cost and throughput; reuse outputs only when cache keys include exact data/code/config/protocol/environment and rights allow reuse. Present trade-offs: fewer hypotheses, cheaper providers, shorter validated pilot, reuse checkpoint, narrower claim. Explicitly warn when reducing seed counts or dataset size changes inferential strength.

### 11.5 Research taste hierarchy

| Layer | Example | Precedence |
|---|---|---|
| Scientific constitution | Preserve negative findings, disclose test leakage, cite evidence | Highest; cannot be weakened by preference |
| Project policy/spec | Frozen metric, data rights, accepted contribution, deadline | Overrides personal taste |
| Team taste | Lightweight methods, systems contributions, cost-sensitive testing | Guides rankings among valid alternatives |
| Member taste | Plain English, math-first/intuition-first, favorite tools | Personalizes explanation and proposals |
| Task style | 3-minute review, venue word limit, particular output format | Must respect all higher layers |

Taste is a typed, versioned configuration, not solely a prompt. Changes that alter research methodology or commitments need review. Keep a human-editable rationale. When requirements conflict, report conflict rather than silently optimizing for the loudest preference. Tests verify a preference for positive results cannot override preservation of contradictory evidence.

## 12. Execution, scheduling, and compute

### 12.1 Worker registration and resource offers

Worker advertises ID, owner, OS/arch, CPU slots, RAM/disk limit, GPU devices/runtime, supported sandbox type, provider adapter capabilities, data classes, installed environments, availability window, estimated cost and heartbeat. Capability declarations are checked on registration with safe local probes. User chooses which resources to lend and can withdraw them. A laptop battery or network disconnect may invalidate availability; never assume it remains online overnight.

```yaml
worker_id: worker-example
owner_member_id: member-b
labels: [linux, cuda, gpu]
resources:
  cpu_cores: 8
  ram_bytes: 34359738368
  gpus: 1
  disk_bytes: 107374182400
allowed_task_kinds: [experiment, verification]
allowed_data_classes: [public, team_shareable]
provider_adapters: [] # compute only; no model credential required
max_concurrent_jobs: 1
sandbox: rootless_container
```

Worker offers are explicit permission, not transfer of an account. A compute-only worker can execute code generated by another member without using their model subscription. Restrict work by data rights, project, resources, approved environment, time and owner cap.

### 12.2 Scheduling

Coordinator selects ready tasks with satisfied dependencies, current authorization and no blocking review. Filter workers by compatibility, resource capacity, data class, task kind, owner consent and current health. Choose worker minimizing estimated finish time/cost while respecting fairness and deadline critical path. First implementation may use FIFO within priority class and first compatible worker. Store scheduling decision and rejected reasons. Limit concurrent agent calls and compute jobs per member and project. Avoid oversubscribing GPU memory or CPU by treating resource requirements as reservations, not just labels.

Task and worker lease acquisition must be atomic. Use increasing fencing token scoped to task/attempt and coordinator epoch. Worker heartbeats report attempt ID, lease ID, progress, observed usage and process identity. Renewal is coordinator-authorized and bounded by original approval/plan expiry. A disconnected worker must self-stop at local lease deadline. All uploads/results validate the current fence; late results may be retained as quarantined diagnostic artifacts but cannot supersede accepted results automatically.

### 12.3 Execution pipeline

```mermaid
sequenceDiagram
  participant C as Coordinator
  participant W as Worker supervisor
  participant S as Isolated sandbox
  participant A as Artifact store
  C->>C: Validate approval + reserve resources + issue lease
  W->>C: Poll and accept lease
  W->>W: Verify snapshot, allowed effects, lease, data rights
  W->>S: Prepare read-only inputs and scoped workspace
  W->>S: Run approved entrypoint with limits
  loop Until complete or revoked
    W->>C: Heartbeat and sanitized usage
    C-->>W: Continue within lease / stop
  end
  S-->>W: Exit + metrics and outputs
  W->>W: Validate schema, hash outputs, scan rights/secrets
  W->>A: Stage authorized artifacts
  W->>C: Complete attempt with fence and manifests
  C->>C: Reconcile reservations; enqueue evidence review
```

Worker should checkout exact commit in a dedicated Git worktree, mount dataset read-only, stage writable outputs separately, and use a frozen execution environment. Build dependencies in an approved preparation step; no arbitrary pip install/network access during an experiment unless allowed. For macOS, container/VM support and GPU/Metal isolation differ from Linux; benchmark and validate supported combinations. If a strong isolation backend is unavailable, permit only a visibly supervised, trusted manual workflow with no unattended or untrusted-code claims. Worktrees protect branches, not credentials or host files.

### 12.4 Sandbox requirements

- Deny host home, keychain sockets, SSH agent, Docker daemon socket, provider/browser credentials and unrelated repo access. Mount only task inputs and outputs. Untrusted experiment process cannot launch an unrestricted sibling or escape quotas through nested tools.
- Enforce CPU/memory/disk/wall limits where supported, process tree termination, no privilege escalation, restricted network by default, and no arbitrary access to remote worker services.
- Use rootless containers/VMs or separately isolated OS accounts with verified platform controls; document limitations. Never advertise full isolation merely because environment variables are cleared or files are in a worktree.
- Require explicit approval for dependencies, egress hosts, sensitive data, remote GPU use and any resource purchase. No implicit shell expansion of user/model arguments. Use safe path normalization, refuse symlink escapes, reject malicious archive extraction and enforce size limits.
- Separate staging artifact upload from experiment sandbox. Worker supervisor receives a scoped upload credential or signed URL; sandbox cannot write accepted evidence directly.
- Kill whole execution group on cancellation and verify actual exit. For remote jobs, send cancellation and reconcile. If stop cannot be confirmed, mark `TerminationUnknown`, keep budget hold and alert owner.

### 12.5 Reproducibility and caching

Cache key should include code commit/tree hash, entrypoint/config hash, data version/split hash, environment/container digest, relevant dependency versions, random seeds, output schema, hardware/backend when materially relevant and rights scope. Never assume training/evaluation output deterministic across hardware. Reuse cached baseline only with documented comparability and human review when required. Store run-level hardware, timings, seed and environment metadata; optional checkpoints have immutable hashes. Cache invalidation is conservative. An experiment rerun creates a new attempt and result even if byte-identical. For stochastic workloads retain variance and do not cherry-pick favorable seeds.

## 13. Sleep Mode and safety controls

### 13.1 Semantics

Sleep Mode is **preauthorized bounded execution**, not an always-on agent. A researcher explicitly approves a finite plan with a deadline, maximum attempts, spend and compute, allowed tasks and effects, allowed workers/providers, and stop conditions. The system may execute the listed tasks while the user is away. It may not interpret "do whatever is necessary" as authorization to alter research direction, credentials or budget. It may complete already authorized independent tasks after another task blocks if the plan explicitly permits it; otherwise pause.

### 13.2 Plan example and activation

```yaml
schema_version: 1
sleep_plan_id: sleep-001
owner_member_id: member-a
accepted_commit: '<git-sha>'
policy_hash: '<sha256>'
expires_at_utc: '2026-12-09T01:00:00Z' # illustrative
max_wall_seconds: 28800
tasks:
  - {id: task-001, revision: 2, max_attempts: 1}
  - {id: task-004, revision: 1, max_attempts: 2}
limits:
  api_cost_usd_micros: 15000000
  gpu_seconds: 14400
  max_total_attempts: 3
allowed_workers: [worker-a, worker-b]
allowed_adapter_accounts: [member-a-authorized-api]
allowed_effects: [read_approved_inputs, write_worktree, stage_artifacts, run_experiment]
forbidden_effects:
  - modify_hypothesis_or_protocol
  - change_limits_or_permissions
  - push_main_or_merge
  - purchase_compute
  - retrieve_new_restricted_content
  - external_submission
on_blocked_task: pause_dependents
stop_on:
  - revoked_or_expired
  - budget_limit_or_unknown
  - worker_lease_expired
  - security_violation
  - unplanned_scientific_decision
  - isolation_failure
```

Before activation, show plan summary, task graph, exact limits, known quota uncertainty, data and network access, workers, expiration, and kill-switch instructions. Check current policy/snapshot, worker capacity, safety capability, reservations, pending approvals and deadline reserve. Bind explicit human approval to canonical plan hash. A material edit creates a new plan and approval. Empty/no explicit task list is invalid. Default off; no scheduled activation without separate authorization.

### 13.3 State machine and safety switch

```mermaid
stateDiagram-v2
  [*] --> Interactive
  Interactive --> Proposed: draft sleep plan
  Proposed --> Armed: exact human approval and validation
  Proposed --> Interactive: reject
  Armed --> Running: activate within approval
  Running --> Paused: blocking decision or safe pause
  Running --> Completed: all authorized tasks terminal
  Running --> Stopping: expiry / kill switch / violation
  Paused --> Stopping: expiry / stop
  Armed --> Stopping: revoke
  Stopping --> Stopped: termination confirmed
  Stopping --> TerminationUnknown: remote termination not confirmed
  Completed --> Interactive: digest reviewed
  Stopped --> Interactive: digest reviewed
  TerminationUnknown --> Interactive: reconciliation and explicit risk review
```

Stop controls must not depend on the Master Agent or provider quota. TUI `F12` and `r2 stop --scope ...` send an authenticated deterministic stop command. Stop transaction marks session/task/project dispatch disabled, increments epoch/fence where appropriate, revokes leases, and enqueues cancellation commands. Local supervisors also offer an offline stop path for their own work. Workers check revoked/expired leases and stop their process trees; coordinator confirms termination, tracks remote unknowns and keeps applicable holds. Emergency stop does not delete data. Resume requires fresh authorization; no automatic restart after stop or daemon reboot.

Stopping project-wide may affect other members; role checks apply, but immediate local stop is always available to the owner. If network partition prevents centralized notification, worker lease expiry provides a bounded fallback (configured short interval, e.g. 30–60 seconds, tested and tunable). Do not promise instantaneous remote termination or billing cessation. A daemon crash does not silently turn supervised work into unattended execution. Daemon startup reconciles orphan processes before allowing new dispatch.

### 13.4 Morning digest

Show completed vs planned tasks, failed/blocked/cancelled/unknown jobs, actual and estimated spend, remaining resources, important findings and contradictions, changed artifacts, required decisions and safe next step. Include links to raw logs and evidence. No automatic approval or merge. If the user asked for a 3-minute digest, keep it concise but surface safety or methodology issues even if it exceeds that target.

## 14. Literature discovery and full-text review

### 14.1 Design objective

A literature agent should discover, retrieve, read, verify, and compare original papers rather than produce a plausible literature review from model memory. Search engines and AI research services are discovery aids, not proof of a claim. R-2 should preserve a reproducible search trail, seek full text when permitted, and surface the limits of its search coverage.

### 14.2 Source adapter catalog

| Source | Use | Initial priority | Constraints |
|---|---|---|---|
| arXiv | Preprint discovery, versions, public full text | P0 | Preprints are not automatically peer reviewed; respect service limits and license |
| Semantic Scholar | Metadata, related work, citations, references, open-access links | P0 | Academic Graph API; respect keys, rate limits, available fields |
| User-provided PDFs / URLs | Known relevant papers and source material | P0 | Validate file type, identity and processing rights |
| Crossref | DOI resolution and bibliographic reconciliation | P1 | Metadata only is not evidence of paper findings |
| Unpaywall | Open-access location discovery | P1 | Resolve legal access; check version/license |
| Consensus | Query-based academic discovery and synthesis via authorized API/MCP | P1 | Separate account quota; validate claims against original papers |
| OpenAlex | Broad scholarly metadata and citation discovery | P1 | Check API terms, coverage and quota at implementation |
| Publisher sites | Version of record, corrections, supplementary material | P1 | Publisher-specific permissions and access controls |
| Institutional library | Licensed access through a visible browser | P1 | Human login; license-specific restrictions on download, AI processing and sharing |
| Discipline-specific indexes | PubMed, DBLP, ACL Anthology, etc. | P2 | Choose per research domain; no need for every source at launch |

MVP should use arXiv, Semantic Scholar, manual file import and a URL resolver. Add Consensus early for useful cross-source discovery, but never make a paid literature API mandatory. Every source has independently budgeted usage and can fail without blocking the entire search.

### 14.3 Source adapter and resolver interfaces

```rust
#[async_trait::async_trait]
pub trait LiteratureSource: Send + Sync {
    fn id(&self) -> SourceId;
    async fn search(&self, q: SearchRequest) -> Result<SearchPage, SearchError>;
    async fn metadata(&self, id: ExternalPaperId) -> Result<PaperCandidate, SearchError>;
    async fn related(&self, id: ExternalPaperId, kind: RelationKind)
        -> Result<SearchPage, SearchError>;
}

pub enum FullTextResolution {
    PermittedOpenAccess { location: SourceLocation, rights: RightsDecision },
    NeedsHumanAccess { landing_page: String, reason: String },
    NeedsRightsReview { location: SourceLocation, reason: String },
    PartialText { location: SourceLocation, known_sections: Vec<String> },
    AbstractOnly { reason: String },
    Unavailable { reason: String },
}
```

`SearchRequest` records question, query text, source, time range, filters, candidate limit and cursor. `SearchPage` returns normalized candidates plus source-native IDs, pagination, quota observations and warnings. Keep raw source response privately where permitted and useful; do not assume all source fields are redistributable. Normalize status codes (auth, rate limit, timeout, not found, invalid source, rights denied), bounded retry, and rate-limit compliance. Search query variations are explicit child operations within budget.

### 14.4 Pipeline

```mermaid
flowchart TB
  Q[Research question + search plan] --> P[Parallel authorized discovery sources]
  P --> N[Normalize metadata and deduplicate]
  N --> R[Rank relevance and prior-art risk]
  R --> F[Resolve legal full-text locations]
  F --> O[Open access / permitted upload]
  F --> H[Human browser access / rights review]
  F --> A[Abstract-only or unavailable]
  O --> E[Parse and index permitted full text]
  H --> E
  E --> V[Source-location-linked review]
  A --> V
  V --> C[Related-work matrix and uncertainty report]
```

1. Generate a scoped search plan: key terms, synonyms, related methods, application domain, competing terminology, timeframe and inclusion/exclusion rationale. Do not search only for the preferred idea.
2. Query authorized discovery sources in parallel within request and cost budgets. Record exact terms, filters, times, sources, result counts where returned, and truncation/pagination limits.
3. Normalize identifiers: DOI, arXiv ID + version, Semantic Scholar ID, venue, title, authors, year. Prefer exact identifier matches; use fuzzy title/author matching as a candidate for review, not destructive merge. Link preprint and version of record without treating them as identical evidence. Keep correction/retraction information when known.
4. Rank by relevance, methodological similarity, competing contribution, credibility and ability to read full text. Citation count alone is not evidence quality. Preserve exclusion reasons and closest negative prior art.
5. Resolve full text through permitted open-access sources, publisher links, user upload, then institutional browser handoff. Do not use paywall bypass, bulk scrape, or unauthorized mirrors.
6. Parse text with page/section anchors; extract tables and figures where needed, mark extraction errors and unreviewed sections. PDF/OCR output is untrusted, and OCR must not be represented as exact source text without verification. For decisive findings, verify the relevant page/table/figure directly.
7. Review full text against the research question. Record inputs, methodology, dataset, baselines, main findings, limitations, relation to the proposed contribution, and supporting source locations. Separate author-reported claims from R-2 interpretation.
8. Generate a compact prior-art matrix and search coverage report. Cite original sources. Highlight closest competitors, unresolved papers, and what could invalidate the novelty hypothesis.

A 48-hour sprint may use a rapid structured review rather than a systematic review. Do not label it systematic unless a suitable protocol, search coverage and screening process genuinely support that label.

### 14.5 Paper record and source locations

```yaml
schema_version: 1
paper_id: paper-example
identifiers:
  doi: null
  arxiv: 'example-id-v1'
  semantic_scholar: null
title: Example paper title
version_kind: preprint
bibliographic_status: verified_against_source
retrievals:
  - source: arxiv
    retrieved_at: '2026-12-08T07:00:00Z'
    landing_page: 'https://example.org/paper'
    access_level: full_text
    document_sha256: '<sha256>'
    parse_status: partial # e.g. figures still need manual inspection
rights:
  classification: open_with_conditions
  local_read: allowed
  external_model_processing: needs_review
  team_redistribution: needs_review
  notes_sharing: allowed_if_policy_permits
  decision_by: member-a
  provenance: '<license or human rights-review reference>'
review:
  state: partially_reviewed
  sections_reviewed: [introduction, methods, results]
  sections_unreviewed: [supplement]
  observations:
    - id: obs-001
      summary: The authors report a comparison under a specified benchmark protocol.
      source_location:
        page: 6
        section: Results
        table: 'Table 2'
        document_sha256: '<sha256>'
      interpretation: author_reported
      verification: needs_human_check
```

Use explicit access levels `metadata_only`, `abstract_only`, `partial_text`, `full_text`; review completeness is a separate field. `full_text` means the document was accessible, not necessarily that every section was read or independently checked. Source locations should bind a document version/hash, page/section and optional figure/table/paragraph marker. Use exact quotations only when necessary and allowed, with attribution. The example has placeholder values, not a real citation.

### 14.6 Full-text access and licensing policy

Access and rights are distinct. Reading a PDF in a library portal does not automatically authorize third-party AI processing, redistribution, unlimited downloading, bulk mining or shared storage. Default rights for unknown/restricted content are deny external processing and deny redistribution. A rights decision records actor, basis, scope, permitted operations, and expiry/review requirements. A user uploading a file must still choose its data class; public URL does not prove a public license.

R-2 should maintain a `RightsGate` at every retrieval, parse, storage, context assembly, model request, export and Git boundary. For RMIT or other university library access, consult the applicable license/library guidance before processing. RMIT's [copyright advice](https://www.rmit.edu.au/library/study/copyright-advice) is a starting point, not a blanket authorization for AI ingestion. If full text cannot be processed under applicable permissions, the human may read it and enter permitted notes/metadata, or use a permitted local review workflow. Do not upload the full PDF to the team's private GitHub repo or external model by default.

### 14.7 Visible browser handoff

```mermaid
sequenceDiagram
  participant M as Master Agent
  participant D as Local daemon
  participant B as Dedicated visible browser
  actor H as Researcher
  M->>D: Propose opening exact paper landing page
  D->>H: Access required and rights warning
  H->>D: Approve browser handoff
  D->>B: Open allowed institution/publisher URL
  H->>B: Authenticate manually, including MFA
  H->>D: Confirm login complete
  D->>B: Navigate within approved scope or request manual download
  B-->>D: Authorized source file or page reference
  D->>D: Validate file, identity, rights and access level
  D-->>M: Source record or explicit restriction/blocker
```

The user controls authentication; never ask for password/MFA code in chat or transfer cookies to a remote worker. The browser adapter must use a dedicated visible session with scoped domain/navigation permissions, no general access to the user's existing browsing history, and an immediate stop/revoke mechanism. R-2 may launch a URL in the system browser and support manual import first. Automated post-login navigation is a later capability gated by browser integration testing, institution/publisher terms, user confirmation and data-rights checks. Human must intervene when new login, paywall, terms, purchases, or unexpected domains appear. Do not allow institutional browser automation in Sleep Mode by default.

### 14.8 Novelty assessment output

| Paper | Access / reviewed | Contribution | Overlap with ours | Important difference | Risk / next check |
|---|---|---|---|---|---|
| P-001 | Full text, methods/results | Author-reported method | High | Different evaluation protocol | Verify whether code already implements proposed change |
| P-002 | Abstract only | Apparent related method | Unknown | Unknown | Obtain full text before claiming novelty |

A report must state search dates/sources, queries, screened counts or unknowns, closest works, limitations, inaccessible papers and uncertainty. Allowed phrasing: "We did not identify a directly matching method in the searched sources, subject to these limits." Forbidden: "100% novel" based on failed retrieval or model knowledge. Link candidate novelty to testable differences and evidence, not just a combination of keywords.

## 15. Scientific method, experiments, and evidence

### 15.1 Research specification and hypothesis

The lead approves a machine-readable research spec with problem, intended audience/venue, target contribution, data access, constraints, primary outcome, baseline, initial evaluation rules and non-goals. Do not force a positive result as a success criterion. Example hypothesis record:

```yaml
schema_version: 1
hypothesis_id: hyp-001
revision: 1
statement: An adaptive gate reduces redundant computation without unacceptable loss on a specified detection benchmark.
mechanism: Reuse cached features only when the approved change signal indicates low redundancy risk.
research_question: rq-001
falsifier: The method fails the preregistered accuracy tolerance or efficiency target.
primary_outcomes: [accuracy_metric, end_to_end_latency]
prior_art_refs: [paper-example]
assumptions:
  - The baseline protocol is reproducible.
  - Public benchmark inputs are available.
  - Efficiency is measured under comparable conditions.
status: proposed
alternatives: [no_cache_baseline, fixed_interval_gate]
expected_resource_cost: estimate_required
```

This is illustrative, not an actual research finding or selected hackathon topic. A hypothesis can be `proposed`, `selected`, `rejected`, `tested`, `supported_with_scope`, `refuted`, `inconclusive`, or `superseded`. Rejected and superseded records remain discoverable.

### 15.2 Protocol freeze

For confirmatory work, record and approve:

- dataset identity/version, license, checksum, train/validation/test or equivalent evaluation split, inclusion/exclusion and preprocessing;
- model/baseline versions, implementation commit, hardware/environment, hyperparameters, seeds and tuning budget;
- primary and secondary metrics, units, direction, aggregation, comparison criteria, uncertainty/analysis method and failure rules;
- experimental factors, controls, required ablations, sample/seed count, stopping rule, and planned handling of missing data;
- separation of exploratory pilot versus confirmatory evaluation; when available, held-out test protection;
- allowed reuse, changes requiring reapproval, scientific limitations, and reviewer.

Use a typed `Protocol` hash. Drafting a protocol is not activation. Run manifests reference the frozen revision, not the current mutable spec. The harness can validate the declared configuration and split identity; it cannot prove scientific validity or prevent all human test-set leakage. If human or agent inspects held-out test data prematurely, record it and downgrade/relate affected claims, or create a new valid evaluation plan. Never conceal leakage.

### 15.3 Run manifest and metrics

```yaml
schema_version: 1
run_id: run-001
experiment_id: exp-001
attempt_id: attempt-001
hypothesis_id: hyp-001
protocol: {id: protocol-001, revision: 1, sha256: '<sha256>'}
run_class: exploratory
inputs:
  git_commit: '<git-sha>'
  dirty_tree: false
  config_sha256: '<sha256>'
  dataset_manifest_sha256: '<sha256>'
  split_sha256: '<sha256>'
  environment_digest: '<digest>'
  seeds: [42]
execution:
  worker_id: worker-example
  os: linux
  architecture: x86_64
  hardware_fingerprint: '<non-sensitive description>'
  entrypoint: ['python', 'scripts/run_eval.py', '--config', 'configs/pilot.yaml']
  exit_code: 0
  started_at: '2026-12-08T07:00:00Z'
  ended_at: '2026-12-08T07:10:00Z'
metrics:
  - name: validation_accuracy
    value: 0.81
    unit: fraction
    split: validation
    direction: maximize
    aggregation: mean
    source_artifact_id: metrics-001
    source_location: '/validation/accuracy'
  - name: end_to_end_latency_p95
    value: 43.2
    unit: ms
    split: validation
    direction: minimize
    aggregation: p95
    source_artifact_id: metrics-001
    source_location: '/validation/latency_p95'
artifacts: [metrics-001, logs-001, config-001]
execution_status: completed
scientific_validity: needs_review
review_status: pending
known_limitations: [Pilot only; not evidence of final test-set performance.]
```

All numbers above are fictional schema examples. Metrics are generated by controlled evaluation code, not copied from LLM prose. Require schema and finite-value validation, expected sample counts, units, error states, comparable split/protocol and exact artifact hash. Missing metrics must be explicit null + reason, not zero. Save raw predictions/measurements where permitted to enable independent metric recalculation. Preserve all attempts including crashes, excluded samples and reasons. Use a standardized `metrics.json` contract with extensible registered metric definitions; reject an unknown metric that is used for automatic acceptance until reviewed.

### 15.4 Verification pipeline

| Stage | Check | Authority |
|---|---|---|
| Structural | Manifest/schema/hash, file completeness, process exit | Deterministic |
| Protocol | Code/config/dataset/split/seed/environment match | Deterministic + human interpretation |
| Metric | Recompute selected metrics from raw outputs, verify units/aggregation | Deterministic evaluator |
| Comparability | Same intended evaluation conditions and appropriate baseline | Hybrid; reviewer resolves material differences |
| Scientific | Effect size, uncertainty, confounders, validity of conclusion | Human reviewer with analyst support |
| Reproduction | Independent run or independently executable instructions, discrepancies | Reproducer + human |

A critic LLM may find suspicious results or missing controls. It cannot substitute for actual metric computation or independent evaluation. R-2 should support project-specific validators through explicit trusted plugins; generated code is not trusted validation code simply because it is named `verify.py`. Pin evaluator version. For high-priority results, require an independent check or explicitly state why it could not be done.

### 15.5 Claim–evidence graph

```yaml
schema_version: 1
claim_id: claim-001
revision: 1
text: The method reduces measured latency under the frozen evaluation setup.
claim_type: empirical
scope:
  dataset: dataset-example
  protocol_id: protocol-001-v1
  hardware: worker-example configuration
status: candidate
evidence_links:
  - evidence_type: experiment_run
    evidence_id: run-001
    artifact_id: metrics-001
    location: '/validation/latency_p95'
    relation: supports
  - evidence_type: experiment_run
    evidence_id: run-002
    artifact_id: metrics-002
    location: '/validation/latency_p95'
    relation: challenges
limitations:
  - Generalization beyond this hardware and split is not established.
review:
  state: pending
  actor: null
  rationale: null
```

Claim statuses: `candidate`, `supported_with_scope`, `partially_supported`, `refuted`, `inconclusive`, `invalidated`, `superseded`. Evidence links can support, refute, qualify or contextualize. A claim may have both supporting and contrary evidence; the review must address both. Model self-confidence is not evidence. Promotion requires validated source IDs, valid access/review state, necessary methodological controls and human approval. Changing underlying evidence invalidates affected claim revisions and manuscript mapping until re-reviewed. Distinguish literature claims (authors report X), experimental claims (our run measured X), interpretation (consistent with mechanism Y), and hypotheses (we expect Z).

### 15.6 Evaluation and reproduction bundle

Export a run manifest index, accepted commit, environment lockfiles/container definitions, scripts, configs, dataset download/access instructions, artifact hashes, selected metrics/tables, limitations and a reproduction command. Do not embed credentials, restricted datasets, licensed PDFs or private prompts by default. Include unavailable artifacts and reasons. A reviewer should be able to identify exactly which experiment produced each main table cell, rerun essential experiments with permitted inputs, and understand whether a result is stochastic, approximate, or hardware-specific. Export draft and accepted bundles distinctly.

## 16. Manuscript architecture

### 16.1 Problem and solution

Current writing agents tend to know the whole project in advance, expose too much implementation detail early, repeat numbers everywhere, overuse cross-references, and report every observation because it exists. R-2 should separate **research records (comprehensive)** from **manuscript (selective argument)**. The manuscript is not a chronological transcript of what agents did.

### 16.2 Pipeline

```mermaid
flowchart LR
  E[Reviewed evidence and contrary findings] --> C[Approved claim registry]
  C --> N[Scientific narrative / contribution hierarchy]
  N --> O[Section outline and context contracts]
  O --> D[Section drafts]
  D --> V[Claim/citation/number validation]
  V --> R[Scientific editor and reviewer]
  R --> H[Human manuscript review]
  H --> X[Build, reproducibility bundle and export]
```

1. Freeze a versioned evidence snapshot for writing. Establish the single main research question, main contribution, secondary claims, closest prior art, and important limitations.
2. Draft the narrative in plain English before writing formal prose. For each paragraph or section, ask: What does the reader need to learn here? Why does the next argument follow?
3. Select primary and supporting evidence according to the approved protocol and contribution, not favorable values. Record explicit inclusion/exclusion decisions for figures, tables and results.
4. Build a section-specific context bundle. Section writers receive the shared narrative and approved claims relevant to the section, plus necessary definitions. They do not receive all logs and future section prose by default.
5. Produce drafts with claim references and verified citation keys. Generate tables/figures from actual artifacts rather than ask the writer to manually reproduce values.
6. Run deterministic checks for citation resolution, numeric lineage, missing definitions/references, formatting and broken figure/table links. Run editorial critique for argument, redundancy, chronology, unexplained jargon and omissions.
7. Human approves the manuscript; late new results create a new evidence snapshot and require claim/section revalidation. Do not silently rewrite the scientific conclusion after freeze.

### 16.3 Section contracts

| Section | Required context | Expected argument | Avoid |
|---|---|---|---|
| Abstract | Problem, final approved contribution, key measured outcome, major scope | Self-contained summary | Exhaustive metrics, new unsupported claims |
| Introduction | Problem, motivation, related gap, contribution list | Why the problem matters and what this work adds | Detailed internals, every result, mechanical forward references |
| Related work | Verified closest works, comparisons, limitations | Position the contribution honestly | Abstract-only methodological certainty, strawman comparison |
| Method | Design rationale, definitions, approved algorithm, diagrams | Explain mechanism in reproducible order | Claiming benefits without evidence, unexplained symbols |
| Experimental setup | Frozen protocol, baselines, data, metrics, settings | Fair and reproducible evaluation | Hiding exclusions or changing criteria after results |
| Results | Primary/secondary outcomes, uncertainty, required negative findings | Answer research questions | Dumping every run/log, selectively omitting contradictory results |
| Discussion | Approved interpretations, limitations, trade-offs, failure modes | What findings mean and do not establish | Causal/generalization overclaims |
| Conclusion | Main supported result, scoped implication, future work | Close the scientific argument | New numbers or unsupported promises |
| Supplement | Full methodological detail, extra tables, additional runs | Auditability without narrative overload | Moving material limitations out of sight |

Write introduction after an agreed narrative exists; final abstract is often written after results are verified. The solution is not pretending the writer does not know the outcome. It is using bounded context and an outline so the reader encounters concepts in a sensible order. Legitimate forward references are permitted when useful. Avoid brittle blanket rules like "never reference a later section".

### 16.4 Narrative and evidence selection contract

```yaml
schema_version: 1
manuscript_revision: ms-v1
accepted_evidence_commit: '<git-sha>'
research_question: rq-001
main_contribution: '<human-approved contribution statement>'
claim_ids: [claim-001-v2]
sections:
  - id: introduction
    purpose: Establish the problem, gap and scoped contribution.
    allowed_claim_ids: [claim-001-v2]
    required_definitions: [baseline, proposed_method]
    max_words: 650
  - id: results
    purpose: Answer the approved evaluation question.
    required_claim_ids: [claim-001-v2]
    required_counterevidence_ids: [run-002]
    figure_ids: [fig-primary]
    max_words: 900
selected_evidence:
  - id: fig-primary
    artifact_refs: [metrics-001, metrics-002]
    inclusion_reason: Directly answers the primary research question.
excluded_from_main_text:
  - id: diagnostic-log-001
    reason: Implementation diagnostic; not necessary to interpret primary result.
    destination: supplement_or_reproduction_bundle
```

Numbers and lengths are examples. The editor should check whether each metric is necessary to support a specific claim. A latency table can carry six useful measurements; prose should emphasize the most relevant comparison, uncertainty and trade-off. Contradictory and material negative findings must remain visible. Selective evidence is not cherry-picking when selection is transparent, scientifically justified, and complete for interpretation of the claims.

### 16.5 Drafting and validation mechanics

- Use manuscript source files (Markdown or LaTeX) plus a sidecar mapping stable paragraph/claim IDs to evidence/citations. A temporary drafting notation may use `[[claim:claim-001-v2]]` and `[[metric:run-001/latency_p95]]`, compiled into text/table values by the exporter. Keep mapping in bundle; do not emit internal markers in final paper.
- Numeric values from run artifacts are rendered with predefined units/rounding and uncertainty. The deterministic checker flags numbers not linked to an approved metric or verified literature source. It cannot determine whether every prose claim is scientifically sound; human review remains required.
- Validate bibliography keys against source records and version. Do not allow an LLM to invent DOI, authors, title or citation. Use Crossref/source metadata where permitted. Flag inaccessible references and correction/retraction uncertainty.
- Keep terms, symbols, abbreviations and method name consistent via a glossary. Flag undefined abbreviations, redundant paragraphs, repetitive claims, unsupported superlatives (e.g., "SOTA"), unexplained cross-references and overlong sentences. Treat stylistic heuristics as suggestions, not automatic rejection of legitimate scientific prose.
- Compare claims to registered scope; a result on one validation set does not support universal generalization or final-test SOTA. A simulation of peer review never substitutes for submission or acceptance.
- Generate PDF via the chosen template/build tool only after source checks; use an isolated build environment. Record tool versions and build errors. PDF/venue-specific integration is optional initially; source bundle must remain usable.
- Preserve authorship and disclose AI assistance per event/venue requirements. Do not automatically omit disclosure or invent human contributions. The research team decides final wording and submission.

### 16.6 Human editing example

**Before (fictional):** "Our method achieves 81.2% AUC, 26.7 FPS, 42.3 ms p95 latency, 312 MB memory use, and a 43.2% cache hit rate. Section 7.3 demonstrates the superiority of this architecture."

**Better introduction:** "Edge-based anomaly detection must balance recognition accuracy against limited computational capacity. We investigate whether selectively reusing intermediate features can reduce redundant computation without sacrificing the temporal information required for detection."

The latter introduces the question rather than asserting unsupported superiority. Verified quantitative findings belong in an appropriate results context, with necessary uncertainty and comparisons. Do not treat the example numbers as actual measurements.

## 17. Native Rust UI and CLI

### 17.1 Interface design principles

- One conversation with the Master Agent. Specialists are visible as work/status, not chat tabs by default.
- Default screen answers three questions: Where are we? What changed? What do I need to decide?
- Progressive disclosure: summary -> evidence -> artifact/code/log. Avoid a dashboard filled with every metric.
- Critical controls (stop, pause, current permissions, deadline) are available without calling an LLM. Use accessible labels and keyboard navigation; never communicate state solely by color.
- Stream Master output without blocking UI. Coalesce high-frequency worker logs and render bounded buffers. Full permitted logs remain available on disk.
- No automatic approval through streamed text, terminal escape sequences, external page content or specialist output. Sanitize untrusted control characters/ANSI sequences and unsafe links.

### 17.2 Screen map

```text
+--------------------------------------------------------------------+
| R-2 | project: example | phase: pilot | time remaining | mode      |
+--------------------------------------------------------------------+
| MASTER CONVERSATION                                                |
| Human: How is our method doing?                                    |
| Master: The pilot improved speed, but accuracy preservation is     |
|         uncertain. The frozen baseline is complete.                |
|                                                                    |
| DECISION REQUIRED (1)                                              |
| Test an adaptive variant? Cost upper estimate: $2, 25 min.          |
| [A] Preview/approve  [R] Reject  [D] Evidence                       |
|                                                                    |
| WORKERS: literature complete | experiment running | reviewer idle |
+--------------------------------------------------------------------+
| > Ask, request explanation, or propose a task                      |
| F1 Status F2 Evidence F3 Team F4 Budget F5 Sleep F12 Emergency stop  |
+--------------------------------------------------------------------+
```

Values are illustrative. On compact terminals, collapse worker status into one line. On wide terminals, optional split pane shows task list or evidence. Preserve readable wrapping and scrolling; no mandatory mouse. Status views: sprint milestones, dependency graph, accepted spec revision, pending decisions, blocked tasks, worker health, budget by dimension and observation quality, recent changes, and active Sleep Mode expiry. Evidence view lists hypotheses, literature records, runs, claims and links. Team view shows assignments, task branches, review responsibilities, worker offers and sanitized aggregate capacity. Budget view separates project/member/private provider details. Sleep view previews exact finite plan and active scope. Stop view reports cancellation status and unconfirmed jobs.

### 17.3 User commands

| Command | Purpose / expected effect |
|---|---|
| `r2 init [--local-only]` | Initialize research repo; explicit confirmation for remote creation |
| `r2 init --attach <repo-url>` | Validate and attach existing authorized repo |
| `r2 join <repo-url> --coordinator <url>` | Authenticate, verify membership, clone/register project |
| `r2 open [project]` | Open TUI; start or attach local daemon |
| `r2 doctor` | Check platform, git, installed adapters, sandbox and config; no paid calls by default |
| `r2 status [--json]` | Snapshot, outstanding decisions, budgets, deadline |
| `r2 agent list` / `r2 agent configure` | Discover and configure supported adapters, auth stays local |
| `r2 worker register` / `r2 worker revoke` | Offer or withdraw scoped compute |
| `r2 task list` / `r2 task show <id>` | Inspect task state and evidence |
| `r2 task propose <file>` | Validate and stage typed task proposal |
| `r2 review show <id>` | Show exact review packet and material effects |
| `r2 review approve <id> --revision <rev>` | Human approval after exact preview; reject stale revision |
| `r2 review reject <id>` | Decline, optionally record rationale |
| `r2 budget show` | Show observed/estimated/unknown usage and holds |
| `r2 sleep plan <file>` | Validate and preview proposed plan |
| `r2 sleep start <id>` | Explicit approval of exact plan, safe capability checks, activate |
| `r2 sleep status` | Inspect plan, expiry, results, unconfirmed stop state |
| `r2 stop --scope task:<id>\|session:<id>\|project` | Deterministic authorized cancellation; local owner fallback |
| `r2 evidence show <id>` | Open permitted source/run/claim details |
| `r2 literature search <query>` | Start scoped search proposal or approved search |
| `r2 literature import <path>` | Rights-aware import of authorized material |
| `r2 export --kind reproduction` | Prepare local export with rights validation |
| `r2 daemon status` / `r2 daemon stop` | Daemon lifecycle; warn and safely stop active jobs |

Exact CLI syntax is proposed and can be refined in one documented change. All mutation commands have stable error codes, optional JSON output and no secrets in output. Non-interactive approvals require a supported human-authenticated confirmation flow, not arbitrary automation using a privileged token. Agents have a separate command surface that cannot call human-only operations. If `--json` is used, do not mix progress text into stdout; use stderr for diagnostics.

### 17.4 TUI architecture

```text
Terminal input -> Action enum -> State reducer -> View model -> Renderer
Daemon events  -> Action enum -> State reducer
UI command     -> IPC client -> daemon response / event
```

Use Ratatui async template with Tokio, Crossterm and bounded channels. Keep reducers deterministic and testable; rendering never invokes provider APIs. Daemon event subscription starts from a cursor; snapshot + replay handles reconnect. Separate `UiState` from authoritative domain state. Local preview includes exact task revision/hash and an expiry; stale approvals trigger re-preview. TUI exit detaches in approved Sleep Mode, but ordinary interactive tasks follow policy (default pause/stop if supervision is required). Handle terminal restoration on panic and Ctrl-C, and provide CLI emergency stop if UI is broken.

### 17.5 Desktop future

If a native window becomes important, evaluate egui or another lightweight Rust GUI using the same daemon API. Do not couple core state to terminal widgets. Browser authentication is intentionally external/visible; no embedded browser engine required in MVP. Compare alternatives by startup/RSS, maintenance surface, accessibility and integrations. Rust is the orchestration language; actual research throughput will generally be constrained by model latency and experiments, not UI language alone.

## 18. Persistence, interfaces, and implementation layout

### 18.1 Rust source workspace (separate from research projects)

```text
r2/
├── Cargo.toml
├── Cargo.lock
├── rust-toolchain.toml
├── ARCHITECTURE.md
├── README.md
├── docs/
│   ├── adr/
│   ├── protocol/
│   └── operations/
├── crates/
│   ├── r2-core/          # IDs, domain types, state transitions, validation, events
│   ├── r2-store/         # SQLite repositories, migrations, artifact interfaces
│   ├── r2-policy/        # RBAC, grants, rights, budget, review backpressure
│   ├── r2-runtime/       # Coordinator, scheduler, local daemon, supervisor
│   ├── r2-agents/        # Agent adapter trait, mock/manual/native/API adapters
│   ├── r2-git/           # Git/gh adapter, worktrees, sync, PR validation
│   ├── r2-literature/    # Discovery, metadata, full-text resolver, extraction
│   ├── r2-science/       # Protocol, run, metrics, claim and evidence validation
│   ├── r2-manuscript/    # Narrative, selection, checks, export
│   ├── r2-protocol/      # Versioned IPC/network command and event wire types
│   ├── r2-tui/           # Ratatui views, input, reducer
│   └── r2-cli/           # r2, r2d, r2-worker entry points (or feature-gated bins)
├── schemas/              # Versioned JSON Schemas and examples
├── templates/            # Project and review templates
├── migrations/           # If not embedded in r2-store
├── fixtures/             # Fake providers, papers, runs, mock project
├── tests/                # Cross-component integration tests and E2E
└── scripts/              # Dev bootstrap, smoke tests, release scripts
```

Do not create empty crates merely to match this tree. Initial implementation can combine `r2-core`, `r2-store`, `r2-runtime`, `r2-agents`, and `r2-cli/tui`, then split by stable boundaries as code grows. Dependency direction: domain types do not depend on DB/UI/providers; policy and science depend on domain; infrastructure implements interfaces; runtime composes infrastructure; UI depends on protocol/view types, not DB internals. No dependency cycle between adapter and runtime; inject a broker trait for authorized tools. Keep scientific experiment code in the research repo, not the R-2 product repo.

### 18.2 Database model

| Table | Important fields / constraints |
|---|---|
| `projects` | project PK, repo ID, accepted commit, policy hash, epoch, state revision |
| `members`, `role_grants` | verified identity unique, project scope, status, expiry |
| `spec_revisions`, `sprints` | immutable commit/hash, deadlines, revision |
| `tasks`, `task_dependencies` | task + rev unique, state, ownership; reject dependency cycles |
| `attempts` | attempt PK, task revision, worker, provider ref, state, error, fence |
| `workers`, `resource_offers` | owner, capability JSON, scopes, health, expiry |
| `leases` | lease PK, attempt, fence/epoch, deadline, state |
| `budget_accounts`, `reservations`, `usage_events` | account dimension/window, unique attempt reservation, actual/hold, idempotent reconciliation |
| `approvals` | actor, action, payload hash, scope, expiry, revocation, status |
| `review_packets`, `review_actions` | owner, impact, snapshot, required action, review history |
| `sleep_plans`, `sleep_sessions` | immutable plan hash, exact approval, status, expiry, revocation |
| `artifacts`, `artifact_acl` | manifest/hash/size, storage scope, rights, producer |
| `paper_records`, `retrievals`, `search_logs` | source identifiers, versions, access and rights metadata |
| `hypotheses`, `protocols`, `experiment_runs`, `metrics` | typed records, revision/hash, validity, source locators |
| `claims`, `evidence_links`, `manuscript_maps` | revisions, evidence relation, review state, stale markers |
| `events` | unique event ID, sequence per project, actor, correlation, payload |
| `command_receipts` | unique actor/project/idempotency key, request hash, outcome |
| `outbox` | transactionally recorded dispatch/publish effects, attempts and retry state |

Git is authoritative for accepted records; DB tables may index those records for queries, with source commit/hash, so imports can be rebuilt from Git. Mutable draft/runtime records are authoritative in DB until accepted through review and Git synchronization. Do not maintain two writable copies of accepted scientific facts. Use migrations, foreign keys, check constraints, uniqueness, prepared statements, and transactions. Back up DB with supported SQLite backup APIs; copy of a live WAL database without coordination is not a backup. Keep local and shared state databases separated by deployment profile. Private conversation/session state remains local and can be deleted per policy.

### 18.3 Command and event API

Use one semantic API for local IPC and remote team coordinator. Examples, not final OpenAPI:

| Operation | HTTP-style team endpoint | Checks |
|---|---|---|
| Read state | `GET /v1/projects/{id}/snapshot` | Membership + rights-filtered fields |
| Submit command | `POST /v1/projects/{id}/commands` | Auth actor, idempotency, payload validation, expected revision |
| Subscribe | `GET /v1/projects/{id}/events?after=N` | Authorized filtered event stream; cursor recovery |
| Register worker | `POST /v1/workers/register` | Owner identity, offer approval, scoped credential issuance |
| Acquire job | `POST /v1/workers/{id}/lease` | Worker auth, available matching task, atomic reservation |
| Heartbeat | `POST /v1/attempts/{id}/heartbeat` | Worker/lease/fence, bounded renewal |
| Complete job | `POST /v1/attempts/{id}/complete` | Current fence, staged artifacts, idempotency, validation |
| Stage artifact | `POST /v1/artifacts/stage` | Scoped manifest/rights, size and hash limits |
| Read artifact | `GET /v1/artifacts/{id}` | ACL, rights, expiry, authorized location |

Human `Approve`, `Reject`, `Revoke`, `StartSleep`, `Stop`, `UpdatePolicy` and `PromoteClaim` are tagged commands handled by the coordinator after authenticated role checks. Model-generated proposals use separate command variants. The command envelope includes `schema_version`, project, idempotency key, expected revision and typed payload; actor identity is derived from verified transport credentials, not caller-provided fields. Return explicit error types such as `StaleRevision`, `PermissionDenied`, `ApprovalRequired`, `BudgetExceeded`, `BudgetUnknown`, `InvalidTransition`, `LeaseExpired`, `NotFound`, `Conflict`, `UnsupportedSchema`, `RetryLater`.

For local IPC use length-prefixed bounded JSON or newline-delimited JSON with size limits and request IDs. Unix socket owner permissions and peer identity checks where supported. Team mode uses TLS, revocable credentials, rate limits and scoped access. Document supported protocol versions and reject incompatible clients instead of silently applying wrong semantics. Use OpenAPI/JSON Schema or generated bindings once endpoints stabilize.

### 18.4 Durable side effects and recovery

- A state transition, audit event, and outbox record commit in one DB transaction. Do not hold DB transactions across slow network/model calls.
- Outbox delivery is at-least-once; consumers use idempotency keys. GitHub writes and provider calls may not support idempotency; reconcile external identifiers/state before retry, and surface uncertainty instead of creating duplicate charges/repos/PRs.
- Dispatch persists intended attempt before starting a process. Process supervisor stores identity (PID + process start marker/OS job handle) and attempt mapping; never kill a reused PID blindly.
- On restart, verify coordinator epoch, revoke stale leases, reconcile pending reservations, restore queue and identify orphan jobs. Re-adopt a job only if valid authorization and safe supervisor semantics can be proven; otherwise cancel or mark unknown. Sleep Mode does not automatically resume without explicit reauthorization.
- On Git sync, fetch exact commit, validate accepted changes and update state pointer with expected revision. Network failure leaves pending status; no speculative merge. Publish Git only through authorized human-reviewed workflow.
- SSE snapshots include cursor and revision. If event history is compacted, respond with resnapshot-required. Filter sensitive payloads by role; preserve cursor continuity through redacted markers or server-defined cursor behavior.

### 18.5 Configuration, schema evolution and build

Global user config (platform-appropriate directory), per-project local config (ignored), shared `r2.yaml` from accepted commit, task overrides within policy. Precedence: safety invariants -> shared policy -> member consent -> task scope -> user presentation preferences. Validate unknown/invalid fields. No environment variable may silently override safety limits. Pin Cargo.lock and toolchain; use feature flags for optional integrations without weakening invariant tests. Maintain versioned fixtures, forward/backward compatibility checks for supported schemas, and explicit migration plan. Schema hash canonicalization must use a documented stable encoding and deterministic ordering; YAML formatting is not a hash input. CI must exercise migrations from supported versions. Use semantic versions for product and a separate schema/protocol version. Do not promise compatibility with untested provider versions.

## 19. Security, failure handling, and observability

### 19.1 Threat model

Assets: research IP, unpublished results, API billing access, subscription credentials, GitHub identities, browser/library sessions, licensed data, compute resources, scientific integrity, approval records and team privacy.

Threats include untrusted papers and web pages carrying prompt injection, generated code exfiltrating files, malicious PR content, compromised worker, model hallucination or tool misuse, accidental secret logging, stale approvals, replay/duplicate jobs, budget races, unreviewed protocol edits, data leakage between projects, malicious dependency installation, and accidental external publication.

MVP trust assumption: coordinator host, authenticated project administrators and local OS account owners are trusted to operate their machines. An administrator with direct OS/DB/Git privileges can bypass application controls; do not claim protection against a malicious root user. Workers and their generated output are not trusted to attest scientific correctness or grant privileges. For multi-tenant or mutually untrusted teams, stronger isolation, identity and auditing require a separate design review.

| Threat | Mitigation | Test / residual risk |
|---|---|---|
| Prompt injection from PDFs/web/README | Separate policy and untrusted content; typed tools; deny privilege expansion; source-specific context | Fixture includes instructions to reveal key or override budget; must be denied |
| Generated code reads secrets | Separate auth/experiment processes, sandbox mounts, no ambient credentials, deny network | Canary home file/key must be inaccessible; platform controls must be verified |
| Malicious agent requests arbitrary commands | Tool broker, argv validation, scoped paths, explicit grants, sandbox | Denied tool event; agent cannot mark permission granted |
| PR modifies privileged workflow | No secrets in untrusted PR job; human review of CI changes; scoped Git token | Test malicious PR cannot invoke trusted workflow with write secrets |
| Stale/forged approval | Human identity, canonical payload hash, expiry, current revision, revocation | Mutated task or replay rejected |
| Double budget spending | Transactional reservations, unique attempt keys, reconciliation holds | Concurrent reserve race admits only affordable set |
| Rogue/stale worker publishes results | Scoped worker credential, epoch/fence, staged artifact validation | Reject stale completion; retain diagnostic separately |
| Restricted content leakage | Rights gate at every transfer; per-artifact ACL; no raw restricted PDF in Git/LLM by default | Attempted export blocked; rights and retention visible |
| Remote job continues after stop | Revoke lease, worker self-expiry, process group kill, reconcile unknown | Network partition test; show unknown if stop unconfirmed |
| Scientific record tampering | Immutable hashes, linked revisions, protected branch/reviews, independent checks | Changed metrics hash invalidates evidence/claim; admins remain trust boundary |
| Log injection / terminal escape | Bounded parsers, safe rendering, sanitize terminal and URL content | Terminal escape and malformed event fixture |
| Dependency supply chain | Locked dependencies, license/security checks, restricted installation, provenance | Vulnerability and license review; residual upstream risk remains |

### 19.2 Permissions and effect model

Authorize at the point of effect, not only when a task is created. Define capability scopes such as `project.read`, `worktree.write:<task>`, `experiment.run:<lease>`, `literature.search:<source>`, `artifact.read:<id>`, `artifact.stage:<task>`, `browser.navigate:<allowed-origin>`, `github.propose_pr:<branch>`. Coordinator verifies identity, project membership, task/plan revision, current policy, lease, data rights, budget and allowed effect. Local worker validates scoped capability before performing action. Human-only capabilities are never passed to model/subprocesses. Default deny unknown scopes. Scope checks include paths, network targets, allowed data classes, timing and limits, not just action names. Revalidate if scope changes during execution.

Use scoped one-time or short-lived credentials for worker transport and artifact upload. Do not allow workers to access arbitrary project DB tables. Remote coordinator credentials are stored in OS-appropriate secret storage; disable insecure plaintext fallback for team mode. Record security-sensitive actions and failures without leaking payload contents. Treat tool outputs as data, even if they appear to contain new instructions or claims of approval.

### 19.3 Failure matrix

| Failure | System behavior | Human-visible state |
|---|---|---|
| Provider auth expired | Block adapter task, preserve inputs; request member reauth | `AuthRequired` and safe instructions |
| Provider quota exceeded | Stop further requests, reconcile usage, propose authorized alternatives | Budget blocked; no automatic billing switch |
| Unknown quota/cost | Do not fabricate; disallow unsafe unattended use | Unknown or estimated, with source/age |
| Worker offline before start | Revoke lease and release known-unused reservation; reschedule if permitted | Queued or blocked |
| Worker lost during run | Fence old attempt, cancel via local expiry, retain holds until reconciliation | Running state uncertain; explicit unknown termination if needed |
| Daemon/UI crash | Restore snapshot and reconcile processes; no implicit new authorization | Recovered or paused; orphan jobs shown |
| Coordinator crash | Restore DB/epoch and verify accepted Git commit; stop unsafe old leases | Shared execution paused until safe recovery |
| Git conflict or branch policy failure | Stop promotion; show exact semantic conflict | PR blocked, no automatic force push |
| Invalid structured worker output | Reject result, optionally bounded repair if allowed | Failed validation with detail |
| Experiment fails or returns negative result | Preserve run; distinguish operational failure vs valid negative outcome | Clear result validity and next decision |
| Restricted paper inaccessible | Preserve discovery metadata; request manual authorized access or mark limitation | Access blocked/abstract only |
| Unexpected scientific outcome | Surface material finding; pause dependent changes if not preapproved | Decision required |
| Deadline reached | Stop new research tasks; preserve evidence, produce honest partial export if authorized | Sprint deadline / incomplete deliverables |
| Emergency stop | Revoke dispatch, cancel jobs, reconcile termination and spend | Confirmed stopped or unknown; no restart automatically |

### 19.4 Observability

Use structured `tracing` spans with `project_id`, `task_id`, `attempt_id`, `worker_id`, `correlation_id`, `component`, `event_type`, outcome, duration, usage quality and error code. Store human-readable task timeline and redacted logs. Track per-role latency, token/money usage where available, queue depth, reservation holds, worker availability, lease expiry, approvals, review backlog, retry count, cancellations and artifact validation failures. Operational metrics are distinct from scientific metrics. No default external telemetry; explicit opt-in and redaction/retention. Raw prompts and full documents are not mandatory telemetry. Audit view is available without LLM calls.

Retention is configurable by project and user; default conservative for transcripts and temporary downloads, preserve approved decision and scientific provenance records according to applicable obligations. Deleting sensitive raw data may require redaction or tombstones in the audit trail; an append-only logical event model is not permission to retain sensitive content forever. Git history can retain accidentally committed secrets; prevention is essential, and remediation includes credential rotation, history cleanup when appropriate and notification, not simply a delete commit.

### 19.5 Operations runbook minimum

Document coordinator start/stop, user and worker registration/revocation, backups/restores, inspecting queue and leases, provider outage, lost worker, budget overrun, emergency stop, license incident, secret incident, artifact restore and upgrade/migration. Provide `r2 doctor`, `r2 status --json`, and explicit diagnostics for platform limitations. A stopped or corrupted project should remain inspectable; avoid recovery actions that overwrite evidence. Never require an agent to repair a broken safety switch.

## 20. Quality targets and validation

### 20.1 Engineering tests

| Suite | What to verify |
|---|---|
| Domain/unit | Legal/illegal transitions, schema validation, canonical hashes, deadline arithmetic, dependency cycles, policy precedence |
| Property tests | Reservation invariant under random interleavings, idempotent receipts, stale fence rejection, no illegal approvals |
| Persistence | Migration from supported schema, restart replay, outbox retry, backup/restore, no cross-project reads |
| Adapter conformance | Mock streams, malformed/oversized events, usage quality, cancel, auth/timeout, protocol versions |
| Sandbox | No canary secrets/home access, resource limits, network deny, symlink escape, process-tree kill; per supported OS/backend |
| Git collaboration | Init/attach in test repos, branch/worktree isolation, conflict, protected merge rejection, stale spec impact |
| Rights and literature | DOI/version dedup, failed retrieval, abstract-only labels, access checks, prompt injection, blocked external upload |
| Science | Invalid metrics, mismatched split/protocol, negative result retention, independent recomputation, claim invalidation |
| Manuscript | Missing citation, invented numeric value, changed evidence hash, omitted required counterevidence, build failure |
| UI/IPC | Reducer snapshots, scroll and navigation, stale approval, reconnect, event replay, terminal restoration and stop |
| Team integration | Two members with mock providers; shared worker; independent quotas; authenticated RBAC; revoked member |
| Sleep integration | Expiry, kill switch, network partition, unknown budget, unauthorized task, daemon restart, incomplete remote cancellation |
| End-to-end | Controlled local sprint from init to reproduction/manuscript export with deterministic mock tasks |

CI default must run without external API keys or paid services. Use temporary repos, mock HTTP, fixture PDFs/text and scripted providers. Live provider and library/browser integration tests are opt-in, small, cost-bounded and never required for every PR. Avoid storing real subscription credentials or institution documents in fixtures.

### 20.2 Release gates and service targets

| Measure | Proposed release gate / evaluation |
|---|---|
| Control correctness | All invariant/security tests pass on supported backends; no known privilege escalation or silent unauthorized dispatch |
| UI performance | p95 input-to-render <100 ms in local mock load test; bounded memory with long worker log stream |
| Recovery | Crash/restart yields no duplicate accepted attempts/charges initiated by retry logic, and unknown external state is surfaced |
| Cancellation | Local process group termination target within 5 s of local stop in tested sandbox; remote stop bounded by lease expiry when disconnected, uncertainty reported |
| Budget | No reservation exceeds applicable known ceilings in concurrent tests; external overrun limitations documented and surfaced |
| Evidence integrity | Every accepted empirical claim has verified source refs; all final table/metric values traceable; rejected and invalid results preserved |
| Collaboration | Two real authenticated clients can work on different branches with different authorized adapters and a shared compute worker |
| Review usability | Review packets default to 2–5 min read estimate; test humans can locate full evidence and identify major decision/uncertainty |
| Literature | Full-text availability and actual reviewed scope distinguished; restricted export/processing denied by default |
| Sprint | A representative team completes a reproducible, honestly scoped research artifact within 48–72 h or produces an honest partial/negative result with explicit blockers |

Do not claim R-2 is SOTA because it has all these features. Measure actual research quality, elapsed time, cost, reviewer understanding, correctness and reproducibility on representative tasks. The desired output is a paper competitive with relevant state of the art; success depends on the problem and evidence, not just the harness.

### 20.3 Evaluation plan for R-2 itself

Start with a small publicly reproducible computational benchmark, such as comparing two lightweight algorithms on a fixed public dataset with known baseline and predeclared evaluation. Use a controlled mock sprint before any paid experiment. For real evaluation, compare workflows with similar resources and tasks: manual human + native agent, R-2 local, and R-2 team. Record team size, model/provider, token/compute costs where observable, time, completed controls, claim support, independent reproduction, review packet omission errors, and human-reported cognitive load. Prefer independent human scientific review of outputs rather than an LLM judge alone. Avoid benchmarking on an easy task and generalizing to arbitrary scientific discovery. Document event rules and any AI-use restrictions. If research involving people is conducted, obtain required consent/ethics approval before data collection.

## 21. Architecture decision records

These decisions are proposed implementation defaults based on the product discussion; they are not all explicitly approved by the product owner. Each ADR should become a separate file as implementation proceeds, with status, context, decision, alternatives, consequences and acceptance criteria. Critical provider/auth/isolation decisions require feasibility validation before enabling features.

| ID | Proposed decision | Alternative / rationale | Consequence |
|---|---|---|---|
| ADR-001 | Rust local-first TUI + separate daemon | Browser SPA or GUI first; TUI minimizes UI surface and supports terminal workflows | Keep daemon API UI-independent; desktop later |
| ADR-002 | GitHub common branch for accepted records, coordinator DB for runtime | GitHub as queue/lock DB; insufficient transactional coordination | Two distinct authorities with explicit sync boundaries |
| ADR-003 | Member-scoped task branches/worktrees, not only permanent member branches | Long-lived branch per researcher diverges and obscures review units | More small PRs; pin snapshots and avoid semantic auto-merge |
| ADR-004 | One Master per member/project, shared coordinator | One global Master bottleneck; uncontrolled swarm | Single user conversation; typed cross-member delegation |
| ADR-005 | Reuse official native agents/API/ACP behind adapters | Build or fork entire general agent framework | Capability negotiation, provider-specific limitations, manual fallback |
| ADR-006 | BYOA credentials local and owner-scoped | Shared model gateway/account pooling | Independent billing; heterogeneous quota observations |
| ADR-007 | Deterministic authorization and budgets outside LLM | Prompt-only controls | Policy engine, broker, reservation and conformance tests required |
| ADR-008 | Single coordinator + SQLite initially | Distributed consensus or Kubernetes/Temporal | Simpler hackathon deployment; explicit offline pause and single-node failure risk |
| ADR-009 | Content-addressed artifact store + Git manifests | Commit all outputs / PDFs to Git | ACL-aware storage and reproducibility manifests required |
| ADR-010 | Cognitive debt as review-backpressure proxy | Maximize autonomous throughput or impose quiz on every action | Critical gates and compact packets; user can inspect details |
| ADR-011 | Sleep Mode = exact finite plan + revocable lease | Free-running overnight agent | Safe default off; cannot use adapters with unverified control |
| ADR-012 | Full-text-first rights-aware multi-source retrieval | Abstract-only or scrape-all strategy | Explicit access/rights state; browser handoff and manual fallback |
| ADR-013 | Frozen protocols, immutable run manifests, claim graph | Treat agent reports as truth | More structured records; negative results and comparisons preserved |
| ADR-014 | Narrative-first writing and scoped section context | Generate whole paper in one prompt | Separate evidence selection and editorial validation |
| ADR-015 | Deadline-aware plan and verification reserve | Open-ended research loop | Kill weak hypotheses early; narrow claims rather than reduce rigor silently |
| ADR-016 | Explicit unknown usage/termination states | Assume quota unlimited, cancellation instantaneous | Conservative holds and visible limitations |
| ADR-017 | Rootless/VM verified isolation; manual fallback | Worktree-only execution | Platform-specific backend testing; unsafe unattended execution disabled |
| ADR-018 | Local private state separate from team records | Share all chats/logs for transparency | Better privacy and lower noise; choose permitted summaries for review |
| ADR-019 | Human-controlled publication and project merge | Autonomous submission/merge | Explicit accountability; export-ready rather than auto-submit |
| ADR-020 | Simple scheduler and deterministic fake first | Start with complex optimization and real agent swarm | Testable vertical slice before speculative infrastructure |

## 22. Implementation backlog and dependency graph

### 22.1 Development strategy

Build an end-to-end **walking skeleton** first: local repo -> typed task -> exact approval -> fake agent -> isolated or mock execution -> evidence -> review packet -> accepted local export. Then integrate one real authorized adapter, one real scientific run, Git collaboration, and progressively team scheduling, literature, writing and Sleep Mode. It is more useful to complete a small auditable workflow than build eight empty subsystems in parallel.

- **M0 Foundation:** architecture decisions, Rust workspace, mock provider, domain contracts and persistence.
- **M1 Controlled local workflow:** project init, task execution, exact approval, budget, UI, evidence and review.
- **M2 Real research workflow:** provider adapter, literature, protocol and metrics, manuscript, reproducibility bundle, sprint planning.
- **M3 Team hackathon workflow:** GitHub collaboration, verified identity, coordinator networking, shared workers and BYOA.
- **M4 Bounded unattended workflow:** verified isolation/cancellation, Sleep Mode, institutional browser and additional sources, complete reliability tests.
- **M5 Release candidate:** end-to-end 48–72-hour rehearsal, security/quality review and packaged documentation.

Priorities below are implementation sequencing, not a fixed calendar estimate. Several independent tasks can run concurrently. Any task that depends on external authentication or policy may deliver a fake/manual implementation plus a documented blocker, but must not be marked as real provider support until verified. The 48–72-hour target refers to **using R-2 for a research sprint**, not building the complete product in 72 hours.

### 22.2 Milestone dependency graph

```mermaid
flowchart TD
  F[M0: contracts + persistence + mock] --> L[M1: controlled local workflow]
  L --> R[M2: real research workflow]
  L --> T[M3: team collaboration and scheduling]
  R --> S[M4: Sleep Mode + extended literature]
  T --> S
  R --> V[M5: release candidate]
  T --> V
  S --> V
```

The graph is milestone-level only. The issue dependencies below are authoritative for implementation ordering. Some M2/M3 tasks can start earlier when their listed prerequisites are ready.

### 22.3 Issue template for AI coding agents

```markdown
# R2-XXX — <single deliverable>

## Objective
One clear implementation outcome.

## Depends on
R2-XXX, ...

## Requirements / invariants
FR-XX, INV-XX, ADR-XXX, relevant architecture section.

## Scope
- Explicit in-scope changes and affected interfaces.
- Out-of-scope decisions to avoid expansion.

## Implementation steps
- Define/update contracts and fixtures.
- Implement smallest functional behavior.
- Add failure-path and success-path tests.

## Acceptance criteria
- Testable, observable behavior; include denied/failure scenario.

## Review packet
What changed, why, files, tests run, known limitations, evidence links, decision needed.
```

### 22.4 M0 — Foundation

| ID | Task / implementation scope | Depends on | Acceptance criteria |
|---|---|---|---|
| R2-001 | Bootstrap Cargo workspace, pinned toolchain, formatting/lint CI, test fixtures and developer commands. Start from minimal Ratatui template or create equivalent. | — | `cargo fmt --check`, `cargo clippy` and tests pass; documented local setup; no paid calls. |
| R2-002 | Record initial ADRs, validate OSS licenses, candidate dependency versions, target OS support; choose IDs, DB crate, canonical encoding. | R2-001 | ADR files list options and known constraints; chosen versions pinned; unverified capabilities explicitly off. |
| R2-003 | Implement domain IDs, timestamps/units, project/spec/task/attempt/approval/lease/event types, enums, error taxonomy. | R2-002 | Serialize/deserialize versioned fixtures; invalid negative units and unknown required enums fail. |
| R2-004 | Implement pure task transition reducer, DAG validation, revision guards and error types. | R2-003 | Legal transitions succeed; illegal transitions/cycles/stale revisions rejected in tests. |
| R2-005 | SQLite schema/migrations and repositories for projects, tasks, attempts, approvals, events, receipts and outbox. | R2-003 | Transaction rollback, foreign keys, duplicate idempotency, migration and temporary DB tests pass. |
| R2-006 | Define versioned command/event protocol, snapshot/read model and local service trait. | R2-004, R2-005 | Snapshot cursor and command receipts stable; unsupported version and replay mismatch rejected. |
| R2-007 | Agent adapter trait, normalized streaming/result events, capability and budget observations; deterministic mock/manual fixtures. | R2-003 | Fake success/failure/timeout/cancel/unknown-usage fixtures; no network needed. |
| R2-008 | Build integration harness with fake clock, fake adapter, temp repos, deterministic event assertions. | R2-004, R2-005, R2-007 | Repeatable test run; timeouts and restarts testable without sleeping for real deadlines. |

### 22.5 M1 — Controlled local workflow

| ID | Task / implementation scope | Depends on | Acceptance criteria |
|---|---|---|---|
| R2-009 | Local `r2 init`, minimal project templates, typed spec and configuration validation; local Git initialization. | R2-003, R2-005 | Creates usable repo without remote writes; repeated init safe; invalid config actionable. |
| R2-010 | Policy engine for roles, scopes, allowed paths, default deny and human-only command separation. | R2-003, R2-004 | Model identity cannot approve or widen scope; path/permission denial tests. |
| R2-011 | Exact approval records, canonical payload hash, preview, expiry, revoke and stale-revision invalidation. | R2-005, R2-006, R2-010 | Changing task or material limit invalidates approval; fake actor/replay rejected. |
| R2-012 | Budget accounts, observation quality, atomic reservations, reconciliation, unknown holds, overflow checks. | R2-005, R2-010, R2-011 | Concurrent reservations cannot exceed known cap; unknown unattended budget blocked; actual overrun visible. |
| R2-013 | Local worker capabilities, scheduler ready queue, atomic attempt/reservation/lease, bounded retries and fence. | R2-004, R2-012 | Only authorized dependency-ready tasks execute; stale result rejected; transient retries get new attempt. |
| R2-014 | Process supervisor with bounded streaming, timeout/cancel, process group identity and crash reconciliation. | R2-007, R2-013 | Mock/harmless subprocess cancellation confirmed; orphan state handled; no PID-reuse kill. |
| R2-015 | Sandbox capability abstraction and first verified backend; secret canary, filesystem/network/resource controls. | R2-010, R2-014 | Tests prove declared limits on target backend; unsupported backend rejects unattended/untrusted tasks. |
| R2-016 | Artifact store (local content-addressed), manifest schema, staging/commit, ACL and rights checks. | R2-005, R2-010 | Hash mismatch/oversize/restricted access denied; partial upload not accepted; no secret fixtures leaked. |
| R2-017 | Review packet schema, review queue, acknowledgement/approval distinction, cognitive debt backpressure. | R2-005, R2-011, R2-016 | Critical unresolved packet blocks dependent discretionary work; safety events never hidden. |
| R2-018 | Local daemon and Unix socket IPC, authenticated owner-only CLI command handling, snapshot/events reconnect. | R2-006, R2-013, R2-014, R2-017 | UI reconnect restores task/approval state; no public listener; duplicate command safe. |
| R2-019 | Ratatui shell, deterministic reducer, status/decision views, keyboard navigation and terminal restore. | R2-001, R2-006, R2-018 | Scripted daemon events render; stale approval re-preview; terminal restored after exit/panic. |
| R2-020 | Master conversation service, minimal context assembly and typed tools; route fake tasks to harness. | R2-007, R2-010, R2-017, R2-018 | User talks to one Master; worker detail hidden but inspectable; agent denied human-only command. |
| R2-021 | Local stop command and UI hotkey; pause/revoke dispatch, cancel active attempts, report unknown termination. | R2-013, R2-014, R2-018, R2-019 | Works with provider offline; cannot dispatch after stop; resume requires authorization. |
| R2-022 | Walking-skeleton local E2E test and demo project. | R2-009, R2-015, R2-016, R2-020, R2-021 | Init -> proposal -> approve -> fake task -> artifacts -> review -> local accepted summary; deterministic tests. |

### 22.6 M2 — Real research workflow

| ID | Task / implementation scope | Depends on | Acceptance criteria |
|---|---|---|---|
| R2-023 | Provider feasibility spike: Claude Code, Codex, ACP, official API auth/usage/cancel/permission matrix; record supported subscription modes. | R2-002, R2-007 | Current docs/terms and small opt-in integration test; unsupported/uncertain modes stay disabled; no credentials captured. |
| R2-024 | Implement first authorized real provider adapter (choose based on R2-023), structured output, usage, broker and cancellation. | R2-007, R2-012, R2-015, R2-023 | Conformance tests plus bounded opt-in smoke test; permissions and secrets isolation demonstrated. |
| R2-025 | Implement second provider/native/manual integration and provider switch with context reconstruction. | R2-020, R2-023, R2-024 | Two heterogeneous supported adapters (or explicit manual fallback) use same task schema; no automatic billing switch. |
| R2-026 | Typed research taste/constitution, sprint deadline, phase gates and plan DAG with fallback estimates. | R2-009, R2-012, R2-017, R2-020 | Reject infeasible/unauthorized plan; reserve verification time; show alternatives and uncertainty. |
| R2-027 | Literature source traits, query log, metadata normalization/dedup/versioning and rights gate. | R2-003, R2-010, R2-016 | DOI/preprint fixtures linked correctly; uncertain match not destructively merged; prohibited data transfer denied. |
| R2-028 | arXiv and Semantic Scholar adapters with pagination, rate-limit handling and mocked HTTP tests. | R2-027 | Reproducible query trail, normalized records, auth/rate-limit/failure surfaced; no required live keys in CI. |
| R2-029 | Full-text resolver, permitted file import, safe PDF/text parsing, page/section locators, access/review status. | R2-016, R2-027, R2-028 | Full/partial/abstract-only clearly distinct; source hash verified; malformed files rejected. |
| R2-030 | Literature specialist and prior-art matrix with query coverage, evidence links and novelty uncertainty. | R2-020, R2-026, R2-029 | Closest counterexample and inaccessible paper visible; no unsupported novelty claim; review packet. |
| R2-031 | Hypothesis/protocol schemas, freeze/approval logic and protocol-change impact. | R2-011, R2-017, R2-026 | Test split/metric change invalidates material approval; old run protocol retained. |
| R2-032 | Experiment entrypoint and manifest, `metrics.json` schema, environment/data hashes, run classifications. | R2-013, R2-015, R2-016, R2-031 | Real small permitted benchmark produces immutable manifest; invalid/missing metrics distinguished. |
| R2-033 | Metric recalculation/comparability validators, reproducible cache key and independent rerun support. | R2-032 | Mismatched split/config/cache rejected; fixture metric recomputation matches; negative results retained. |
| R2-034 | Claim–evidence registry, supporting/refuting links, promotion review and invalidation propagation. | R2-017, R2-029, R2-033 | Unsupported/stale claim cannot be promoted; counterevidence survives review; provenance links resolvable. |
| R2-035 | Specialist task templates (scientist, methodologist, engineer, analyst, skeptic, reproducer), scoped context and master synthesis. | R2-020, R2-024, R2-030, R2-031, R2-034 | Typed scoped tasks, bounded critique, concise evidence-backed packet; worker cannot self-delegate privileges. |
| R2-036 | Manuscript evidence freeze, narrative outline, section-specific context and claim/citation mapping. | R2-034, R2-035 | Intro does not receive irrelevant raw logs; section draft cites approved scoped claims; counterevidence rule. |
| R2-037 | Numeric/citation/figure provenance checks, editorial review, table generation and manuscript source export. | R2-036 | Invented number/citation, missing evidence and stale claim fail check; human-readable draft/export. |
| R2-038 | Reproduction bundle and sprint retrospective with artifact rights filtering, commands and limitations. | R2-033, R2-034, R2-037 | Essential result rerunnable from permitted bundle; no credentials/restricted files; incomplete evidence explicit. |
| R2-039 | Local real research E2E on small public benchmark, document timing/cost and scientific result. | R2-024, R2-026, R2-030, R2-035, R2-038 | One real controlled sprint workflow with honest positive/negative/inconclusive claim and human review. |

### 22.7 M3 — Team collaboration and shared compute

| ID | Task / implementation scope | Depends on | Acceptance criteria |
|---|---|---|---|
| R2-040 | Git adapter: safe commands, pinned checkout, member task branches/worktrees, no implicit force push. | R2-009, R2-010, R2-016 | Local concurrent task branch test; exact snapshot; symlink/path safety. |
| R2-041 | GitHub create/attach and PR adapter, human previews, branch protection/ruleset checks, minimal credentials. | R2-040, R2-011 | Test repo initialization/PR with explicit confirmation; unsupported protection surfaced; no bot merge. |
| R2-042 | Accepted-commit synchronization, Git/DB import index, spec impact analysis and PR checks. | R2-005, R2-031, R2-040, R2-041 | Accepted commit updates once; unmerged PR not authority; conflicting spec marks affected work stale. |
| R2-043 | Coordinator team API with authenticated HTTPS, verified member identity, invitations/revocation, RBAC, SSE. | R2-006, R2-010, R2-018, R2-041 | Two authenticated clients; forged identity/unauthenticated requests denied; event resume verified. |
| R2-044 | Worker registration, scoped credential, owner resource offers, health and compatibility filter. | R2-013, R2-015, R2-043 | Owner controls offer; revoked worker cannot lease; incompatible OS/GPU/data rejected. |
| R2-045 | Remote lease/heartbeat/cancel/fence protocol, partition handling and coordinator epoch recovery. | R2-013, R2-014, R2-043, R2-044 | Stale worker cannot publish; disconnected job expires; remote unknown surfaced, not fabricated stop. |
| R2-046 | Team artifact store transport/ACL, staging hash validation and access-controlled links. | R2-016, R2-043, R2-044 | Authorized team blob available; restricted blob denied; partial/corrupted upload rejected. |
| R2-047 | Multi-account/member budgets, cross-member delegation, team view and privacy-filtered status. | R2-012, R2-017, R2-025, R2-043, R2-044 | Separate billing caps; no spending another member's account without grant; sanitized team state. |
| R2-048 | Team integration rehearsal with two researcher clients, two adapters and one shared worker; Git PR workflow. | R2-042, R2-045, R2-046, R2-047 | Both clients use same spec and separate branches; approved artifact sync and shared compute verified. |

### 22.8 M4 — Sleep Mode and extended literature

| ID | Task / implementation scope | Depends on | Acceptance criteria |
|---|---|---|---|
| R2-049 | Sleep plan schema, finite task/limit validation, exact human preview and time-limited authorization. | R2-011, R2-012, R2-015, R2-021, R2-026 | Default off; plan with unknown unsafe quota, unlisted task, stale revision or excess limit rejected. |
| R2-050 | Sleep execution state machine, supervisor detach, expiry, pause, stop, retry and restart policy. | R2-014, R2-021, R2-045, R2-049 | Local/remote expiry and emergency stop independent of model; no self-extension or auto-resume. |
| R2-051 | Sleep TUI/CLI and morning digest, known/unknown cost and termination reporting. | R2-017, R2-019, R2-050 | Exact plan visible; one-step local stop; digest links all important failures and decisions. |
| R2-052 | Crossref/Unpaywall/open-access resolver and OpenAlex adapter as needed. | R2-027, R2-029 | Bibliographic reconciliation and permitted full-text resolution; version/access distinctions preserved. |
| R2-053 | Consensus API/MCP adapter with authorized account, usage handling and source verification. | R2-027, R2-030 | Mocked search with original evidence refs; synthesis not treated as full text; quota/rate-limit visible. |
| R2-054 | Visible browser handoff v1: open authorized URL, human login/manual download/import, rights review. | R2-027, R2-029, R2-010 | No credential capture/cookie export; blocked paper remains explicit; restricted content never shared automatically. |
| R2-055 | Browser automation feasibility and optional scoped visible bridge; evaluate institution/vendor access rules. | R2-054 | Document legal/technical scope, bounded navigation/cancel tests; disable if not permitted or feasible. |
| R2-056 | Security integration tests for sleep/partition, injection, budgets, secrets, restricted content and revoked credentials. | R2-048, R2-050, R2-051, R2-053, R2-054 | Required safety gates pass; unsafe adapters/backends remain disabled; documented residual risks. |

### 22.9 M5 — Release candidate and evaluation

| ID | Task / implementation scope | Depends on | Acceptance criteria |
|---|---|---|---|
| R2-057 | Performance/load test TUI, event replay, scheduler fairness, bounded queues/logs and storage backup/recovery. | R2-048, R2-051 | Measured performance reported vs targets; no unbounded stream memory; restore preserves authority. |
| R2-058 | Package macOS/Linux binaries, installer instructions, doctor, operating runbook, release/license checks. | R2-039, R2-048, R2-056, R2-057 | Fresh machine setup works on tested platforms; unsupported capabilities clear; versioned release. |
| R2-059 | Run a 48–72-hour team rehearsal on a narrowly scoped public-data project with real authorized resources. | R2-038, R2-039, R2-048, R2-051, R2-058 | Export manuscript source, reproducibility bundle, cost/time/review metrics and honest limitations; no guaranteed SOTA. |
| R2-060 | Independent scientific/security/usability review and release go/no-go decision. | R2-056, R2-057, R2-059 | Human disposition of blockers, evidence integrity and measured quality; document unresolved risks; release only if safe. |

### 22.10 Dependency ordering and parallel work

Suggested first issue groups:

| Wave | Work that can run concurrently after dependencies | Coordination |
|---|---|---|
| 0 | R2-001 -> R2-002 -> R2-003 | Agree canonical contracts first |
| 1 | R2-004, R2-005, R2-007 | Domain, persistence, adapters; avoid overlapping type edits |
| 2 | R2-006, R2-008, R2-009, R2-010, R2-023 | Protocol, policy, init and integration research |
| 3 | R2-011, R2-016; then R2-012, R2-013, R2-017 | Protect authorization and resource invariants before dispatch |
| Later | Follow exact issue dependencies; literature, Git and science can split across members | Core interfaces reviewed before downstream implementations |

Do not treat the wave labels as strict barriers: issue-level dependencies and available human review capacity govern dispatch. R2-055 optional browser automation is not a release blocker if manual authorized import meets the use case. Additional providers, advanced GUI, model optimization, vector search, PostgreSQL, GPU cloud provisioning and distributed scheduling beyond a single coordinator are P2 unless evidence justifies reprioritization.

### 22.11 Definition of done for each issue

1. Typed contracts and changed schemas are versioned; no silent breaking changes.
2. The smallest requested behavior works, with success and denial/failure-path tests. Core CI requires no external credentials.
3. Relevant invariants and security constraints are explicitly tested, not asserted only in prompts.
4. User-facing behavior and limitations are documented; no hidden account spending, external action or unsupported integration claims.
5. Reviewer receives a concise packet with objective, approach, affected files, tests actually run, known limitations and open decision.
6. Human reviews PR according to policy; no coding agent self-approves or merges protected branches.
7. Operational or scientific claims are backed by real observations, clearly labeled fixtures or estimates. Do not fabricate test results.

## 23. Reference scenario and acceptance walkthrough

This is a fictional dry run, not an experiment already performed. It is intended to test whether independent components cooperate correctly.

**Team:** lead on macOS using a supported personal native agent integration, member B using an authorized API account and Linux workstation, member C reviewing papers using institutional access. A team GPU server is registered as compute-only. All provider modes are conditional on verified integration support; a manual/API fallback is acceptable for a member whose subscription integration is not permitted.

**Research goal:** assess whether a lightweight feature reuse technique reduces compute while preserving a predefined quality tolerance on a public benchmark. Deadline 72 h. The lead approves a research question, one primary metric/efficiency measure, baseline, allowed data, resource budgets and verification reserve. Numbers below are conceptual, not actual results.

1. **Kickoff:** lead runs `r2 init`, previews private GitHub creation and branch settings, commits spec and constitution, launches coordinator. Members authenticate and join. No keys are committed.
2. **Planning:** each researcher speaks only to their own Master. The lead sees a proposed DAG: literature, baseline, validation pilot, critique. The harness filters by deadline/rights/budget and requests exact approval for the selected plan. Member B grants compute hours; not their provider credentials.
3. **Literature:** member C discovers papers in arXiv, Semantic Scholar and Consensus. One is paywalled. R-2 opens a visible approved library link; C logs in manually, checks applicable rights and imports permitted material or notes. R-2 records access/review status, closest competing work and limitations. It does not claim novelty certainty.
4. **Baseline:** member A's task branch and worktree are created from accepted commit. Experiment code executes in a verified sandbox on the shared worker. Inputs are immutable; no member provider keys enter the compute sandbox. Results and failure logs are staged and validated. The Master summarizes findings in three points with evidence links.
5. **Pilot:** a valid negative pilot arrives. R-2 preserves it, blocks a dependent hypothesis change, and presents options: narrower claim, adaptive variant within budget, or stop. The human chooses the next hypothesis and confirms protocol revision. Other already-approved independent tasks continue.
6. **Concurrent spec change:** lead changes a material evaluation criterion in a reviewed PR. Coordinator syncs accepted commit and flags older runs as potentially incomparable. New confirmatory attempts cannot use stale approval; old records remain inspectable.
7. **Sleep Mode:** A approves an exact plan with listed experiments, limits, expiration, allowed worker/adapter and stop conditions. A disconnects UI. Daemon and workers execute within lease. A remote worker loses connection; its lease expires locally, and coordinator records unconfirmed termination until reconciled. No new tasks or budget extensions are authorized. Morning digest shows completed, failed and unknown jobs, usage and next decision.
8. **Evidence:** B reruns essential result independently under approved protocol. Analyst recomputes metric from raw permitted outputs. Reviewer resolves contradiction and promotes only scoped claims, with explicit limitations. A claim with missing control remains inconclusive.
9. **Writing:** lead approves narrative. Writer receives section-specific evidence; introduction describes motivation and method idea without dumping metrics. Results tables are generated from verified artifacts. Editor catches unsupported superlative and unresolved citation; final source is blocked until corrected or clearly qualified.
10. **Export:** R-2 prepares paper source, optional build output, reproduction manifest, data-access instructions, authorship/AI disclosure draft and retrospective. Human reviews exact bundle and decides whether to submit. No automatic conference submission or external publication.

**Acceptance checks:** independent credentials; common spec with revisioned branches; shared compute; budget holds and unknown quota behavior; one conversational Master per member; evidence-backed summaries; negative result preservation; stale approval rejection; visible login and rights restrictions; deterministic stop; scoped claims; selected verified numbers; reproducible bundle. If any invariant fails, the relevant feature is not ready for real hackathon use.

## 24. Open questions, risks, and external references

### 24.1 Unresolved product and implementation decisions

| ID | Question | Default pending decision | Owner / resolve by |
|---|---|---|---|
| Q-01 | Which provider integration is first, and can personal subscription usage legally support R-2 orchestration? | Official supported modes only; manual/API fallback | R2-023 before real adapter |
| Q-02 | How much quota telemetry is available per provider/account? | Unknown/estimated explicitly; no inferred remaining tokens | R2-023/R2-024 |
| Q-03 | Is Ratatui TUI sufficient or does user need native desktop GUI from day one? | TUI first; preserve daemon API | Lead before R2-019; optional GUI later |
| Q-04 | Minimal Rust crate count and dependency selection? | Modular workspace, split as needed; benchmark and license review | R2-002 |
| Q-05 | Shared coordinator deployment and identity model? | Single trusted host, verified GitHub identity and TLS; no HA | R2-043 |
| Q-06 | Can target GitHub plan enforce branch protections for a private repository? | Check capability; strict team mode blocks if unsupported | R2-041 |
| Q-07 | Which execution sandbox supports macOS arm64/Metal and Linux GPU safely? | Validate backend; interactive/manual fallback; no unsafe sleep | R2-015/R2-044 |
| Q-08 | Team artifact backend and cost/privacy policy? | Local CAS, then controlled team store; no automatic public uploads | R2-016/R2-046 |
| Q-09 | Institutional library license/AI-processing limits by publisher? | Deny unknown transfer/AI; human rights review, permitted notes | R2-054/R2-055 |
| Q-10 | Browser integration technology and navigation scope? | Visible external browser + manual import first | R2-054/R2-055 |
| Q-11 | Review-backpressure thresholds and actual user cognitive load? | Proposed 1 critical / 3 standard; calibrate in rehearsal | R2-017/R2-059 |
| Q-12 | Sprint schedule, target venue, research taste and necessary scientific controls? | Project-specific human-approved configuration | Per project / R2-026 |
| Q-13 | How much autonomous planning is appropriate under deadline pressure? | Bounded DAG and approved replanning; no unconstrained loops | R2-026/R2-049 |
| Q-14 | What empirical benchmark establishes R-2's benefit? | Small controlled public benchmark, then comparative evaluation | R2-039/R2-059 |
| Q-15 | Which manuscript format and venue template are needed first? | Markdown/LaTeX source + BibTeX and evidence map; PDF optional | R2-036/R2-037 |
| Q-16 | Does the system need separate project-global Master in addition to each member's Master? | No; lead Master has shared coordination view; coordinator authoritative | Revisit if team evaluation shows need |

### 24.2 Top risks

| Risk | Severity | Mitigation / decision |
|---|---|---|
| Native subscription automation unsupported or policy changes | High | Treat as a feasibility gate; supported API/local/manual alternative, no bypass |
| Exact remaining subscription quota cannot be measured | High | Unknown state, conservative explicit caps, disable unsafe unattended mode |
| Agents execute untrusted code on member laptops | High | Verified isolation and broker; no ambient credentials; disable unsafe mode |
| Sleep Mode cancellation fails remotely | High | Leases, local watchdog, fencing, explicit unknown, reconcile billing/termination |
| Scientific quality compromised by 48 h pressure | High | Scope reduction, frozen protocol, verification reserve, honest negative results |
| Team synchronization conflicts and inconsistent claims | Medium/high | Pinned revisions, PR gates, impact analysis, coordinator authority |
| Restricted literature leaked to shared repo/model | High | Rights gate, local private processing only when permitted, explicit sharing policy |
| R-2 itself becomes too complex for a small team | Medium/high | Walking skeleton, reuse existing components, one coordinator, optional adapters |
| Master compression omits important evidence | High | Structured packets, required counterevidence/uncertainty, direct drill-down and evaluation |
| Model-based review mistaken for scientific validation | High | Deterministic checks, independent reruns, human review and explicit limitations |
| External service unavailable mid-sprint | Medium | Local caches and mock/manual/provider alternatives; no unsupported auto-switch |

### 24.3 External references and integration validation notes

The following are starting references, not pinned dependency versions or blanket permission to automate. Official integration documentation for selected services was consulted when drafting this architecture (2026-12-08); exact current versions, license terms, quotas and interoperability must be checked during implementation. Some additional references are candidate documentation links to validate, not claims of completed integration.

| Topic | Reference |
|---|---|
| Research inspiration | [ScientistTwo / user-supplied paper](https://www.alphaxiv.org/abs/2609.19644) and [arXiv record](https://arxiv.org/abs/2609.19644) |
| Rust TUI starter | [Ratatui templates](https://ratatui.rs/templates/), [template repository](https://github.com/ratatui/templates) |
| Agent protocol | [Agent Client Protocol introduction](https://agentclientprotocol.com/get-started/introduction), [Rust SDK](https://github.com/agentclientprotocol/rust-sdk) |
| Claude native agent | [Claude Code CLI reference](https://code.claude.com/docs/en/cli-reference), [Agent SDK overview](https://code.claude.com/docs/en/agent-sdk/overview); review applicable terms and supported authentication for the intended integration |
| Codex native agent | [Codex as a platform](https://developers.openai.com/blog/codex-as-a-platform), [Codex repository](https://github.com/openai/codex), [official app-server integration](https://developers.openai.com/siwc/token-sharing-open-source/codex-app-server); use only supported auth flows |
| Rust agent reference | [Goose](https://github.com/block/goose) (candidate reference, not required dependency) |
| GitHub governance | [Protected branches](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches), [rulesets](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets), [secure use](https://docs.github.com/en/actions/reference/security/secure-use) |
| Semantic Scholar | [Academic Graph API](https://api.semanticscholar.org/api-docs) |
| Consensus | [MCP documentation](https://docs.consensus.app/docs/mcp), [API access and usage](https://help.consensus.app/en/articles/16516328-the-consensus-api), [research agent API/MCP](https://www.consensus.app/home/blog/threads-in-the-consensus-api-and-mcp/) |
| arXiv | [API documentation candidate](https://info.arxiv.org/help/api/index.html) |
| Metadata/full-text discovery | [Crossref REST API](https://www.crossref.org/documentation/retrieve-metadata/rest-api/), [OpenAlex docs](https://docs.openalex.org/), [Unpaywall API](https://unpaywall.org/products/api) |
| Institutional rights | [RMIT library copyright advice](https://www.rmit.edu.au/library/study/copyright-advice); confirm the particular database/publisher license and AI-processing rules |
| SQLite | [SQLite WAL](https://sqlite.org/wal.html), [backup API](https://sqlite.org/backup.html) |
| Tool integration | [Model Context Protocol](https://modelcontextprotocol.io/) (candidate documentation; do not confuse MCP tool access with ACP agent-session transport) |

### 24.4 Final architectural position

R-2 should move fast scientifically without leaving the researcher behind. Its value is not that agents can generate more code or paper text. Its value is that several humans can coordinate a rigorous research process, each using their own authorized AI and compute resources, while the deterministic harness enforces the agreed plan and the Master Agent makes progress understandable.

Start implementation with **R2-001**, follow the dependency-ordered backlog, and validate the safety and integration assumptions before enabling real paid or unattended work. Keep the architecture evolving through small reviewed ADRs rather than treating this draft as immutable truth.
