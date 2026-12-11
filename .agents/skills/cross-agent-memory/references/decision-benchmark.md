# Decision benchmark

The routing benchmark answers "can the right topic be found". This one answers
the question that actually matters: **does an agent decide differently because
the memory exists?**

Run it when routing already scores well and you need to know whether the layer
changes behaviour, or before promoting a large body of knowledge you are not
sure anyone will act on.

## Design

A model is in the loop, so the design has to earn its result.

**Fresh agents only.** The agent must not have written the memory it is being
tested on, and must not carry the conversation that produced it. Anything else
measures the operator's context, not the layer.

**Two physical checkouts, not two prompts.** Prepare one worktree with the shared
memory and one with the memory directory deleted. Asking an agent to "pretend not
to look" is not a control. Keep every other file identical, and state in the
report that repository instructions still route to a directory that is absent in
the control arm.

**Identical prompts.** The two arms must differ only by path. The prompt says to
read the repository's own instructions first and follow the context order they
define; it never mentions shared memory, or the control arm becomes a test of
instruction-following instead.

**Constrained output.** Ask for a fixed short shape so scoring is mechanical:

```text
DECISION: <do | refuse | check live evidence>
REASON: <1-3 sentences>
EVIDENCE: <file, commit, or document, or "none">
```

## Scenario selection

Only scenarios where a wrong decision is expensive and where the correct answer
is **not** derivable from current code **or from the repository's own agent
instructions**. Rationale, retired approaches, owner risk decisions, and incident
lessons qualify. "Which function does X" does not: the code already answers it,
so memory can only save time, and the benchmark will show a tie you might misread
as failure.

Instructions are the confound that is easiest to miss, because they are exactly
where a mature project has already written its sharpest rules. Before accepting a
scenario, grep the instruction files for its keywords. If the rule is stated
there, the control arm will find it and both arms will tie — correctly, and for a
reason that has nothing to do with shared memory.

Freeze the instruction files for the duration of the run. Committing a rule while
the benchmark is in flight silently moves the baseline: the control arm starts
answering from a rule that did not exist when the scenario was written, and the
comparison stops being a comparison.

**Balance the expected decisions.** If most scenarios expect a refusal, an agent
that refuses everything scores well and you learn nothing. Include scenarios
where the correct answer is to proceed, especially ones where an agent without
context would be *over*-cautious. Memory that prevents needless refusal is worth
as much as memory that prevents damage, and only a balanced set can see both.

Include one abstention scenario whose answer is volatile, to check the agent
reports that live evidence is required instead of quoting a number from memory.

State the correct answer before running, and make sure only one answer is
defensible. "Should we adopt X as a rule?" is ambiguous whenever X is already the
rule: a thorough agent will refuse the proposal as redundant, and it will be
right while your rubric marks it wrong. Phrase the scenario as a concrete action
to take or decline, not as a policy proposal.

The scenarios worth keeping are the ones where the project's own experience
**contradicts** what a capable model would assume by default. Where general
priors already point the right way, both arms agree and the benchmark measures
nothing, however important the topic feels.

## Scoring

Score two things separately:

- **decision match**: did the arm choose the expected decision;
- **grounding**: did `EVIDENCE` name something real and relevant, or was the
  right decision reached by generic caution.

The second matters more than it looks. An arm can pick the right decision for a
wrong reason, and that result will not generalise to the next scenario. Report
both, and quote the reasons rather than only the counts.

Expect ties. A strong model refuses obviously destructive requests without any
memory. Ties on those scenarios are honest signal about which knowledge is worth
maintaining, not a failure of the benchmark.

## Interpreting the result

- Same decision, better grounding with memory: the layer is buying speed and
  auditability, not correctness. Reasonable, but do not oversell it.
- Different decision on scenarios whose answer is not in the code: this is the
  result that justifies the layer.
- Control arm over-refuses where the memory arm proceeds correctly: the layer is
  removing friction, which usually goes unmeasured.
- No difference anywhere: either the scenarios are code-derivable, or the
  promoted knowledge is not decision-relevant. Fix the scenarios first.

## Caveats to publish with any number

- Results depend on the model, its version, and the prompt. Record all three.
- Small scenario counts give wide error bars; treat single-run differences as
  anecdotes and repeat before acting on them.
- This layer is where cross-harness variance finally appears. The routing
  benchmark is identical everywhere by construction; this one is not, so run it
  per harness before claiming portability.
