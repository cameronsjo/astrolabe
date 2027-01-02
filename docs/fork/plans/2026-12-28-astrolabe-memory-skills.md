---
status: proposed
date: 2026-12-28
base: origin/master
---

# Plan: Astrolabe memory, skills, and instruction compiler

Status: proposed
Next action: resolve Q1-Q6 in "Open questions and risks" (context-library ownership relative to the workspace store, operator-authoring transport, cross-project inclusion, skill activation default, legacy `acp-study.json` retirement point, and budget numbers), then run Phase 0 probes before Phase 1 (protocol types and pure compiler).

## Goal and completion criteria

Give Astrolabe one relay-owned context layer that compiles, for any harness and any model, a deterministic, bounded, provenance-carrying context envelope from operator-authored instructions, project-scoped memory records, and versioned skill bundles, and that lets a person review, edit, forget, export, and delete every item that can reach an agent prompt.

Completion means all of the following hold, verified by the test plan below:

- A pure compiler in `astrolabe-protocol` turns a set of scoped memory records, project instructions, skill activation state, and a request (project, thread, space, model, adapter capabilities) into the same bytes for the same inputs on every run and on every platform, and returns the ids and digests it used.
- The relay compiles that envelope for every harness (the primary harness, `pi`, `codex`, `acp`, and future adapter descriptors), not only ACP, and delivers it only through a capability the adapter declares (`first_prompt_prefix`, `system_prompt_append`, or pull through the `context` MCP role).
- A record or skill authored by an agent is never injected until a person accepts it; repository instruction files are untrusted until a person pins their digest; content retrieved from a document, web page, or tool output is never labelled as instruction.
- Under `StudyProfile::Work`, home-only records, work-disallowed skills, and non-loopback/external context providers are excluded at compile time and at index time, and no record can store a secret.
- Every compile records which record ids, skill versions, and digests reached which session; every record carries author provenance, scope, expiry, revision history, and a conflict state; forget, export, and delete-scope are reachable from the Astrolabe UI and take effect before the next compile.
- Existing behavior is preserved: `acp-study.json` still loads and still produces the four legacy blocks in the same order for ACP sessions, `session_new` and the `relay-events` fixtures stay byte-compatible, and no mod, MCP tool, or memory record can approve, deny, start a session, or widen a grant.

Scope exclusions are listed under "Non-goals". This document implements nothing and changes no source file other than itself.

## Approach and alternatives

### 1. Current baseline (what exists on `origin/master`)

The prompt and context surfaces today are narrow, ACP-only, and configuration-file shaped:

- **Four-block preamble, ACP only.** `astrolabe/crates/astrolabe-relay/src/study_acp.rs` defines `StudyPromptConfig` (`voice_core`/`voice_core_file`, `default_charter`, `rooms: BTreeMap<String, String>`, `memory_index`/`memory_index_file`, `model_shims: BTreeMap<String, String>`) and `compile_preamble` (:721-798), which joins non-empty blocks in a fixed order (Voice Core, Room Charter, Bounded Memory Index, Model Calibration) inside `<study-context>`. Caps are constants: `MAX_VOICE_CORE_BYTES` 32 KiB, `MAX_CHARTER_BYTES` 16 KiB, `MAX_MEMORY_INDEX_BYTES` 8 KiB, `MAX_MEMORY_INDEX_LINES` 120, `MAX_MODEL_SHIM_BYTES` 512, policy file `MAX_POLICY_BYTES` 64 KiB (:19-30). `runtime.rs:1454-1520` loads `<state dir>/acp-study.json` at ACP spawn, builds space-filtered `mcpServers`, prepends the preamble once on the first `session/prompt` of a fresh session, never on `session/load` and never into `TrackedSession.topic`. Any non-ACP harness gets `(Vec::new(), None)`.
- **No memory records.** The "memory index" is one operator-supplied string or private file, replaced as a whole. There is no per-item identity, scope, provenance, expiry, edit history, conflict handling, forget, or export. A line in the index that becomes wrong cannot be removed without rewriting the whole file.
- **Charters keyed by space label.** `rooms` is a `BTreeMap` keyed by the free-form `space` string the GUI sent in `session_new`; there is no project identity, no path scope, and no per-project instruction layer. `projects.json` (mod-edited, schema in `defaults/mods/astrolabe-projects/projects.schema.json`) holds name, folder, machine, harness, model, mode only.
- **No skills.** Nothing in `astrolabe-relay`, `astrolabe-ctl`, or `defaults/mods/` discovers, validates, versions, activates, or injects a reusable procedure. The repository has documentation skills outside the product (`src/SKILL.md`, printed by `herdr-app --skill`; the `astrolabe-xray` mod in `defaults/mods/astrolabe-xray/` scans project instruction files to show cross-file dependencies) but no runtime skill bundle format or activation model.
- **Instruction files are a Doc-pane concept only.** `astrolabe/crates/astrolabe-relay/src/files.rs` marks `AGENTS.md`, `GEMINI.md`, and anything under `.pi`/the harness dot-directory as instruction files (`is_instruction_file`, :38-52) and requires an explicit confirm flag for a CAS write (`write_file_cas`, :138), with symlink and allowed-root refusal (`resolve_within_roots`, :55). That guard protects the Doc pane's HTTP file route (`http.rs:402`); no instruction file reaches a harness prompt through Astrolabe.
- **Model shims are string prefixes only.** `resolve_model_shim` (:687-709) matches exact then longest prefix against `model` then `preset`; there is no notion of a model capability or a harness capability that changes which blocks are appropriate.
- **Built-in MCP roles are fixed.** `astrolabe-ctl mcp --role <folio|panes|desk>` (`astrolabe-ctl/src/mcp.rs:45`, `tool_definitions` :939-1033) is injected as `mcpServers` by `study_acp.rs` for ACP only, subject to `McpTier`/`allowed_spaces` (:636-654) and refused under `StudyProfile::Work` for privileged/non-loopback entries. Roles are read/write to their own stores and never touch `operator.sock` or approvals.
- **Workspace, threads, and adapter contracts are designed but unimplemented.** The sibling plans define a relay-owned `workspace/` store and `Thread`/`Project` entities (`2026-12-28-astrolabe-threads-projects.md`) and a `HarnessDescriptor`/`HarnessCapabilities` registry with `tool_policy` (`2026-12-28-astrolabe-harness-agnostic.md`). `HarnessCapabilities` in that plan has `supports_mcp_servers` but no context-delivery field yet.
- **Untrusted content today.** `THREAT_MODEL.md` boundary 7 names web pages, clipped markdown, issue/PR text, and terminal output as untrusted content that can carry instructions, sent to agents as data. Memory records, skills, and repository instruction files join that class the moment they can be written by an agent or copied from a repository.

Gaps the design closes: no durable memory with scope and provenance; no skill bundles; no project or path-scoped instructions; no harness-agnostic delivery; no trust classification or labelling of what enters a prompt; no budget arbitration beyond per-file caps; no audit of what reached a session; no user-facing control (review, forget, export, delete).

### 2. Chosen design: a relay-owned Context Library with a pure compiler

The design has three parts: a **store** (`<state dir>/context/`, relay single-writer), a **pure compiler** (`astrolabe-protocol/src/context.rs`, no I/O), and **delivery** through adapter capabilities and a `context` MCP role. Everything the compiler emits is derived data; the store is the source of truth.

Declined alternatives:

- **Store memory as files inside the project repository** (for example an `AGENTS.md` section or a `.astrolabe/memory` folder). Declined as the primary store: a repository is shared with other people and machines, a commit is not a forget, stale records would ride along on clones, paths are writable by any local process, and skills from a repository would be executable-by-prompt content from an untrusted origin. Repository instruction files stay where they are and are referenced by digest-pinned snapshot, never copied into the relay store silently.
- **Reuse `acp-study.json` and grow it.** Declined: one 64 KiB operator file with whole-file replacement cannot carry per-record provenance, expiry, versions, conflicts, or per-project scope, and its failure mode is "replace the whole prompt". It stays as a supported legacy input.
- **Put the library in the app home and let mods own it.** Declined for the same reason as the workspace plan: every mod shares one JavaScript context, cannot hold a socket or make a trusted decision, and a prompt-shaped surface needs the relay's peer-verified mutation path and single writer.
- **Extend the workspace store's `workspace.json` with memory and skills.** Declined as ownership: the workspace store owns conversations and artifacts; memory and skills are referenced by threads but outlive them and have a separate trust lifecycle (proposal, review, expiry, export). A sibling store under the same relay and owner, referenced by stable ids, keeps each plan shippable on its own. If the threads plan decides its store can carry a second schema cleanly, Q1 covers the alternative.
- **Auto-activate skills by matching text.** Declined as default: a skill body is instruction-level text. Selection is explicit by the user, or a model request that the relay records and a person confirms unless the skill declares `activation: open` and is read-only.
- **A vector embedding index for memory retrieval.** Declined initially: determinism and reviewability matter more than recall for a bounded index measured in hundreds of records; the token index follows `StudyStore`'s incremental inverted-token approach (`astrolabe-protocol/src/study_store.rs:212+`). Revisit only past the budget in Phase 7.

### 3. Data model (original to Astrolabe)

All identifiers are Astrolabe-owned. Records are JSON with `#[serde(deny_unknown_fields)]` and a `version` field; unknown versions fail closed.

`MemoryRecord`:

```json
{
  "version": 1,
  "id": "mem_<22 base32 chars>",
  "projectId": "prj_<...>",
  "scope": { "paths": ["astrolabe/crates/astrolabe-relay/**"], "space": null },
  "kind": "preference | constraint | decision | convention | warning",
  "key": "relay-writes-are-atomic",
  "text": "One line, at most 480 bytes.",
  "status": "active | proposed | rejected | superseded | expired | forgotten",
  "priority": "high | normal | low",
  "author": { "type": "operator | agent", "sessionId": null, "messageSeq": null },
  "evidence": [{ "threadId": "thr_...", "messageId": "msg_...", "digest": "sha256:..." }],
  "supersedes": ["mem_..."],
  "expiresAtMs": null,
  "reviewAfterMs": null,
  "workAllowed": true,
  "digest": "sha256:<64 lowercase hex>"
}
```

- `scope.projectId` is the only mandatory scope dimension; `scope.paths` narrows by project-relative glob (validated: no `..`, no leading `/`, no control characters, at most 8 globs, 200 bytes each); `scope.space` optionally narrows to one space label. A record with no project scope does not exist.
- `kind` and `priority` drive ordering and budget; `key` is the conflict key within `(projectId, scope, key)`. Two active records that share that triple and neither supersedes the other are a **conflict**: both are excluded from injection and shown in the UI for a person to resolve (one supersedes the other, or one is forgotten). The compiler never picks a winner by recency.
- `status` is a lifecycle, not a UI filter. `proposed` is the only state an agent-authored record may enter; `rejected` and `forgotten` are terminal for injection; `superseded` points at its successor via the successor's `supersedes`; `expired` is computed from `expiresAtMs` at compile time, and `reviewAfterMs` marks a record as "due for review" in the UI without excluding it.
- Revisions: every content change appends `{revision, atMs, by, previousDigest, patch}` to `revisions/<id>.jsonl`; the record file holds the current revision. Provenance is never rewritten in place.

`InstructionLayer` (per project):

- `projectId`, `operatorNote` (optional free text, operator-authored), `files`: a list of `{ "path": "AGENTS.md", "digest": "sha256:...", "pinnedAtMs": ..., "pinnedBy": "operator" }`. A repository instruction file is injected only when its current digest equals a pinned digest; when the file changes on disk the entry becomes `stale`, is excluded from the envelope, and the UI asks the person to review the new bytes and re-pin. Pinned bytes are stored by content digest in the context blob store so a later edit to the repository cannot change what a session receives mid-flight.

`SkillBundle` manifest (`astrolabe.skill.json`, schema `version: 1`):

```json
{
  "version": 1,
  "id": "skill_<...>",
  "slug": "review-a-plan",
  "title": "Review a plan",
  "description": "One line for the skills index (at most 160 bytes).",
  "whenToUse": "Optional matching hint for the UI's suggest list; never auto-activates.",
  "activation": "manual | confirm | open",
  "workAllowed": true,
  "requires": ["read_files", "run_command"],
  "inputs": [{ "name": "target", "required": true, "description": "..." }],
  "body": "Markdown with {{target}} slots and capability names, not tool names.",
  "files": [{ "path": "checklist.md", "sha256": "..." }],
  "versionTag": "1.0.0",
  "digest": "sha256:..."
}
```

- `requires` names adapter capabilities (`read_files`, `write_files`, `run_command`, `network`, `browser`, `mcp:<name>`), resolved to concrete tool names through the adapter descriptor's capability map at render time; a skill whose requirement the adapter lacks is listed as unavailable, not rendered. Bodies are model-agnostic: no model names, no harness names, no tool names.
- `activation`: `manual` (only the user activates), `confirm` (the model may request activation; the relay records a request and shows a card, injection waits for the user), `open` (a model request injects immediately; only permitted for skills whose `requires` are all read capabilities, enforced by the registry validator, not by convention).
- Bundles are immutable per `(id, digest)`; a new version is a new digest under the same `id`, and activation state records which digest a thread uses. Files inside a bundle are read only from the blob store by digest, never from a filesystem path, so a bundle cannot reference `../` or a symlink.

`SkillActivation`: `{ threadId, skillId, digest, inputs, activatedBy, activatedAtMs, state: "active" | "revoked" }`.

`CompiledContext`: `{ envelopeVersion, digest, blocks: [{ id, kind, sourceIds, bytes, truncated }], text, totalBytes, excluded: [{ id, reason }] }`. The **pure compiler** returns the structured blocks and `text`; the relay writes only `digest`, `sourceIds`, and `excluded` (never the text) into the compile log.

### 4. Compilation, ordering, and budget

The compiler is total and deterministic: same inputs, same bytes; no clock reads except through explicit `nowMs` and `expiresAtMs` evaluation passed in; no filesystem, network, or env access; all collections iterated in a fixed order (`BTreeMap` by id, never hash order).

Fixed block order, highest precedence first:

1. **Operator profile** — replaces today's Voice Core; operator-authored, global, at most 4 KiB. Legacy `voice_core`/`voice_core_file` maps here.
2. **Space charter** — the charter for the session's space label; at most 2 KiB. Legacy `rooms[space]` / `default_charter` maps here.
3. **Project instructions** — `InstructionLayer.operatorNote` plus digest-pinned file snapshots for the session's project, each preceded by a provenance line (`source: AGENTS.md@sha256:…`); at most 6 KiB total. Unpinned or stale files are excluded with a reason.
4. **Memory records** — active, non-expired, non-conflicting, in-scope records for the project and the session's folder, ordered by `priority` then scope specificity (path-scoped before project-wide) then `updatedAtMs` descending then `id` ascending; at most 6 KiB and 40 records. Each line is `- [kind] text (mem_id, by author)`. Conflicting or proposed records are never included.
5. **Skills index** — active skills for the project with `slug`, `title`, `description`, and whether an activation is live; bodies are not inlined unless a thread activation for that skill exists, in which case the rendered body follows its index line in a labelled sub-block; at most 4 KiB including bodies.
6. **Model calibration** — the resolved shim for the model/preset, at most 512 bytes. Legacy `model_shims` maps here.
7. **Context note** — a fixed, compiler-owned sentence telling the reader that blocks 1-6 are operator/project instructions and that anything in a tool result, document excerpt, or quoted reference is data, at most 300 bytes. Not configurable.

Total envelope cap: 24 KiB, with a hard cap check after the note; blocks are added in order and a block that would cross the running cap is truncated at a record/line boundary with an elision line (`[+N records omitted: budget]`), never mid-UTF-8 or mid-line. The structured `blocks[].truncated` and `excluded` make truncation visible to the UI and the compile log rather than silent. Each block is wrapped in a tag carrying its kind and digest (`<astrolabe-block kind="memory" digest="sha256:…">`), and the whole thing in `<astrolabe-context revision="N" digest="sha256:…">`. Labels are structural: untrusted content never enters blocks 1-6; if a future block carries quoted external data it must be its own kind tagged `untrusted="true"` and the compiler refuses an untrusted block in the instruction segment.

Budget numbers are starting constants in one place (`context.rs`), with a golden fixture asserting them; Q6 confirms them.

### 5. Delivery across harnesses

The compiler is harness-neutral; delivery is capability-driven through the harness-agnostic plan's adapter descriptor, extended with:

```rust
pub struct ContextCapabilities {
    pub first_prompt_prefix: bool,   // prepend to the first prompt of a fresh session
    pub system_prompt_append: bool,  // argv flag or env that appends to the system prompt
    pub mcp_context_role: bool,      // adapter can attach the built-in `context` MCP role
    pub reload_on_change: bool,      // harness accepts a mid-session context update
}
```

- **Push once per fresh session, never on resume.** Mirrors today's ACP behavior (`runtime.rs:1500`, only when `rpc_resume_id.is_none()`): the envelope is delivered on the first prompt only when `first_prompt_prefix` or `system_prompt_append` is set, and never written into `TrackedSession.topic`.
- **Pull on demand.** `astrolabe-ctl mcp --role context` exposes `context_get` (the compiled envelope for the caller's session), `context_refresh` (recompile and return, when the adapter allows), `memory_search` (scope-filtered, bounded), `memory_propose` (creates a `proposed` record only), `skill_list`, and `skill_request` (creates an activation request for a `confirm` skill; for `open` skills returns the rendered body and records it). It is injected like `study_acp.rs`'s built-in connectors, gated on `mcp_context_role`, refuses under `StudyProfile::Work` anything not local, and never touches `operator.sock`, approvals, or grants. Harnesses that never see pushed context still have the same library through this role, which is the harness-agnostic floor.
- **Binding.** Each relay child gets `ASTROLABE_SESSION_ID` and `ASTROLABE_LAUNCH_NONCE` in its environment (`runtime.rs` `harness_env`), and the `context` MCP role presents them to the relay's new `context.sock`. The socket accepts a peer only when it is a descendant of the live relay child for that session (the ancestor check pattern `peer_auth.rs` already uses for `check_not_agent_descendant`) and the nonce matches the session's launch; a request may only read or propose within the caller session's project scope. No trust-bearing operation is reachable from `context.sock`.
- **Change handling.** A record or skill change bumps the library revision. With `reload_on_change`, the relay may deliver a short delta or a fresh envelope at the next turn boundary; without it, the change lands in the next new session and is visible to `context_refresh`/`context_get` pulls. The compile log records both what was pushed and what was pulled, keyed by revision and digest.
- **Legacy compatibility.** `acp-study.json` keeps working end to end: when a context library exists, its legacy blocks become seeded records in a `legacy` namespace for the same profile; when it does not, `compile_preamble` output is unchanged byte for byte (the existing golden test at `study_acp.rs:1063` stays green). Q5 picks when the legacy path is retired.

### 6. Linking memory and skills to threads, messages, and artifacts

- A thread's active skill activations and compiled revision live in the context store keyed by `threadId`; the workspace store references the context by id only, never duplicates record text.
- When a relay message is emitted, the active compiled digest and the ids of any records/skills it carried are attached to the message as `contextRefs` in the workspace message log (threads plan's `messages/<threadId>.jsonl`), display-only, by reference.
- Memory evidence references `(threadId, messageId, digest)` and never copies message text beyond the bounded `text` field.
- Branching a thread inherits activations (it is a continuation of intent) but not compiled digests; the first turn compiles fresh. Deleting a thread keeps records; it only removes the evidence pointers' display link (the ids stay as audit text).
- Artifacts (threads plan) can be cited by a memory record's `evidence` as an artifact id and digest; the artifact bytes stay in the workspace blob store.

### 7. Compilation and request flow

```mermaid
flowchart TB
  subgraph Authoring["Authoring and control (Astrolabe GUI)"]
    UI["Native context UI + astrolabe-memory / astrolabe-skills mods"]
    CMD["App Rust commands<br/>context.author / pin / forget / activate"]
  end
  subgraph Relay["astrolabe-relay (single writer)"]
    OP["operator.sock<br/>peer-verified trust-bearing ops"]
    CS["context.sock<br/>session-bound, propose/read only"]
    LIB["context/<br/>context.json · revisions/*.jsonl · blobs/<sha256><br/>context.ui.json · index"]
    MCP["astrolabe-ctl mcp --role context"]
    COMP["context compiler<br/>astrolabe-protocol::context"]
    ADP["Harness adapter<br/>ContextCapabilities"]
  end
  subgraph Agent["Agent session (any harness)"]
    H["Harness child<br/>primary harness · Pi · Codex · ACP"]
  end
  UI --> CMD --> OP --> LIB
  UI -->|read-only projection| LIB
  H -->|MCP calls| MCP --> CS --> LIB
  CS -->|memory_propose = proposed only| LIB
  LIB --> COMP
  TH["Thread / space / project<br/>+ model + space label"] --> COMP
  ADP -->|context delivery capability| COMP
  COMP -->|"CompiledContext (text, digest, source ids)"| OP2["Delivery"]
  OP2 -->|first_prompt_prefix / system_prompt_append| H
  MCP -->|context_get / skill_request| H
  COMP -->|digest, source ids, excluded| LOG["compile log + context.compiled event"]
  LOG --> UI
  H -->|normalized messages| WS["workspace message log<br/>contextRefs by id"]
  WS -->|evidence pointer| LIB
```

### 8. Ownership and trust split

- **Relay owns the store and the compile.** `context/context.json` (schema version, revision, records index, instruction layers, skill registry, activations, tombstones), `context/revisions/<recordId>.jsonl`, `context/blobs/<sha256>`, `context/context.ui.json` (bounded projection for mods), `context/index/` (inverted token index per project). All files `0600`/`0700`, `O_NOFOLLOW`, non-symlink `euid`-owned ancestors, atomic replace, single writer thread consistent with `writer.rs`/`state_file.rs`.
- **The app's Rust owns trust-bearing mutations** (`src/fork/astrolabe_context.rs`): author, edit, accept/reject a proposal, pin a file digest, activate/revoke a skill, forget, export, delete scope. Sent over `operator.sock` with the existing GUI peer checks; the mod can only request these through an app command (`run()`), never write the store or `context.json`.
- **Mods display and request.** `defaults/mods/astrolabe-memory/` and `defaults/mods/astrolabe-skills/` read `context.ui.json`, validate every field as untrusted (the existing mod contract), render lists, provenance, conflict badges, expiry notices, and invoke the app commands.
- **Agents propose through `context.sock` / the `context` MCP role.** Proposals are `proposed`; nothing an agent writes can become `active`, pin a file, or widen scope.
- **No secrets.** The store refuses values matching secret shapes at write (a bounded, documented deny list for private-key headers, common API key prefixes, bearer tokens, and high-entropy fields) and the record schema has no field for credentials; `memory_propose` runs the same guard. There is no environment or keychain read anywhere in the context path.

### 9. Security and threat model additions

This plan extends `THREAT_MODEL.md` boundary 7 (untrusted content that reaches an agent) with a new boundary 8, "context content reaching a prompt", and must update that file in the same PR.

- **Prompt injection through memory, skills, or docs.** Content classes are structural, not filtered: operator-authored records and pinned project files are instruction-level; agent-proposed records are quarantined until accepted; skill bodies are instruction-level only after activation per the skill's `activation` mode; quoted/external data never occupies an instruction block. The context note in block 7 tells the model the class of each block. No record or skill can change the tool policy, the approval queue, the human floor, or a standing rule: those remain host-owned and are not part of the envelope.
- **Untrusted content marked trusted.** A repository instruction file is `stale` and excluded the moment its digest differs from the pin; a Doc-pane edit already requires explicit confirmation (`files.rs` `InstructionWriteRequiresConfirm`); memory evidence from a thread message does not inherit the message's text into the instruction segment.
- **Path traversal and symlinks.** Skill files are read only from the blob store by digest; skill `files[].path` and memory `scope.paths` are validated slugs/globs with no `..`, no absolute paths, no control characters. Pin reads use `read_private_file_strict` and `resolve_within_roots`; the library loader itself refuses any symlinked ancestor or leaf.
- **Scope leaks across projects or machines.** Compile resolves the project from the session's `cwd`/project binding fixed at start, never from prompt text; the compiler and index filter by `projectId` server-side on every read; cross-project inclusion exists only as an explicit operator grant per thread, recorded in the compile log. Machine boundaries: `node_id` is part of project scope as in the threads plan; a record authored on one node does not compile for another node's session unless the project mapping says it does.
- **Mod and MCP authority limits.** Mods cannot write `context.json` or mark anything trusted; `astrolabe-ctl` verbs and the `context` MCP role cannot accept a proposal, activate a `confirm` skill, pin a file, forget, export with secrets, or reach approvals. `StudyProfile::Work` excludes `workAllowed: false` records and skills and refuses any non-local context provider; unknown profile values still fail closed to Work.
- **Fail-closed parsing.** `deny_unknown_fields`, schema-version check, size caps per file and per store; an unknown schema version makes the store read-only for the running relay (never silently rewritten); a malformed record is excluded and reported in the UI, not injected; a malformed skill manifest removes that skill from the registry.
- **Auditability and user control.** Every compile appends a bounded entry (`compileId, sessionId, threadId, revision, digest, sourceIds, excluded, atMs`) to `context-compiles.jsonl` and emits `context.compiled`; the UI shows "what this chat was given" from it. Forget sets `forgotten`, removes the record from the index immediately, drops it from the next compile (same turn boundary rules as any change), and keeps only the tombstone id and digest for audit; delete-scope removes records, revisions, and blobs for that project after a typed confirmation; export writes a deterministic JSON bundle (records without tombstones, skill manifests, pinned file digests) into the Folio/workspace blob pattern at mode `0600` and excludes anything `workAllowed: false` unless the person explicitly exports for the current profile. Export never includes secrets by construction (none are stored) and re-validates the secret guard on the way out.

### 10. Protocol, API, UI, and storage changes

- **`astrolabe-protocol/src/context.rs` (new, pure):** record, instruction layer, skill manifest, activation, `CompileRequest`, `CompiledContext`, budget constants, validation, secret guard, and the compiler; re-exported from `lib.rs`. No serde on `PathBuf` for untrusted input beyond validated relative slugs.
- **`astrolabe-protocol/src/lib.rs`:** `OperatorRequest` variant for context ops (tagged with a new context feature field, additive, absent on older clients), a `ContextCompiled` `RelayEvent` variant if it is to reach subscribers (fixtures refreshed via `UPDATE_FIXTURES=1 cargo test -p astrolabe-protocol --test relay_events_fixture` and the app copy in `src/fork/astrolabe_session/protocol.rs` updated in the same PR), and no change to `SessionNew` for memory/skills in this plan (activations and scope derive from thread/project binding; Q2 covers whether `session_new` gains an optional `threadId`). `HarnessCapabilities` gains `context: ContextCapabilities` from the harness plan's descriptor.
- **`astrolabe-relay`:** new `context.rs` (store, loader, compile log, projection writer), `context_sock.rs` (session-bound socket), wiring in `relay.rs` (load at start, refuse-closed log line) and `runtime.rs` (compile at spawn for every harness, capability delivery, env vars, `context` MCP role injection), `migrations/context.rs` (from `acp-study.json`), shared private-file helpers reused from `start_policy.rs`. `study_acp.rs` keeps `compile_preamble` for compatibility and hands its resolved inputs to the compiler when the library is on.
- **`astrolabe-ctl/src/mcp.rs`:** `McpRole::Context`, six tools with bounded inputs/outputs and scope checks; refuses `operator`-only operations by construction.
- **App Rust:** `src/fork/astrolabe_context.rs` (client + command implementations), `src/commands.rs` and `src/window.rs` seam lines marked `FORK(astrolabe-context)`, Command Palette entries (`Context: preview for this chat`, `Context: forget item`, `Context: export`), and the Doc-pane compile-preview action. No upstream core change.
- **Mods:** `defaults/mods/astrolabe-memory/` (list, filter by project/scope/status, provenance drawer, conflict resolution links, expiry review, forget/export buttons that call app commands), `defaults/mods/astrolabe-skills/` (library, versions, activate for the focused chat, request queue), and a small addition to `defaults/mods/astrolabe-doc/` for the compiled-preview surface if the Doc pane is the chosen home (Q3 may keep preview inside `astrolabe-memory` instead).
- **Storage layout:**

```text
<state dir>/
  context/
    context.json              # schema version, revision, records, layers, skills, activations, tombstones
    revisions/<recordId>.jsonl
    blobs/<sha256>            # skill bundle files, pinned instruction snapshots
    context.ui.json           # bounded projection for mods
    index/<projectId>.json    # inverted token index, rebuilt on load if missing
    context-compiles.jsonl    # bounded compile audit
  acp-study.json              # legacy, still read
```

- **Migrations and fixtures:** `astrolabe/tests/fixtures/context-v1.json` (records across two projects, a conflict pair, an expired record, a `proposed` record, one skill with three versions and each activation mode, a stale pinned file, an unknown-version record to prove exclusion); `context-v1-compiled.txt` golden envelope; a migration fixture from an `acp-study.json` with all four legacy blocks; a mod fixture for `context.ui.json`; `context.sock` refusal tests (wrong session id, non-descendant peer, replayed nonce).

## Loop

- The compile audit (`context-compiles.jsonl`, `context.compiled`) closes the loop between a compile and what the UI shows was given: each compile names the ids and digests, and each change (accept, forget, expire) is visible in the next compile's `excluded` or block diff.
- The record lifecycle (propose → accept/reject → active → superseded/expired/forgotten) closes the loop between agent-authored text and prompt injection: nothing moves without a user transition, and every transition is a revision.
- The pin loop (pin digest → file changes → stale → re-pin) closes the loop between a repository file and the prompt it reaches.

## Workarounds

- **No harness-agnostic system prompt file for the primary harness, Pi, or Codex today.** Platform limit: their adapters expose no system-prompt append in the current relay (`runtime.rs` builds argv per harness; only ACP has a prompt frame). Owner: the harness-agnostic adapter plan. Route: fix first via `ContextCapabilities` (`system_prompt_append`/`first_prompt_prefix` where the harness supports a flag) and the `context` MCP role for everyone else; deferred follow-up: per-adapter `system_prompt_append` support when a harness exposes it. Marker: `FORK(astrolabe-context-acp-only)` on the legacy first-prompt path.
- **Deterministic retrieval over a token index rather than semantic embeddings.** Platform limit: none; this is a deliberate scope limit for testability. Owner: this plan. Route: deferred, revisit in Phase 7 only if search misses exceed a measured threshold; marker: `// context: token index only`.
- **`acp-study.json` cannot express per-record fields.** Platform limit: released operators may rely on it. Owner: this plan. Route: deferred until Q5; the legacy loader migrates its blocks to seeded records once and keeps the file read-only from then on (warn, never rewrite).

## Live-state claims

Pair each with a read-only probe at pickup and before acting.

- Claim: the local checkout is behind `origin/master`, and the plan is based on `origin/master` | Probe: `git rev-parse --short HEAD` / `git rev-parse --short origin/master` and `git log --oneline HEAD..origin/master | wc -l` | Verdict: CONFIRMED AT CURRENT BASE (`HEAD` = `origin/master` = `8a75beff`, `0` commits behind in this worktree).
- Claim: `compile_preamble` is invoked only for `HarnessKind::Acp` | Probe: `rg -n "compile_preamble" astrolabe/crates` | Verdict: CONFIRMED (only production call site is `astrolabe/crates/astrolabe-relay/src/runtime.rs:1630`, inside the `harness == HarnessKind::Acp` branch; line shifted from `:1501`).
- Claim: `acp-study.json` caps are 32/16/8 KiB and 120 lines, 64 KiB policy file | Probe: `rg -n "MAX_(VOICE_CORE|CHARTER|MEMORY_INDEX|POLICY)" astrolabe/crates/astrolabe-relay/src/study_acp.rs` | Verdict: CONFIRMED (`MAX_POLICY_BYTES` 64 KiB, `MAX_VOICE_CORE_BYTES` 32 KiB, `MAX_CHARTER_BYTES` 16 KiB, `MAX_MEMORY_INDEX_BYTES` 8 KiB, `MAX_MEMORY_INDEX_LINES` 120).
- Claim: `is_instruction_file` covers `AGENTS.md`, `GEMINI.md`, `.pi`, the harness dot-directory and requires confirm on write | Probe: `rg -n "is_instruction_file" astrolabe/crates/astrolabe-relay/src/files.rs` | Verdict: CONFIRMED (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `.pi`, `.claude`).
- Claim: no context/memory/skill store or role exists today | Probe: `rg -n "McpRole|--role" astrolabe/crates/astrolabe-ctl/src/mcp.rs | head` | Verdict: CONFIRMED (roles `folio`, `panes`, `desk` only).
- Claim: `HarnessCapabilities` has `supports_mcp_servers` and no context-delivery field | Probe: `rg -n "struct HarnessCapabilities" -A 14 docs/fork/plans/2026-12-28-astrolabe-harness-agnostic.md` | Verdict: UNVERIFIED IN WORKTREE (`docs/fork/plans/2026-12-28-astrolabe-harness-agnostic.md` is not present on `8a75beff`).

## Work

Phase 0 — probes and decisions (read-only; no source changes)

- [x] Re-run the live-state probes on the branch point from `origin/master`; record each verdict in this file's Live-state claims.
- [ ] Decide Q1-Q6 with Cameron (store ownership, authoring transport, preview home, skill activation default, legacy retirement, budgets) and write the answers into this file before Phase 1.
- [ ] Confirm with the harness-agnostic and threads-plans owners that `ContextCapabilities` and the context-id references fit their schemas (docs only; no code).

Phase 1 — protocol types and pure compiler (`astrolabe-protocol`)

- [x] Add `astrolabe/crates/astrolabe-protocol/src/context.rs`: `MemoryRecord`, `InstructionLayer`, `SkillManifest`, `SkillActivation`, `CompileRequest`, `CompiledContext`, budget constants, validation (scope globs, slugs, caps), secret guard, and the deterministic compiler; export from `lib.rs`. No new dependencies.
- [x] Unit tests in `context.rs`: golden envelope bytes; fixed order; priority/scope/recency/id tiebreak; conflict exclusion; expiry with explicit `nowMs`; record/line-boundary truncation with elision; per-block caps; total cap; legacy block mapping; untrusted block refused in the instruction segment; slug/glob/secret validation; unknown `version` fails closed; empty selection returns `None`.
- [x] Add `astrolabe/tests/fixtures/context-v1.json` and `context-v1-compiled.txt`; test that the fixture compiles byte-identically and that every excluded item carries a reason.

Phase 2 — relay store and read/propose surface

- [ ] Add `astrolabe/crates/astrolabe-relay/src/context.rs`: private-dir store (`context/`, `0700`/`0600`, `O_NOFOLLOW`, strict ancestor/owner checks via `start_policy.rs` helpers), atomic single-writer `context.json`, append-only revisions, digest blobs, bounded `context.ui.json` projection, per-project token index, startup consistency check, fail-closed read-only mode on unknown schema version.
- [ ] Add `context_sock.rs`: session-bound peer checks (relay child descendant + launch nonce), ops `context_get`, `context_refresh`, `memory_search`, `memory_propose`, `skill_list`, `skill_request`; refuse everything else; rate-limit and cap bodies.
- [ ] Add `McpRole::Context` in `astrolabe-ctl/src/mcp.rs` with the six tools, bounded schemas, and unit tests for scope filtering and refusal of trust-bearing fields; add `--role` parse tests.
- [ ] Wire load at relay start (`relay.rs`, sanitized log line like the existing `acp-study` one) and env vars `ASTROLABE_SESSION_ID`/`ASTROLABE_LAUNCH_NONCE` into `runtime.rs` `harness_env` for every harness.
- [ ] Relay tests: store round-trip, no-symlink/size/mode refusals, unknown-version read-only, index rebuild, `context.sock` refusals (wrong session, non-descendant, bad nonce), concurrent propose serialized by the single writer.

Phase 3 — operator authoring path

- [ ] Add `OperatorRequest` context ops in `astrolabe-protocol/src/lib.rs` (additive; absent on older clients) and handlers in `relay.rs`: author/edit/accept/reject, pin/re-pin a file digest, activate/revoke a skill, forget, delete-scope, export.
- [ ] Pin reads use `read_private_file_strict`/`resolve_within_roots`; stale detection compares current file digest to the pin and excludes on mismatch.
- [ ] Add `src/fork/astrolabe_context.rs` (client + commands), `FORK(astrolabe-context)` seam lines in `src/commands.rs` and `src/window.rs`, and the palette entries.
- [ ] Relay + protocol tests for every operator op, including refusal of agent-side callers, forget invalidating the index before the next compile, and export determinism and work-profile filtering.

Phase 4 — delivery across harnesses and legacy compatibility

- [ ] Extend the harness descriptor (harness plan) with `ContextCapabilities`; populate for built-in harnesses based on what each adapter can actually do (starting values recorded in the plan; no assumed flags).
- [ ] Replace the ACP-only block in `runtime.rs:1454-1520` with the shared compile + capability delivery; keep `study_acp.rs::compile_preamble` as the legacy input path and keep its golden test unchanged.
- [ ] Inject the `context` MCP role via the same built-in-connector mechanism when the adapter declares `mcp_context_role`, gated by `acp-study.json` `builtin_connectors`/a new `context` connector entry and refused under `StudyProfile::Work` for anything non-local.
- [ ] Migration from `acp-study.json` -> seeded legacy records (idempotent, one-shot, digest-checked); test fixture with all four legacy blocks; test that a library-less ACP session still emits the identical `<study-context>` string.
- [ ] Tests: mock ACP session receives the envelope once on fresh prompt and never on `session/load`; a non-ACP mock adapter with only the `context` role serves the same envelope through `context_get`; `TrackedSession.topic` never contains the envelope; compile log records digest and source ids.

Phase 5 — skill registry, activation, and approval

- [ ] Add skill import/validate path (operator only): manifest validation, `requires` resolved against adapter capabilities, `activation: open` restricted to read-only capabilities, immutable `(id, digest)` versions stored as blobs.
- [ ] Activation flow: user activation from UI; `confirm` skill requests from `skill_request` create a pending card-bound item reusing the existing approval/item display path without touching approval authority; `open` requests inject and record; revocation takes effect at the next compile.
- [ ] Tests: version retention, unavailable skill for an adapter lacking a capability, `open` validator refuses write capabilities, model-cannot-activate `manual`/`confirm` without a user transition, `confirm` request never approves itself.

Phase 6 — UI surfaces

- [ ] Add `defaults/mods/astrolabe-memory/` (list/filter, status and expiry badges, provenance, conflict resolution, forget/export via app commands, compile-log view) and `defaults/mods/astrolabe-skills/` (library, versions, per-chat activation, request queue), reading only `context.ui.json`.
- [ ] Add compile preview to the Doc pane or the memory mod per Q3, showing the exact envelope with per-block digests and excluded items.
- [ ] Mod tests: pure validation rules extracted and covered in `scripts/fork/` TestScript style; add to `scripts/fork-mods.test.ts` and the state/mod contract tests; no new mod API functions unless unavoidable (then update `defaults/AGENTS.md` and regenerate types).

Phase 7 — privacy, work profile, index, and audit

- [ ] Enforce `StudyProfile::Work` at load, compile, index, and export: exclude `workAllowed: false`, refuse non-local context providers, fail closed on unknown profile.
- [ ] Implement cross-project inclusion only as a recorded per-thread operator grant; test that the compiler never widens scope from prompt text, session topic, or space label alone.
- [ ] Implement `forget`, `delete-scope`, and `export` fully (index removal, blob cleanup on delete, tombstone-only audit), and a compile-audit reader in `context.ui.json`.
- [ ] Measure store size, index rebuild time, and compile time against the budget constants; record numbers in this plan; revisit token index only if search misses are measured and exceed the threshold (deferred).

Phase 8 — documentation and verification

- [ ] Update `docs/fork/CHANGES.md` (feature entry and conflict decisions), `docs/fork/capabilities.md` (new rows and checked-against line), `THREAT_MODEL.md` (new boundary 8, known gaps), `astrolabe/AGENTS.md` (store layout, `context` role, `context.sock`, caps), `astrolabe/CHANGELOG.md`, and `docs/fork/plans/2026-12-28-astrolabe-platform-upgrade.md` (this plan's place in the sequence).
- [ ] Regenerate `relay-events` fixtures (`UPDATE_FIXTURES=1 cargo test -p astrolabe-protocol --test relay_events_fixture`) and update the app copy if `RelayEvent` changed.
- [ ] Run the full verification plan below; record results in this file and run independent correctness and security review.

### File-level change map

| Area | Files | Change |
|---|---|---|
| Protocol | `astrolabe/crates/astrolabe-protocol/src/context.rs` (new), `src/lib.rs`, `tests/relay_events_fixture.rs`, `tests/fixtures/context-v1.json`, `tests/fixtures/context-v1-compiled.txt` | Pure types + compiler + validation + secret guard; additive operator ops and optional event; fixtures |
| Relay store | `astrolabe/crates/astrolabe-relay/src/context.rs` (new), `context_sock.rs` (new), `relay.rs`, `runtime.rs`, `migrations/context.rs` (new), `study_acp.rs` (legacy hand-off only), `sessions.rs` (env/binding fields if needed) | Store, compile log, projection, socket, delivery, migration |
| Control CLI | `astrolabe/crates/astrolabe-ctl/src/mcp.rs`, `src/main.rs` | `McpRole::Context`, six tools, tests |
| App Rust | `src/fork/astrolabe_context.rs` (new), `src/window.rs`, `src/commands.rs`, `src/fork/astrolabe_session/store.rs`/`protocol.rs` if events change | Commands, seams marked `FORK(astrolabe-context)`, event copy |
| Mods | `defaults/mods/astrolabe-memory/` (new), `defaults/mods/astrolabe-skills/` (new), `defaults/mods/astrolabe-doc/` (preview only, per Q3), `defaults/AGENTS.md` only if mod API changes | Read-only projection UI + app command calls |
| Docs | `docs/fork/CHANGES.md`, `docs/fork/capabilities.md`, `THREAT_MODEL.md`, `astrolabe/AGENTS.md`, `astrolabe/CHANGELOG.md`, this plan, platform-upgrade plan | Ledger, capability tiers, threat boundary, agent contract |

### Test and verification plan

- `cd astrolabe && cargo test --workspace --no-fail-fast` (never without `--no-fail-fast`) — all new protocol, relay, store, socket, migration, and MCP tests plus existing suites; `study_acp.rs` golden test must stay unchanged and green.
- `cd astrolabe && cargo build --workspace` before any binary-level test.
- `UPDATE_FIXTURES=1 cargo test -p astrolabe-protocol --test relay_events_fixture` only if `RelayEvent` changes; then the fixture drift test in the app (`src/fork/astrolabe_session/protocol.rs`) with the updated copy.
- Root: `just check` on macOS and the Linux sandbox for the app command seams and mod loading; `scripts/fork/seams` to confirm new seams are marked; `bun scripts/fork-mods.test.ts` and the state/mod contract tests for the new mods.
- Targeted security tests: symlink/path refusal in the store loader and pin reads; unknown schema version read-only; proposed/stale/conflicting records never in the compiled text; untrusted block rejected in the instruction segment; `context.sock` rejects non-descendant, wrong-session, bad-nonce, and any trust-bearing op; `StudyProfile::Work` exclusion at load/compile/index/export; secret guard at write and export; no test ever asserts success through a fallback.
- Determinism check: compile the same fixture twice in different processes and compare digests; CI runs the compiler test on Linux and the fork's macOS CI.
- Evidence before completion: every checklist item in Phases 1-8 records the command run and its output in this file; the plan flips to completed only after the independent review findings are dispositioned.

## Open questions and risks

- **Q1 — Context store ownership vs the workspace store.** Sibling store under `<state dir>/context/` (proposed) or a section of the workspace store's `workspace.json`. The sibling keeps the plans independent and gives memory a separate schema/lifecycle; the workspace store would give one atomically consistent snapshot. Decide before Phase 2; if merged, the `contextRefs` and activation fields move into the workspace schema.
- **Q2 — Authoring transport.** `operator.sock` request variants (proposed, consistent with `session_new`/approval authority) vs a dedicated CLI calling a local admin socket. Also whether `session_new` gains an optional `threadId` so compile scope binds to a thread at start rather than being derived from `cwd` + space.
- **Q3 — Where the compile preview lives.** A tab in `astrolabe-memory` or the Doc pane (which already renders untrusted markdown and owns the instruction-file write guard). Affects whether `astrolabe-doc` is touched at all.
- **Q4 — Skill activation default.** `manual` for everything except read-only `open` skills (proposed); or `confirm` as the default for imported skills. Needs a product call because it decides how often a person sees activation cards.
- **Q5 — Legacy `acp-study.json` retirement.** Keep read-only forever after migration, or deprecate after two releases once the memory/skills UI covers voice core, charters, memory index, and shims. Risk: an operator's existing file silently stops mattering — mitigate by an explicit UI banner and never rewriting the file.
- **Q6 — Budget numbers.** 24 KiB envelope, 40 memory records, block caps as listed. Risk: too small for large projects with many pinned instructions; measure in Phase 7 and adjust the constants with the golden fixture updated in the same PR.
- **Risk — prompt injection via accepted memory.** A person can accept an agent-proposed record that contains injected text. Mitigation: acceptance is explicit and shows provenance and the exact bytes; the record is still labelled by kind and source; the tool policy and human floor remain host-owned and unaffected.
- **Risk — stale pinned files after a repository change.** A session could receive instructions a person pinned last week while the repo now says otherwise. Mitigation: only the pinned digest is injected, the UI marks stale, and the pin record shows the pinned-at time in the compiled provenance line.
- **Risk — compile log grows.** Bounded ring and rotation like `events.jsonl`; digest-only entries keep it small; document the bound.
- **Risk — cross-plan schema churn.** The harness plan's descriptor and the threads plan's thread/message ids are still proposed; a mismatch would force a migration. Mitigation: Phase 0 confirms the shapes; the context store references ids only and stores no copies.
- **Risk — multiple harnesses in one thread.** A thread branched or continued under a different harness compiles for that adapter's capabilities; skill requirements it lacks make the skill unavailable in that turn, surfaced not silent.

## Non-goals

- No semantic/vector search, embeddings, or an external retrieval service.
- No automatic acceptance of agent-authored memory or automatic activation of instruction-level skills.
- No storage of credentials, tokens, environment variables, or keychain values in records, skills, or exports.
- No new approval authority, standing rules, human-floor changes, or grant widening from any memory/skill/context path; approvals stay on `operator.sock` with the Rust card.
- No writing to project repositories or repository instruction files from the context layer; pinning is read-only snapshotting.
- No remote or multi-node sync protocol for the context library in this plan (node scope is respected, not replicated).
- No replacement of Folio, the Doc pane, workspace artifacts, or the threads/workspace store; no removal of `acp-study.json` behavior before Q5.
- No UI in the native GPUI session pane beyond the command palette entries and existing mod surfaces; no new native view.

## Review

Not yet reviewed (plan only). Roles to use at implementation: a correctness reviewer for the compiler, ordering, and budget determinism; a security reviewer for trust classes, prompt injection labelling, path/symlink refusals, scope isolation, work profile, and the `context.sock` peer rules; an app reviewer for the `FORK(astrolabe-context)` seams and mod projection contract; a product reviewer for Q2-Q5. No reviews were run for this planning document.

## Completion evidence

None for implementation — this plan is proposed and no code was written or tested. Planning evidence only: read the repository instructions (`AGENTS.md`, `astrolabe/AGENTS.md`, the root instruction file's matched rules), `docs/fork/CHANGES.md`, `docs/fork/capabilities.md`, `docs/security.md`, `THREAT_MODEL.md`, the four sibling plans under `docs/fork/plans/2026-12-28-astrolabe-*.md` and `2026-12-25-acp-mcp-and-study-prompt-compiler.md`, and the source read for this document: `astrolabe/crates/astrolabe-relay/src/{study_acp,runtime,files,relay,sessions}.rs`, `astrolabe/crates/astrolabe-protocol/src/{lib,study_store}.rs`, `astrolabe/crates/astrolabe-ctl/src/mcp.rs`, `src/fork/astrolabe_session/mentions.rs`, and the `defaults/mods/astrolabe-{doc,folio,projects,guide}` manifests. `git rev-parse --short origin/master` reported `fe4dfadc` on the remote-tracking ref (a fetch partly failed on ref locks, so re-probe at pickup); the local checkout is behind `origin/master` and all line references were read from the local tree, with source behavior taken as `origin/master`. No builds or tests were run for this plan; the commands in "Test and verification plan" are the required evidence once implementation starts. Remaining unverified boundaries: the exact adapter flags available for `system_prompt_append`/`first_prompt_prefix` per harness, the chosen budget numbers against a real library, interactions with the threads and harness plans as those plans settle, and a real-account migration from `acp-study.json`.
