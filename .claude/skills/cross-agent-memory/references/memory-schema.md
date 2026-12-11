# Shared memory schema

Use this schema for repository-owned, client-neutral project memory.

## Two-layer memory model

Keep every supported harness's native or auto-memory enabled when privacy and
organization policy allow it. Native memory remains client-specific and may use
proprietary formats, consolidation, retrieval, and context selection.

The shared Git layer does not mirror those stores. It is the reviewed consensus
that every agent system can read: verified repository knowledge, decisions and
rationale, feature history, system maps, recurring gotchas, outcomes, and
working agreements. Treat native-memory claims as candidates until live
evidence confirms them.

## Layout

```text
docs/agent-memory/
  MEMORY.md
  topics/
    <domain>.md
  handoffs/
    active/
    archive/
```

`MEMORY.md` is a compact routing index. It explains how to use the layer and
links to every topic with a one-sentence description. It does not contain the
full facts from those topics.

Use one topic per durable domain, decision family, reusable pattern, or gotcha
family. Split a topic when unrelated agents would otherwise collide in the same
file. Merge or supersede duplicate topics instead of creating near-copies.

## Memory classes

Shared topics may preserve:

- **semantic knowledge**: architecture, system maps, integrations, verified
  feature behavior, and stable project facts;
- **distilled episodic knowledge**: verified feature outcomes, incidents, and
  failed approaches that prevent repeated work;
- **reflective knowledge**: decisions, rationale, patterns, and reusable lessons.

Keep mandatory procedural rules in repository agent instructions. Keep raw
sessions, transient observations, and client-specific preferences in native
memory. A distilled incident or feature outcome is useful; a transcript is not.

## Retrieval hierarchy

Use deterministic routing first:

1. repository agent instructions;
2. the compact `MEMORY.md` index;
3. topic descriptions, optional scope metadata, and explicit links;
4. repository text search for ambiguous wording;
5. optional semantic or vector retrieval as a derived fallback.

Markdown and Git remain the source of truth. Search indexes, embeddings, graphs,
and caches must be rebuildable from the checked-in files and must never silently
rewrite them.

## Topic metadata

Every topic starts with:

```yaml
---
name: concise-hyphenated-name
description: "What this topic contains and when an agent should read it"
type: project
status: active
volatility: medium
last_verified: 2026-01-31
verified_against: "git:<sha>:path; test:<command>; owner decision:<date>"
# Optional scalar routing fields:
scope: "src/payments; docs/checkout"
keywords: "payments, checkout, idempotency"
superseded_by: "replacement-topic-name"
---
```

Fields:

- `name`: unique topic identifier; match the file name.
- `description`: routing text, not a generic title.
- `type`: `project`, `pattern`, `gotcha`, `decision`, or `reference`.
- `status`: `active`, `historical`, or `superseded`.
- `volatility`: `low`, `medium`, or `high`.
- `last_verified`: date of the latest real verification, in `YYYY-MM-DD`.
- `verified_against`: concise evidence locator. Never include credentials or
  sensitive output.
- `scope`: optional semicolon-separated project paths or domains.
- `keywords`: optional retrieval vocabulary when the description is insufficient.
- `superseded_by`: required when `status` is `superseded`; name an existing topic.

Use `historical` when preserving a dated checkpoint that is useful but must not
be treated as current. Name the checkpoint date in the body and state what must
be re-verified. Use `superseded` only when the replacement is identified.

## Topic content

Prefer these sections when they add value:

- `## Current durable knowledge`
- `## Why this exists`
- `## How to apply`
- `## Verification`
- `## Superseded or historical context`
- `## Related`

Write conclusions and their evidence, not a conversation recap. Keep exact
commands only when the command itself is a reusable operational procedure.
Record failure modes when they prevent repeating an expensive mistake.

## Lifecycle

- **Bootstrap** an empty or scaffold-only layer from verified project evidence,
  treating client-native memory as a candidate source rather than an import.
- **Promote** verified new knowledge into the narrowest durable topic.
- **Reconcile** changed or conflicting claims against live evidence.
- **Consolidate** duplicates and related observations without summarizing away
  trace-back.
- **Retire** obsolete knowledge as `historical` or `superseded`.
- **Audit** routing, evidence, freshness, replacement links, and secret hygiene.

Do not store:

- facts directly and cheaply derivable from current code;
- temporary work-in-progress state;
- speculative diagnoses presented as facts;
- full logs, transcripts, or broad file inventories;
- secrets, tokens, credentials, private keys, or unnecessary personal data;
- absolute paths to a client's native-memory directory.

If a fact comes from client-native memory, treat it as a candidate. Verify it
against live evidence before marking it active. If verification is unavailable
but the checkpoint is still useful, mark the topic or entry historical and say
that it is memory-derived.

## Normative rules versus memory

Repository instructions contain rules. Shared memory contains context, history,
decisions, and lessons. When a lesson becomes a rule every agent must obey, move
the concise rule to the repository instructions and leave the rationale in the
topic. Do not maintain two divergent copies of the rule.

## Index entry

Use a standard Markdown link so validation can resolve it:

```markdown
- [Concise label](topics/concise-hyphenated-name.md) — when to read it.
```

Keep the index proportional to the number of topics. Do not impose a fixed line
or byte limit; split it only when routing becomes harder than reading it.

For active unfinished work, the index may contain pointers managed by the
separate `cross-agent-handoff` skill. Those pointers are routing state, not
durable topic content.
