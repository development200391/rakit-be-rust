# Incident ledger

The usage report says whether the layer is alive. This says whether it pays for
itself. It is the only instrument here that measures outcome rather than access,
and it is deliberately the cheapest one to keep.

## The four buckets

When something costs real time and shared memory was, or should have been,
involved, append one row with one of these:

| bucket | meaning | what it demands |
|---|---|---|
| `prevented` | memory was read and stopped a mistake or saved a rediscovery | nothing; count it |
| `unread` | memory held the answer and nobody opened it | routing: fix the description, cue anchors, or the instruction that points at the layer |
| `missing` | memory did not hold it and should have | `promote` the verified lesson now |
| `wrong` | memory held a claim that was false or stale | `reconcile` now, and ask why it was not caught by freshness checks |

Four is the whole taxonomy. A finer one will not be filled in.

## One line, at the moment

```markdown
| 2026-01-31 | release blocked on an image variable that was empty | missing | delivery-pipeline | promoted: masking cannot carry digests between jobs |
```

Columns: date, what cost time, bucket, topic, action taken. If an entry needs a
paragraph, the paragraph belongs in a topic and the ledger keeps the pointer.

**Agents append it, not only people.** An agent that just rediscovered something
already written, or overrode a stale claim, is the cheapest possible reporter and
is present at the exact moment. Ask the owner before adding a row that assigns
blame to a person or records a commercially sensitive incident.

## What this is not

- Not a bug tracker. Only entries where the shared layer was or should have been
  the deciding factor.
- Not backfilled. Reconstructing past incidents from recollection produces
  exactly the confident, unverified history this whole layer exists to prevent.
  An empty ledger is honest; an invented one is worse than none.
- Not a scoreboard to defend. If `prevented` stays empty for months while the
  other buckets fill, that is the finding, and shrinking the layer is a valid
  response to it.

## Reading the distribution

Count buckets over a period, not individual rows.

- `unread` dominates → the knowledge is there and unreachable. Fix routing and
  re-run the routing benchmark; adding topics will make it worse.
- `missing` dominates → the layer is too thin in the areas that actually cost
  money. Promote from real work, not from a plan to be comprehensive.
- `wrong` recurs → volume has outrun verification. Reduce scope, raise the
  evidence bar, and tighten the freshness thresholds in the validator.
- `prevented` grows relative to the rest → the layer is earning its maintenance.
  This is the number that answers "is it worth it".

Ledger rows are the natural source of new benchmark questions: an incident that
happened once is a question worth routing correctly next time.
