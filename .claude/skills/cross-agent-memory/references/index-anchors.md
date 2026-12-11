# Index anchors

Routing happens in the index. An agent deciding which topics to read has the
index and nothing else — a topic's front matter becomes visible only after the
file is already open, by which point the decision has been made.

So `keywords`, `scope`, `aliases`, and `entities` are invisible exactly when they
would help. `sync-index-anchors.ps1` copies them into the index line as a
trailing HTML comment. The visible text stays as written; the anchor is plain
text to whatever reads the file.

```
- [Delivery pipeline](topics/delivery-pipeline.md) - read before touching CI or a release. <!-- cues: CI, release, runner, manifest, blue-green -->
```

Re-running replaces the comment in place, so the operation is idempotent.
`-Check` writes nothing and exits non-zero when an anchor has drifted from its
topic, which makes it usable as a validation step.

## What it changed here

On a 46-question set, moving the existing cue fields into the index line:

| configuration | recall@1 | recall@3 | MRR | corrections |
| --- | --- | --- | --- | --- |
| index, before | 0.375 | 0.550 | 0.468 | 3/3 |
| index, after | 0.575 | 0.650 | 0.625 | 3/3 |

Four questions started routing correctly and none regressed. Nothing was written
that the topics had not already declared; the content was the same, only its
location changed.

One caveat worth repeating from the benchmark's own warning: the first attempt
lost a correction question, because a topic that gained anchors outranked one
that had not declared a matching cue. The fix was to add a truthful missing
keyword to the losing topic, not to weaken the anchors. Always read the miss
list, not only the averages.

## Extraction was tried and rejected

The obvious next step is to generate anchors instead of relocating them: pull
distinctive terms out of each topic's code spans, bold text, and headings. That
was implemented and measured, and it produced no effect at all — identical
recall, identical MRR, identical miss list, with anchors on and off.

The reason is visible in one number. The extracted anchors contributed 118
distinct stems; the question set contained 311; they shared **one**. Topic bodies
are written in the vocabulary of answers — file paths, symbols, settings — while
questions arrive in the vocabulary of symptoms: "the numbers stopped matching",
"deploy fails on empty variables".

Hand-written keywords work precisely because they are already phrased the second
way. That is judgement about how a topic will be looked for, and extraction from
the body cannot reconstruct it.

Do not retry extraction without solving that mismatch. Anchors would have to be
*generated as likely questions* rather than *lifted from the text*, which needs a
model in the loop and a benchmark run to justify it.

## When a topic has no cue fields

The report lists them. Routing then sees only the index line and the description,
which is often enough for a narrow topic and rarely enough for a broad one.

Adding a cue word is a content decision, not a formatting one. It must be true of
the topic, and it must not duplicate a term another topic owns — two topics
claiming the same cue can no longer be told apart, and the benchmark will show it
as a new miss somewhere unrelated.
