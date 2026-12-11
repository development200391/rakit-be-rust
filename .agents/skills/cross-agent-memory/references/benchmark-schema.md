# Routing benchmark

Measure retrieval before buying infrastructure. This benchmark scores whether
deterministic routing reaches the topic that actually holds the answer, so a
lexical, vector, or graph layer is adopted only against measured failures.

## What it does and does not measure

It evaluates the retrieval substrate: index descriptions, cue anchors, topic
bodies, and a rebuildable BM25 index. No model is in the loop, so results are
identical on every harness and reproducible on every run.

It does not measure answer quality, reasoning, or whether an agent chose to read
the topic it was given. Those need a model-in-the-loop layer on top and vary by
harness. Treat a good score here as a necessary condition, not a sufficient one.

## Question set

Default location: `<memory root>/benchmark/questions.json`. JSON so that every
runner parses it without a dependency.

```json
[
  {
    "id": "deploy-image-vars-empty",
    "kind": "routing",
    "question": "Why do the image reference variables arrive empty during deploy?",
    "expect_topics": ["delivery-pipeline"]
  },
  {
    "id": "retired-approach-still-cited",
    "kind": "correction",
    "question": "Which helper does the agent use to calculate a bundle discount?",
    "expect_topics": ["ai-assistant"],
    "must_contain": ["no such tool"]
  },
  {
    "id": "current-account-count",
    "kind": "abstention",
    "question": "How many accounts exist right now?",
    "expect_topics": []
  }
]
```

Fields:

- `id`: stable identifier; used in miss reports.
- `question`: the question as a real agent would phrase it, in the language your
  topics are written in.
- `expect_topics`: topic `name` values that contain the answer. An **empty array
  means the answer must not be in shared memory** and the correct behaviour is to
  check live evidence.
- `must_contain`: optional strings that must appear in a retrieved topic. Use it
  to prove a correction is reachable, not just the topic.
- `kind`: free-form label for reporting (`routing`, `correction`, `abstention`).

Write questions from real work: incidents that cost time, decisions that were
questioned twice, and beliefs that turned out wrong. A benchmark built from
questions your memory already answers well measures nothing.

## Include abstention questions

Without them, every metric rewards adding more memory. Abstention questions are
volatile facts you deliberately excluded: current counts, live status, deployed
revisions. They are how the benchmark detects a layer that has started to bluff.

## Reading the result

```text
configuration        recall@1  recall@3     mrr  score:ans  abstain   corrections
index                   0.640     0.840   0.735       3.10     1.60          2/3
index+cues              0.760     0.920   0.833       3.90     1.70          3/3
index+cues+body         0.880     1.000   0.925      12.40     6.80          3/3
bm25                    0.800     0.960   0.869       6.10     3.20          3/3
```

- `recall@1` / `recall@K`: share of answerable questions whose expected topic is
  ranked first, or within the top K.
- `mrr`: mean reciprocal rank; sensitive to near-misses that recall hides.
- `score:ans` versus `abstain`: mean top-1 score on answerable versus abstention
  questions. **If these do not separate, deterministic routing cannot abstain**
  and will confidently return a topic for a question memory should not answer.
  That gap, not recall, is usually the first real argument for a better index.
- `corrections`: how often a required correction string was actually reachable.
- Misses are listed by `id` for the best configuration, because those are the
  questions a new retrieval layer would have to fix in order to earn its cost.

Compare configurations rather than chasing an absolute number. Useful readings:

- `index` already high: descriptions carry the routing load; keep them precise.
- `index+cues` clearly better than `index`: cue anchors earn their maintenance.
- only `bm25` or `index+cues+body` acceptable: routing metadata is too vague, and
  the cheap fix is better descriptions, not a vector database.
- every configuration missing the same questions: the knowledge is absent,
  split across topics, or phrased nothing like the question. Fix the memory
  first; retrieval cannot recover knowledge that was never promoted.

## Run

```powershell
pwsh -NoProfile -File `
  .agents/skills/cross-agent-memory/scripts/run-benchmark.ps1
```

On Windows PowerShell 5.1, use `powershell -ExecutionPolicy Bypass` instead of
`pwsh -NoProfile`. Add `-AsJson` for machine-readable output, `-TopK` to change
the window, and `-MinRecallAtK` to fail a CI job when the best configuration
regresses below an agreed floor. There is no default floor: pick one from your
own measured baseline instead of an invented number.

## Maintenance

Extend the set when a question you could not answer costs real time, when a
belief is corrected, or when a new domain is promoted. Keep the set in the
repository next to the memory it measures, and treat a dropping score as a
memory defect rather than a benchmark defect.
