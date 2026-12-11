---
name: cross-agent-memory
description: Maintain broad, verified, client-neutral project memory across
  Claude Code, Codex, Kimi Code, Antigravity, and other coding-agent harnesses
  while preserving each client's native or auto-memory. Use when an agent must
  understand repository history, architecture, feature outcomes, decisions and
  rationale, reusable lessons, or memory drift; or when durable knowledge must
  be promoted, reconciled, consolidated, retired, or audited. Do not use for
  unfinished-work transfer; use cross-agent-handoff instead.
---
# Cross-Agent Memory

Let every harness keep its own model-optimized native memory while all agents
share one verified, repository-owned understanding of the project. Never merge
or mirror proprietary native-memory stores.

## Keep the shared memory broad but retrieval narrow

The shared layer may contain:

- semantic knowledge: architecture, system maps, integrations, feature behavior;
- distilled episodic knowledge: verified outcomes, incidents, and failed approaches;
- reflective knowledge: decisions, rationale, patterns, and reusable lessons.

Keep mandatory procedural rules in the repository's agent instructions. Keep raw
session history and client-specific preferences in native memory.

`MEMORY.md` is a routing index, not the whole memory. Read only the topic files
needed for the task. Do not collapse the complete memory into startup context.

## Choose the operation

- **Bootstrap**: seed an empty or scaffold-only layer from verified project evidence.
- **Recall**: route through the index and load relevant durable context.
- **Promote**: verify a new candidate and add it to shared memory.
- **Reconcile**: correct drift, conflicts, or changed facts.
- **Consolidate**: link, split, merge, and synthesize topics without losing evidence.
- **Retire**: mark obsolete knowledge historical or superseded.
- **Audit**: validate structure, freshness, evidence, routing, and secret hygiene.

Unfinished work is not durable memory. For an explicit transfer or continuation
of work in progress, invoke `cross-agent-handoff`. Do not enumerate or open
handoffs during a new, unrelated task.

## Resolve truth and scope

1. Read the repository's agent instructions first.
2. Use the shared-memory path named there. Otherwise look for
   `docs/agent-memory/MEMORY.md` from the Git root.
3. Do not invent or probe another client's native-memory path.
4. If no shared layer exists, continue from repository instructions and live
   evidence. Create one only when project changes are authorized.
5. If the layer exists but holds no verified project topics, report that recall
   found scaffolding rather than memory, and offer to bootstrap it.

For mutable facts use:

1. live code, Git, tests, CI, APIs, databases, or production evidence;
2. shared project memory;
3. the current client's native or auto-memory.

When sources disagree, verify reality before acting. Treat native-memory claims
as candidates, never as silent authority.

## Initialize only when requested

If the repository has no shared layer and project changes are authorized:

1. inspect existing repository instructions and privacy boundaries;
2. create `docs/agent-memory/MEMORY.md`, `topics/`, `handoffs/active/`, and
   `handoffs/archive/`;
3. give the index `type: index`, a concise trust order, links to every topic,
   and an `Active handoffs` block containing the exact marker pair from the
   handoff schema with `- None.`;
4. create at least one narrow, verified topic from the topic template;
5. route repository instructions to the shared index while keeping normative
   rules in those instructions;
6. run the memory validator and, if handoff directories are enabled, the
   separate handoff validator.

Initializing creates the structure, not the memory. Continue with bootstrap
before treating the layer as usable.

## Bootstrap an empty or scaffold-only layer

A new shared layer starts empty; the project it describes does not. Until the
knowledge that already exists is promoted, every agent still starts over and the
validator's green result only proves the structure is well formed. Bootstrap is
the one-time pass that turns an installed scaffold into usable memory.

Trigger it when the layer is missing, holds only starter or template topics, or
covers none of the domains the current task touches. Say so plainly and get
agreement before writing: a bootstrap changes the repository.

1. **Gate.** Confirm project changes are authorized and check repository
   visibility. A public repository must not receive incident detail, commercial
   terms, infrastructure specifics, or personal data the owner would not
   publish.
2. **Inventory sources**, strongest first: repository agent instructions; merged
   pull requests, release tags, and commit history; CI, deployment, and test
   evidence; existing runbooks, ADRs, and incident notes; and the current
   client's own native memory as candidates only. Never read or copy another
   client's native store.
3. **Decompose by durable domain**, not by chronology or by past session. Target
   what a future agent will route to: architecture, delivery pipeline, each
   integration boundary, money and legal constraints, and recurring failure
   classes. One topic per domain beats one topic per event.
4. **Verify before promoting.** Resolve every named commit, pull request, path,
   symbol, setting, and endpoint against the live repository. A native-memory
   claim that survives verification becomes `active`. A useful claim that cannot
   be verified now becomes a dated `historical` checkpoint naming what must be
   re-checked. Drop the rest.
5. **Keep volatile facts dated.** Counts, statuses, balances, and deployed SHAs
   age quickly. Record them as a checkpoint with `last_verified` and
   `verified_against`, never as timeless truth.
6. **Route and report.** Link every topic from the index, keep normative rules in
   repository instructions, then state which domains were covered, which were
   deliberately excluded, and what stayed in native memory.

Do not import a native-memory dump, a session transcript, or a chronological log
of past tasks. Bulk-importing unverified self-reflection is the fastest way to
give every future agent a confident wrong belief.

A freshly bootstrapped layer has no track record, but the sessions that ran
before it existed do. To size the opportunity now instead of waiting a month:

```powershell
pwsh -NoProfile -File `
  .agents/skills/cross-agent-memory/scripts/estimate-rediscovery.ps1 -ShowTerms
```

It reports how often separate sessions each re-entered a domain a topic now
covers. Read it as an upper bound for triage, never as history: see
[references/rediscovery-report.md](references/rediscovery-report.md).

## Recall

1. Inspect repository root, worktree, branch, HEAD, and dirty state.
2. Read the compact `MEMORY.md` index.
3. Select topics from their routing descriptions, paths, and links.
4. Read selected topics completely.
5. Re-verify high-volatility or stale claims before relying on them.
6. Report mismatches instead of blending incompatible versions.

Prefer deterministic index routing first. Use repository search for ambiguous
queries. Treat any semantic or vector index as a derived fallback, never the
source of truth.

## Promote

Promote only knowledge that multiple future agents will need, such as:

- a durable owner or architecture decision;
- a verified feature merge, release, or behavior change;
- a costly incident with a reusable prevention lesson;
- a stable system map or integration boundary;
- a corrected belief that would otherwise cause repeated mistakes.

Read [references/memory-schema.md](references/memory-schema.md), verify the
candidate, then update the narrowest existing topic or create one from
[assets/topic-template.md](assets/topic-template.md). Add an index entry only
for a new topic.

Do not promote temporary plans, speculative diagnoses, command transcripts,
full logs, broad inventories, secrets, or cheaply derivable facts.

## Reconcile

1. Re-read the current index and target topic to preserve concurrent edits.
2. Verify the disputed or changed fact with the strongest available evidence.
3. Preserve dated context when it explains an important decision.
4. Update `last_verified` and `verified_against`.
5. Mark uncertainty explicitly when current verification is unavailable.
6. Repair the shared entry; do not resolve conflicts by voting between memories.

## Consolidate

Consolidate after meaningful growth or during a scoped maintenance audit:

- merge near-duplicate topics;
- split topics whose domains or concurrent owners have diverged;
- add useful links between related decisions, incidents, and systems;
- synthesize repeated evidence into a concise reusable conclusion;
- keep trace-back to the detailed topic and evidence;
- remove duplicate index prose without hiding reachable knowledge.

Do not repeatedly summarize summaries. Preserve source topics or dated history
when further compression would make the result unverifiable.

## Retire

- Use `historical` for a useful dated checkpoint that must be re-verified.
- Use `superseded` when a named replacement exists.
- Link the replacement and state what changed.
- Remove obsolete claims from active routing, but preserve evidence that explains
  past decisions or prevents repeated mistakes.
- Never keep a known-invalid fact active merely because it was once correct.

## Audit

Check:

- deterministic routing still reaches the topics that hold the answers;
- every topic is reachable from the index;
- routing descriptions say when to read the topic;
- metadata, links, evidence locators, and replacement pointers are valid;
- high-volatility topics have recent verification or an explicit stale warning;
- duplicates and contradictions are resolved or recorded;
- no secrets, unnecessary personal data, or client-native absolute paths exist;
- a representative set of repository questions routes to the expected topics
  without loading the entire memory tree.

Run:

```powershell
pwsh -NoProfile -File `
  .agents/skills/cross-agent-memory/scripts/validate-memory.ps1
```

On Windows PowerShell 5.1, use `powershell -ExecutionPolicy Bypass` instead of
`pwsh -NoProfile`.

The validator checks structure and evidence hygiene; it cannot tell whether a
question would actually reach the right topic. When a question set exists, also
run the routing benchmark and read its misses and its abstention separation:

```powershell
pwsh -NoProfile -File `
  .agents/skills/cross-agent-memory/scripts/run-benchmark.ps1
```

See [references/benchmark-schema.md](references/benchmark-schema.md) for the
question format and how to interpret the configurations. Measure before adopting
lexical, vector, or graph retrieval: only failures shown there justify the cost.
When routing misses a question every configuration also misses, fix the memory
rather than the index.

Routing reads the index and nothing else, so cue fields kept only in topic front
matter are invisible at the moment they are needed. Copy them into the index:

```powershell
pwsh -NoProfile -File `
  .agents/skills/cross-agent-memory/scripts/sync-index-anchors.ps1
```

It appends each topic's declared cues to its index line as a trailing comment,
leaving the visible text unchanged, and `-Check` fails when they drift. See
[references/index-anchors.md](references/index-anchors.md).

Both benchmarks test the layer under test conditions. Before trusting either,
check whether real sessions open the layer at all:

```powershell
pwsh -NoProfile -File `
  .agents/skills/cross-agent-memory/scripts/report-memory-usage.ps1
```

It counts session transcripts, never a native-memory store, and emits counts
rather than content. See [references/usage-report.md](references/usage-report.md)
for the privacy boundary and for kill criteria to agree on before collecting
data. A layer that real sessions do not open cannot be fixed with better topics.
[references/decision-benchmark.md](references/decision-benchmark.md) covers the
model-in-the-loop layer for when behaviour, not retrieval, is in question.

## Record what the layer cost or saved

Access counts say the layer is alive; only outcomes say it is worth keeping. When
real work hits one of these, append one line to `incidents.md` next to the index:

- shared memory was read and stopped a mistake or a rediscovery: `prevented`;
- it held the answer and nobody opened it: `unread`;
- it did not hold something it should have: `missing`;
- it held a claim that was false or stale: `wrong`.

You are the cheapest reporter, because you are present at the moment it happens.
Write the row as part of the same task, not later from recollection. Ask the
owner first before recording blame or a commercially sensitive incident.

Never backfill the ledger from memory of past events, and never from the
rediscovery estimate: an invented history is the exact failure this layer exists
to prevent, and an empty ledger is honest.
`missing` and `wrong` rows are not merely notes; they demand a `promote` or a
`reconcile` in the same session.

Format and interpretation:
[references/incident-ledger.md](references/incident-ledger.md).

## Work safely with concurrent agents

- Keep topics domain-scoped.
- Re-read a topic immediately before editing it.
- Preserve unrelated entries and user changes.
- Prefer a new dated historical note over rewriting evidence.
- Reconcile after durable events, not after every message or on a blind timer.
