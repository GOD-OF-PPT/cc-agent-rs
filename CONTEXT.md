# CC-AGENT-RS Domain Context

CC-AGENT-RS is a local-first, multi-host orchestration environment for controlling autonomous AI coding tools from desktop and mobile devices without a stateful cloud control plane.

## Language

### Topology & Identity

**Host**:
A physical or virtual developer machine (such as a Windows workstation or Mac) that owns local repositories, runs coding tools, and serves as the sole authoritative source of truth for every task executed on it.
_Avoid_: Server, VPS, Cloud, Worker node

**Relay**:
A zero-knowledge public routing intermediary that assists peer discovery, forwards opaque ciphertext when direct connections are blocked, holds temporary encrypted offline instructions, and emits content-free wakeup notifications.
_Avoid_: Cloud backend, Control plane, Master server

**Client**:
A paired desktop or mobile control surface authenticated by device public key that aggregates views across multiple Hosts and renders local cached state.
_Avoid_: Browser wrapper, Thin terminal, Frontend server

**Authorized Client**:
A specific Client device public key explicitly paired with and trusted by a Host, revocable at any time without a centralized account directory.
_Avoid_: User account, Login session

**Sealed Offline Mailbox**:
A quota-capped ciphertext buffer on the Relay that temporarily holds encrypted instructions targeting a sleeping or offline Host until the Host retrieves, verifies, and burns them upon reconnecting.
_Avoid_: Cloud task queue, Pending database

### Workspaces & Execution

**Project**:
A registered local Git repository on a specific Host, carrying branch defaults, safe-command allowances, concurrency limits, and failover preferences.
_Avoid_: Folder, Workspace, Repo mount

**Task**:
An isolated unit of engineering work anchored to a single Host and a single Project, owning a dedicated Git worktree or guarded main directory, its shared artifacts, and all role sessions participating in it.
_Avoid_: Chat, Ticket, Thread

**Harness**:
A concrete local AI coding CLI runtime (Codex, Claude Code, Factory Droid, or Antigravity) driven through a unified event and approval contract.
_Avoid_: Model, Provider, Agent role, CLI wrapper

**Executor Triple**:
A concrete execution binding combining a Harness, a normalized model identifier, and a reasoning effort tier, optionally scoped to a specific subscription Channel.
_Avoid_: Model preset, Config profile

**Channel**:
An independent subscription credential pool within a single Harness that tracks its own quota independently from sibling pools.
_Avoid_: API endpoint, Account user

**Managed Session**:
A coding session created and governed end-to-end by a Host for a specific Task and Role Slot.
_Avoid_: Internal chat, Sub-thread

**External Session**:
A coding session originally started outside CC-AGENT-RS in a local terminal or IDE that a Host discovers on disk and can safely take over when no conflicting live lock exists.
_Avoid_: Unmanaged chat, Raw log

### Failover & Continuity

**Equivalence Group**:
A set of frontier models across distinct Harnesses considered functionally interchangeable for hot-switching without changing the Task's expected capability tier.
_Avoid_: Fallback chain, Model family

**Fallback Chain**:
An ordered project-level sequence of backup Executor Triples consulted only after same-Harness Channels and same-Equivalence-Group Harnesses are exhausted or unavailable.
_Avoid_: Equivalence group

**Handoff**:
A portable continuity artifact capturing goal status, completed work, current diff summary, and open risks used to resume a Task cleanly in a fresh session across Harnesses or context rotations.
_Avoid_: Transcript dump, Session clone

**Lineage Bridge**:
The carried-forward manifest of mounted MCP tools, skills, and repository rule anchors preserved across multiple consecutive Harness switches so downstream executors retain identical capabilities.
_Avoid_: Config sync

**Safe Point**:
A clean turn boundary where no command execution or file edit is in flight, permitting automatic or manual switchback to a recovered primary Harness without corrupting in-progress work.
_Avoid_: Timeout, Force stop

### Autonomous Loops & Teams

**Goal Contract**:
A structured autonomous objective attached to a Task, combining locked acceptance criteria, an independent verification command, an iteration cap, and a context-rotation threshold.
_Avoid_: System prompt, Loop config

**Acceptance Ratchet**:
The monotonic rule forbidding an autonomous agent from deleting, downgrading, or weakening any acceptance criterion already verified and locked in a prior iteration.
_Avoid_: Todo list, Checkbox

**Verify Gate**:
An independent host-executed verification command whose zero exit code and full acceptance-criteria pass are mandatory before a Goal Contract can transition to completed, regardless of agent self-claims.
_Avoid_: Unit test hint, Self-report

**Role Slot**:
An abstract functional responsibility within a Task (`Orchestrator`, `Designer`, `Implementer`, `Reviewer`, `Supervisor`, or custom) decoupled from any hard-coded Harness.
_Avoid_: Agent instance, Harness

**Team Template**:
A reusable set of bindings mapping each Role Slot to a primary Executor Triple and an ordered backup list.
_Avoid_: Workflow script

**Stateless Wakeup**:
The lifecycle policy whereby monitoring or coordinating roles hold zero resident CLI processes while idle and are transiently resumed by anchor only when concrete trigger events arrive.
_Avoid_: Background daemon agent, Polling loop
