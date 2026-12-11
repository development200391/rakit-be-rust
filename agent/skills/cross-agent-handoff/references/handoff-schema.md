# Handoff schema

A handoff transfers an unfinished feature between agent systems. It is a
verified snapshot, not durable project memory and not authority for external
actions. It belongs to the optional `cross-agent-handoff` workflow, not normal
shared-memory recall. A new unrelated task must not enumerate or open handoffs.

## Location and identity

Create active handoffs at:

```text
docs/agent-memory/handoffs/active/<timestamp>-<slug>.md
```

Archive them without deleting history:

```text
docs/agent-memory/handoffs/archive/<timestamp>-<slug>.md
```

Use one file per feature or tightly coupled change. The frontmatter `id` must
match the file name.

Every active handoff must also have one pointer in the shared index:

```markdown
## Active handoffs

<!-- cross-agent-handoffs:start -->
- [20260131-142500-feature-slug](handoffs/active/20260131-142500-feature-slug.md) - unfinished outcome; target: `claude-code`; branch: `feature/branch`.
<!-- cross-agent-handoffs:end -->
```

When no handoffs are active, keep the marker block and write `- None.` between
the markers. The markers are machine-managed by the handoff scripts. Archived
handoffs are intentionally absent from this startup pointer block.

## Required metadata

```yaml
---
id: 20260131-142500-feature-slug
status: active
source_agent: codex
target_agent: claude-code
created_at: 2026-01-31T14:25:00Z
updated_at: 2026-01-31T14:25:00Z
repository: repository-name
worktree: '/absolute/path/to/exact-worktree'
branch: feature/branch
base_sha: 40-character-commit
head_sha: 40-character-commit
dirty: true
---
```

Active-directory statuses are `active`, `paused`, or `blocked`. Archive
statuses are `closed` or `superseded`.

A superseded handoff must add the replacement identity:

```yaml
superseded_by: 20260201-090000-replacement-feature
```

`base_sha` is the merge base with the explicitly chosen base ref when possible.
`head_sha` is the exact commit checked out when the handoff is prepared.
`dirty: true` means the snapshot also depends on uncommitted state.

## Required body

Use every heading from the handoff template:

- `Goal`
- `Scope and ownership`
- `Completed`
- `Changed files`
- `Verification evidence`
- `Not verified`
- `Failed attempts`
- `Decisions and assumptions`
- `External state and permissions`
- `Blockers`
- `Next safe action`
- `References`

Distinguish evidence levels. A unit test is not browser UAT, a green CI run is
not deployment, and deployment is not proof that a user workflow works.

Record failed attempts only when they save the next agent from repeating useful
but unsuccessful work. Record external state as observed, and separately state
which mutation still needs user authority.

## Transfer mechanics

For a client switch on the same machine, prefer the exact recorded worktree so
both clients see the same uncommitted files. A handoff file does not copy those
files to another worktree.

For another worktree or machine:

1. transfer committed changes through the approved Git workflow, or create an
   explicitly scoped patch or bundle;
2. record the exact transferred commit or artifact;
3. verify the target worktree before continuing.

Never reset, clean, checkout, stash, push, deploy, or delete merely because the
handoff mentions those actions.

## Lifecycle

1. Create the draft and active index pointer with `new-handoff.ps1`.
2. Replace every transfer placeholder with evidence or an explicit `None`.
3. Validate with `validate-handoffs.ps1`.
4. The target agent reconciles the live worktree and updates the snapshot.
5. On completion, use `cross-agent-memory` to promote only durable lessons.
6. Run `close-handoff.ps1` to mark the handoff `closed` or `superseded`, move
   it to the archive, and remove its active pointer.

The handoff validator is independent from the durable-memory validator. Run
both after a closure that also promotes shared knowledge.
