# Rediscovery estimate

A layer that was installed yesterday has no track record, and the usual advice —
run it for a month and see — throws away evidence that already exists. Every
session that ran before the layer existed had to orient itself from scratch. The
transcripts of those sessions are still on disk.

This report asks a counterfactual: in the recent past, how often did separate
sessions each re-enter a domain that a topic now claims to cover?

Run it once after `bootstrap`, to size the opportunity before investing further.

## What it counts

For each session transcript in a window:

1. the **orientation phase** — tool invocations before the session's first write.
   Editing a file mentions its domain constantly; that is work, not orientation;
2. within that phase, invocations mentioning a term that belongs to exactly one
   topic;
3. a session counts for a topic when it crosses a hit threshold there.

The headline is **repeats**: sessions in a domain minus one. The first session in
a domain must discover it — nothing could have prevented that. Only the ones
after it could have been served by memory.

## Where the terms come from

Terms are derived from the shared memory's own front matter, so the report asks
about the coverage that actually exists rather than a hand-picked wordlist.

- `scope` entries and file names inside `verified_against` are used as-is. They
  are repository paths and real files, already precise.
- `keywords` are filtered. They are written to route a human question, not to
  fingerprint a transcript: a plain word such as "agent", "tools", or "release"
  occurs in nearly every session and would make every topic look busy. Only
  terms unlikely to appear in ordinary prose survive — paths, symbols,
  compounds, and multi-word phrases.

Two further filters run against the corpus itself, so the calibration is
reproducible rather than editorial:

- a term claimed by two topics is dropped; it cannot tell them apart;
- a term appearing in more than `-MaxTermShare` of sessions is dropped; it
  describes the repository, not a topic.

Run with `-ShowTerms`. A row is only as trustworthy as the fingerprint behind it,
and a topic reduced to one generic term should be read as noise.

## Privacy boundary

The same line as the usage report, and it matters more here because this scans
term matches across transcript bodies rather than a single marker.

Session transcripts are a record of behaviour, so reading them is allowed where
reading another client's memory store is not. Output is counts, topic names, and
terms taken from your own front matter. **No transcript content is emitted.**

## Reading the result

- **Repeats, not sessions.** Ten sessions in one domain is not ten preventable
  events; it is at most nine.
- **Median hits.** A domain entered briefly is weak evidence. A domain entered
  with a long orienting phase, repeatedly, is the case worth reviewing.
- **Topics with no fingerprint.** Process and agreement topics own no path and no
  symbol, so this method cannot see them. They are reported separately as
  unjudged, never as unused — those are different claims.
- **Terms dropped as too common.** A topic scoped to a directory the whole team
  touches cannot be evaluated this way. That is a limit of the measurement, not
  a verdict on the topic.

## What this is not

It is an upper bound on opportunity, not a count of prevented work. Working in a
domain is not the same as rediscovering it: an agent may have entered with full
context, or been doing something the topic never covered.

**Never copy these numbers into the incident ledger.** The ledger records what an
agent witnessed while it happened. Filling it from inference produces exactly the
confident, unearned history this layer exists to prevent — and a ledger nobody
can trust is worse than an empty one.

The honest use is triage: review the topics with the most repeats first, confirm
by hand that the sessions were really orienting, and let that decide where the
next topic or the next depth goes.
