# Copy eval plan: does the ux-copy skill beat a plain prompt?

Bead `pico-link-e6sa`. Spec only, not run. Source of the design: `.research/findings/2026-12-15-llm-writing-quality.md` section 8. Artifacts under test: `.claude/skills/ux-copy/SKILL.md` and `.claude/agents/copy-editor.md`.

## Inputs

- Held-out strings S1 to S10 from section 5 of the writing-quality finding, verbatim. The skill's examples don't use them. If a later edit puts one in the skill, drop that string from scoring.
- A fact note per string, two lines: what the code does, and which facts must survive. S3, S9 and S10 need an engineer to confirm the behaviour first (S3: "18-bit screen" means which boards; S9: what Buffer and LDAC min do; S10: what each fault counter counts). Until confirmed, mark their notes "unverified" and score them for fact preservation only against the original wording.
- Store as `.research/eval/copy/inputs.json`: `[{id, where, original, fact_note, must_keep: [..]}]`.

## Arms

All arms use claude-sonnet-5-5 and one string per call, so strings don't influence each other.

| Arm | Prompt |
|---|---|
| A baseline | "Rewrite this UI string to be clearer." plus the string and fact note. |
| B rules only | A plus the Rules and Avoid sections of the skill, no Examples, no Self-check. |
| C full skill | The whole SKILL.md text in the prompt, plus the string and fact note. |
| D reviewer | The C output passed to the `copy-editor` agent with the original and fact note. D's After is scored. |
| H human reference | The hand-written drafts in section 5 of the finding (or Andreas's own, if he writes 2 or 3). Reference only, not independent. |

Add an Opus arm only if B and C rank within noise of each other and the gap to D looks like a model effect.

## Running each arm

Use fresh agents, not the main thread. Each call returns only the rewritten string.

- A, B, C: one `general-purpose` agent per string, model set to `sonnet`. The prompt contains the arm's instruction block and the input. For B and C, paste the skill text (or the cut-down version) into the user message rather than relying on auto-loading, so the arm is exactly what's stated. The agent must not read the repo.
- D: one `copy-editor` dispatch per string, input is the string, the C output, and the fact note. Take the After field.
- Run 3 samples per cell (strings x arms A to D = 120 generations). Pick the first sample for the main ranking. Use the other two to see whether the ranking is stable, and don't hand-pick.
- Save every output to `.research/eval/copy/outputs/<arm>/<id>-<n>.txt` with no arm name inside the text.

## Blind labelling

1. A script (not an agent that has seen the arms) builds one sheet per string with the five candidates (A, B, C, D, H) shuffled, labelled 1 to 5. Seed from the string ID so it's reproducible.
2. The key (label to arm) is written to `.research/eval/copy/key.json`, which Andreas doesn't open until ranking is done.
3. Identical outputs across arms collapse into one candidate on the sheet and share the rank.
4. Strip anything that identifies an arm: headings, "Rewritten:" prefixes, markdown. Present plain text.

## Scoring sheet

Per string, one row per candidate:

| Field | Who | Scale |
|---|---|---|
| Rank | Andreas, blind | 1 (best) to 5 |
| Would ship as is | Andreas, blind | y / n |
| Facts dropped | script check against `must_keep`, then a human glance | count |
| Facts invented | human against the fact note | count; any value above 0 fails the output |
| Lint hits | script | em dashes, Avoid-list words, exclamation marks, "please", title case |
| Words vs original | script | ratio |
| Sentences over 20 words | script | count |

Optional: Flesch score as a sanity check only.

Andreas's pass is about 50 items and 15 minutes. He ranks from the sheet, then the key is applied.

## Reading the result

- C or D beats A on rank in at least 7 of 10 strings with zero invented facts: ship the skill.
- B is as good as C: remove the examples and keep the skill smaller.
- A is as good as B and C: the rules add nothing for this model on this text. Keep only the lint.
- Any invented fact in an arm: tighten rule 10 and the fact-note step, then rerun that arm.
- D no better than C: keep the agent for fact review only, or drop it.

## Limits

Ten strings, one rater, one model, one run of rankings. It can show a clear win or a clear nothing. It can't show fine differences between arms.

## Order of work

1. Engineer confirms S3, S9 and S10 behaviour. Write fact notes.
2. Build inputs.json and the lint script.
3. Run arms A to D, 3 samples each.
4. Build blind sheets, Andreas ranks.
5. Apply the key, tally, record the verdict in this file.
