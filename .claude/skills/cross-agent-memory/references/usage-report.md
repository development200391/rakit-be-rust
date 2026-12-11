# Usage report

Benchmarks measure the layer under test conditions. This measures whether real
sessions touch it at all, using data both harnesses already write to disk.

Run it as part of `audit`, on a schedule you will actually keep.

## Why this comes before any benchmark

A shared layer is not injected into context. Repository instructions tell the
agent to read the index before non-trivial work, and the agent complies or does
not. Everything else — routing quality, decision effect, topic depth — is
downstream of that single behaviour.

So measure it first. If real sessions rarely open the layer, better topics will
not help; the instruction, its placement, or the layer's perceived value is the
problem.

## What it counts

Per session transcript, within a time window:

- whether the shared memory was opened at all;
- how far into the session the first access happened;
- reads versus writes, so maintenance cost is visible next to use;
- which topics were reached, and which were never reached;
- for topics declaring `scope`, commits touching those paths since
  `last_verified`.

## Privacy boundary

The report reads session transcripts, which are a record of behaviour. It never
opens a native-memory store: those hold another client's beliefs, and consuming
them as authority is exactly what the shared layer exists to avoid.

Transcripts contain everything a session saw, including pasted secrets and
customer data. The line is not "do not read" but **"do not emit"**: output is
counts, topic names, file names, and timestamps. Nothing derived from transcript
content should reach a commit, a pull request, or an artifact without explicit
per-item review.

## Reading the result

- **Share of sessions that opened memory.** The headline number. Interpret it
  against how many sessions actually needed prior project context; a week of
  small fixes will legitimately score low.
- **Position of first access.** Late first access means the agent worked for a
  while before orienting. That is a routing or instruction-placement problem,
  not a content problem.
- **Reads versus writes.** A layer that is written more than it is read is a
  cache nobody hits. Sessions that authored memory should be excluded before
  reading this ratio, or they will flatter it.
- **Never-reached topics.** Candidates for `retire`, but check first whether the
  topic covers work that simply did not occur in the window.
- **Verification age against churn.** A topic whose `scope` saw many commits
  since its `last_verified` is probably stating something that is no longer
  true. This is the strongest early warning the report produces, because stale
  confidence is worse than a gap.

## Decide the kill criteria before you collect data

Write these down first, or sunk cost will decide for you:

- memory is opened in only a small minority of context-dependent sessions over a
  full month → the layer is decoration; cut it back to a thin index;
- writes exceed reads on a steady basis → maintenance is not being repaid;
- topics are reached but decisions do not change and time is not saved → keep it
  as documentation, stop investing in structure;
- stale-claim incidents recur → reduce volume and raise the verification bar
  rather than adding topics.

## Limits worth stating with any number

Attribution is weak: sessions differ, and no two are the same task. Read trends,
not single values. Access is not value — an agent can open a topic and ignore
it, which is why an incident ledger, recording whether memory prevented,
contained, missed, or misled, is worth more than the access count once the
layer is confirmed alive.
