# Making Claude's copy read like a good human writer

Bead `pico-link-e0xy`. Desk research, 2026-12-15. Nothing here was tested on a model yet; section 7 is the test.

Evidence labels used below: **[data]** measured in a study, **[primary]** an official guide stating a rule, **[anecdote]** practitioner opinion or a secondary summary I could not trace to a measurement.

## 1. Summary

- LLM "tells" are real and measurable, but the measured ones are mostly **vocabulary and punctuation in long-form prose** (abstracts, essays, fiction). Our copy is short product text, and a grep of it found almost none of the famous marker words. Our real problems are different: **several facts per sentence, implementation detail the reader does not need, and internal jargon leaking into user text**. A banned-word list would barely touch them.
- Anthropic's own advice is to tell the model what to write, not what to avoid, and to use examples. Banned lists have no human-rated evidence behind them. The one controlled-ish result (Antislop) says that prompting a model to avoid phrases "has limited efficacy" and gives no numbers.
- The strongest human guidance converges on a handful of rules: say the plain thing, one idea per sentence, verb-first labels, describe what a setting does when it is on, no cute or apologetic filler, sentence case, same word for the same thing.
- Recommendation: **both a skill and a thin sub-agent**. The skill holds the rules and examples. The sub-agent is a fresh-context reviewer that applies the skill to a draft. Reason in section 6.

## 2. Documented LLM tells, with data

### Vocabulary
- Kobak et al. counted "excess" words in more than 15 million PubMed abstracts, 2010 to 2024, and estimate at least **13.5% of 2024 abstracts** were LLM-processed. This is a lower bound from marker words only. [data] https://www.science.org/doi/10.1126/sciadv.adt3813 (Science Advances; I could not open the page directly, figures come from the search summary and the paper's listing).
- Marker words drift. On arXiv, "delve" fell sharply from about April 2024 while other favoured words kept rising, so a word list ages. [data, secondary summary] same search result set as above; primary preprint index at https://arxiv.org/pdf/2502.09606
- Cause is probably training on human feedback, not the pretraining text. Juzek and Ward (COLING 2025) argue this; I only saw secondary coverage. [data, unverified against the paper] https://arxiv.org/pdf/2407.17482v1
- When expert human annotators explain how they spot AI text, **vocabulary** is the top cue (53.1% of explanations: "crucial", "vibrant", "significantly"), then **sentence structure** (35.9%, for example listing three items), grammar that is "too clean" (24.8%), lack of originality (23.7%), over-formal quotes (22.3%), and **over-explaining** (19.5%). [data] https://arxiv.org/html/2501.15654v2 (Russell, Karpinska, Iyyer, ACL 2025)
- The same paper: five heavy LLM users, voting together, got 299 of 300 articles right. Non-experts were near chance (about 57% true positive, 52% false positive). Paraphrasing and "humanizer" tools did not fool the experts. Domain is non-fiction articles only. [data] same URL.
  - Implication: readers like Andreas, who use LLMs daily, will spot the tells even after a cosmetic scrub. Fix the substance, not just the words.

### Punctuation and structure
- **Em dash.** Freeburg measured 12 models per 1,000 words (human baseline 3.23). Unconstrained: GPT-4.1 10.62, Claude Opus 4.6 9.09, Claude Sonnet 4 8.29, Claude Haiku 3.5 7.51, Llama 0.00. With a "no markdown" prompt, Claude models fell to 0.19 to 1.31 but GPT-4.1 stayed at 9.10, so **suppressibility is model-specific**. The author's reading is that the em dash is markdown leaking into prose. [data] https://arxiv.org/html/2603.27006v1 (preprint)
  - A blog summary says newer Claude models emit almost none; I could not verify it. [anecdote] https://blog.pebblous.ai/report/opus-5-5-em-dash-ai-tells-drift/en/
  - Em dashes rose in human writing too (medRxiv Discussion sections: 4.23% before ChatGPT to 11.58% after, preprint). So the dash is a weak tell by itself. [data] https://arxiv.org/pdf/2606.29540
- **"It's not X, it's Y".** Antislop measured it at **6.3x** the human rate in some models. This was fiction-style generation on open models, not product copy. [data] https://arxiv.org/html/2510.15061v1
- **Slop phrases in general.** Some phrases appear over 1,000x more often than in human text (fiction: "shimmered", "voice trembling slightly"). Not relevant to UI text except as proof that over-representation is real. [data] same URL.
- **Bullets, headers, bold.** Models differ; a prose-only instruction took all twelve tested models to about 0 markdown features. [data] https://arxiv.org/html/2603.27006v1
- **Wikipedia's field guide** lists: "serves as" instead of "is", "not just X but Y", rule of three, inflated significance, vague attribution, trailing "-ing" analysis, promotional tone. It states plainly that many signs also appear in human writing and that detectors and unaided human judgment are unreliable. [anecdote, editor-compiled; the reliability caveat is the useful part] https://en.wikipedia.org/wiki/Wikipedia:Signs_of_AI_writing
- Hedging and signposting ("It's worth noting", "In summary"): widely listed, **I found no measured rate**. [anecdote]

### What Anthropic says
- "Tell Claude what to do instead of what not to do." Example: not "Do not use markdown", but "Your response should be composed of smoothly flowing prose paragraphs." Also: matching the prompt's own style to the desired output reduces unwanted markdown. [primary] https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices
- Examples are "one of the most reliable ways to steer Claude's output format, tone, and structure"; use 3 to 5, wrapped in `<example>` tags. [primary] same URL.
- Newer Claude writes with "few stock phrases and little unexplained jargon", but can get dense and "mannered". Anthropic supplies a definition-style instruction: mannered prose "substitutes metaphor and flourish for direct statement ... The fix is to say what you mean. When a literal phrase is available, use it." Short form: "Please remove all mannered prose." Put it in the user message. [primary] https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/prompting-claude-fable-5-1
- The same page says Fable 5.1 now under-uses bullets and bold, and advises replacing blanket anti-formatting rules with a rule for when formatting is right. So **anti-formatting rules tuned for old models can now over-correct**. [primary] same URL.
- The published claude.ai system prompts say little about style: prose over lists in conversation, no bullets when declining, at most one question per reply. They contain no anti-tic list. [primary] https://platform.claude.com/docs/en/release-notes/system-prompts/claude-sonnet-5-5

## 3. Techniques: what the evidence supports

| Technique | Evidence | Verdict |
|---|---|---|
| Examples (before/after) | [primary] Anthropic ranks them most reliable. [data] Few examples help imitate a style, diminishing after about 4 to 5, and output stays measurably unlike humans: https://arxiv.org/pdf/2509.14543 (about individual authors, not tic avoidance) | Use. Keep to 3 to 5 per text type. |
| Positive style instructions | [primary] Anthropic guidance above | Use as the core. |
| Banned-phrase lists | No human-rated study found. [data] Token-level banning degrades quality hard at scale (writing quality 28/100 at 8k banned patterns), which is a decoding method, not a prompt: https://arxiv.org/html/2510.15061v1. Prompt-level avoidance "has limited efficacy" (no numbers). My inference [anecdote]: a model told to avoid a phrase substitutes a near-synonym, so lists should be short and paired with a positive rule. | Keep short. Use for mechanical checks, not as the main lever. |
| Defining the anti-pattern in prose | [primary] Anthropic's "mannered prose" paragraph | Use for the two or three tics that matter to us. |
| Critique and revise | [data] Self-Refine: about 20% absolute average improvement over one-shot on seven tasks, GPT-3.5/4, mostly not prose style: https://arxiv.org/abs/2303.17651. [data] But models "struggle to self-correct their responses without external feedback" on reasoning, sometimes getting worse: https://arxiv.org/abs/2310.01798 | Use, but make the reviewer a separate agent with a checklist, which is closer to external feedback than a self-critique. Untested for style. |
| Persona of a named craft ("you are a plain-language editor") | No controlled evidence found. [anecdote] | Cheap, harmless. Do not rely on it. The checklist does the work. |
| Constrained rewrite (length cap, one idea per sentence, verb-first) | Matches GOV.UK/Apple rules (section 4). Not tested on models. | Use. Constraints are checkable. |
| Regex/lint after the fact | Obvious, mechanical, cheap. No study needed. | Use for em dash, "please", "simply", exclamation marks, title case. |

Gap: **I found no study comparing these techniques on human-rated naturalness of short UI copy.** Section 7 builds a small one.

## 4. Human guidance that is worth copying

- **GOV.UK.** "Plain English is mandatory" and a word list with replacements: deliver, facilitate, leverage, robust, key, impact, transform, streamline, empower, and so on, each flagged as vague. "Avoid using metaphors - they do not say what you actually mean and lead to slower comprehension." No "please" or "please note". Use "select", not "click". Sentence case. Bullets: one sentence each, always a lead-in. "in order to" is not needed. [primary] https://guidance.publishing.service.gov.uk/writing-to-gov-uk-standards/style-guides/a-to-z-style-guide/
- **Apple HIG, Writing.** "Check each word to be sure it needs to be there." Put the most important information first. Verb-first button labels; "Send" beats "Let's do it!". Avoid "we" in errors ("Unable to load content", not "We're having trouble loading this content"). Errors: no blame, say what to do, skip "oops!". **Small screens "require brevity".** **Settings: "Describe what it does when turned on, and people can infer the opposite."** Be consistent in multi-step flows (Next, Continue, Done). [primary] https://developer.apple.com/design/human-interface-guidelines/writing.md
- **Mailchimp.** Plainspoken: "We strip all that away and value clarity above all." "It's always more important to be clear than entertaining." Consider whether the reader is relieved, confused or upset; "when unsure, keep a straight face." [primary] https://styleguide.mailchimp.com/voice-and-tone/
- **Microsoft.** Warm and relaxed, crisp and clear ("We write for scanning first, reading second"), ready to lend a hand. UI text: remove extraneous information, avoid jargon, button text readable "at a glance". [primary] https://learn.microsoft.com/en-us/style-guide/brand-voice-above-all-simple-human
- **Material (v1).** Sentence case for titles, labels and menu items; refer to a control by its label, not its type ("Click Continue", not "the Continue button"); same verb for same action. Secondary pages cite 1 to 4 word button labels; that is from Splunk, not Material. [primary] https://m1.material.io/style/writing.html
- **NN/g.** Clarity first, concision second, character third, and character "should not get in the way". The article gives no data. A widely quoted "124% usability gain" for concise, scannable copy I could not trace to the original, so **do not cite it**. [primary, no data] https://www.nngroup.com/articles/3-cs-microcopy/
- **Orwell, "Politics and the English Language".** Six rules; the useful ones: no stale figure of speech; short word over long; cut a word if you can; active over passive; everyday word over jargon; break any rule before writing something barbarous. [primary] https://www.orwellfoundation.com/the-orwell-foundation/orwell/essays-and-other-works/politics-and-the-english-language/
- Strunk and White ("omit needless words") is the same advice. I did not fetch it. Not cited.

Where the sources disagree: GOV.UK avoids contractions and Mailchimp and Microsoft invite them. Pick one for the product. Our current copy mostly avoids them ("cannot", "is not"); keep that, it suits a device and localises easily.

Tiny screens: only Apple says anything direct ("small screens require brevity"). **I found no authoritative source on character budgets for 240x240 or 320x240 menus.** Our own budget has to come from the layout code, not from a style guide.

## 5. Our text: what is actually wrong

Method: read `CHANGELOG.md` (v0.15 to v0.18), `web/src/app/wizard/wizardCopy.ts`, setting labels in `core/src/app/screens/settings.rs` and `core/src/audio.rs`, fault names in `core/src/app/fault.rs` and `why_page.rs`, and the top of `README.md`. A grep for classic marker words (seamless, leverage, robust, crucial, truly, powerful, effortless, comprehensive) hit only one word, "reliably", in the changelog.

Findings:
1. **The classic tells are mostly absent.** The README reads well. The wizard is plain. A banned-word list is low-yield here.
2. **Changelog bullets carry too much.** Mechanism, cause and side effect in one line, and several cite internals (segments, 18-bit screen, "dropped cleanly").
3. **Jargon leaks into user text.** "Image", "updater", "18-bit screen", "resync", "deferred", "Air congested".
4. **Device labels are terse to the point of unreadable** and have no help text (this is what bead `sxgt` addresses).
5. **A few sentences in the wizard are stacked** (two or three clauses, passive, or missing a subject).

### The 10 strings

| # | Where | Current |
|---|---|---|
| S1 | CHANGELOG 0.18.0 Changed | "Searching for new headphones now pauses while music is streaming, so audio no longer stutters during a search. Searches last 30 seconds, and the dongle does not search at power-up when it already has saved headphones." |
| S2 | CHANGELOG 0.18.0 Changed/Fixed | "The Bluetooth link is dropped cleanly on every restart, so headphones reconnect reliably afterwards." |
| S3 | CHANGELOG 0.17.0 Changed | "The cover transition is always on for boards with the 18-bit screen, and its Debug setting is gone." |
| S4 | CHANGELOG 0.18.0 Changed | "The web Home level meter matches the 32 segments and colours shown on the device." |
| S5 | wizardCopy `PLAN.current.body` | "The Bluetooth chip can only be checked by restarting the board into its updater for a few seconds. Audio drops while it checks. Nothing is written if it already matches." |
| S6 | wizardCopy `CHIP.warning` | "You are running firmware made for the Pimoroni Pico Plus 2 W with a screen, on a Raspberry Pi Pico 2 W. That is not a supported setup." |
| S7 | wizardCopy `BODY.start.bootsel` | "Blank or new board, or you held BOOTSEL (Pico 2 W, Pimoroni) / the knob (Pico Link board) while plugging in." |
| S8 | wizardCopy `RESULT.controller.notOffered` | "Bluetooth chip: not updated. This release does not offer its image yet. If Bluetooth does not come back, open Settings > Advanced > Bluetooth chip." |
| S9 | Settings rows (`settings.rs:73-74`, `audio.rs:53-58`) | Row "Buffer" with values "Low latency" / "Stable"; row "LDAC min" with values like "330 kbps"; no explanation of either. |
| S10 | Why page (`fault.rs:50-55`, `why_page.rs:65-68`) | Fault "Encoder resync" with detail "trim dropped x2"; "Air congested" with "air busy, x3 deferred". |

### Draft rewrites (the "after" column is a proposal for a human or an engineer to check; I did not verify behaviour)

| # | After | Why |
|---|---|---|
| S1 | Two bullets. "Searching for headphones no longer makes audio stutter. The search waits while music plays." / "A search lasts 30 seconds. At power-up the dongle skips it if it already has saved headphones." | One fact per bullet; the user's benefit leads. |
| S2 | "Headphones now reconnect reliably after the dongle restarts." If "reliably" cannot be backed, "Headphones reconnect after the dongle restarts." | The mechanism ("dropped cleanly") is not the user's concern. |
| S3 | "On the Pico Link board, album art now always slides or fades to the next track. The switch under Settings > Debug is removed." | Drops "18-bit screen"; assumes that means the custom board (README: custom board has 18-bit art). Verify. |
| S4 | "The level meter on the web Home page now looks like the one on the device." | The 32 segments is a detail for the commit message. |
| S5 | "To check the Bluetooth chip, the board restarts for a few seconds and audio stops. If the chip is current, nothing is written." | Active, two sentences, same facts. |
| S6 | Text: "This firmware is for the Pimoroni Pico Plus 2 W, but this board is a Raspberry Pi Pico 2 W. It is not supported." Hint (when a switch is offered): "Use the Pico 2 W firmware instead." | Names the mismatch, then the fix. The original hint explains a limitation without saying what to do. |
| S7 | "A new or blank board, or one you plugged in while holding BOOTSEL (Pico 2 W, Pimoroni) or the knob (Pico Link board)." | Parallel structure; "or" instead of a slash. |
| S8 | "Bluetooth chip: not updated. This release has no chip update yet. If Bluetooth stays off, go to Settings > Advanced > Bluetooth chip." | "Offer its image" is internal speech. |
| S9 | Rename "Buffer" to "Audio delay" and "LDAC min" to "Lowest LDAC rate". Help text (Apple pattern, describe the on state): "Low latency keeps sound close to the picture. Stable adds delay and rides out weak signal." | Needs an engineer to confirm what the cushion policy does before this ships. |
| S10 | "Encoder resync" to "Audio skipped"; "air busy, x3 deferred" to "radio busy, 3 delays". | Needs an engineer to confirm what each counter counts. Draft only. |

Note: S1 to S4 and S9 are exactly the type of change a "copy" agent should be allowed to propose but not apply without the owner checking the facts.

## 6. Recommendation: skill plus a thin sub-agent

**Skill** `.claude/skills/ux-copy/SKILL.md` (name `ux-copy`):
- Holds the rules, the short banned list, the before/after examples and the self-check. One source of truth, loaded by whoever writes user-facing text: Ruby when adding a menu label, the release step writing CHANGELOG entries, Uma when specifying strings, the main thread for README edits.
- Description should trigger on: CHANGELOG entries, menu or setting labels, wizard or error text, README prose, release notes.
- Why a skill: the rules need to be in the writer's context at the moment of writing, in every agent, at no dispatch cost.

**Sub-agent** `.claude/agents/copy-editor.md` (persona "Wren", a plain-language editor; Sonnet to start):
- Read-only plus `Write` for a report. Input: a list of strings with file and line, and the product fact sheet. Output: before/after per string, plus any string whose facts it could not confirm.
- Loads the same skill. Does not edit source files. The implementer applies the edits.
- Why separate: a fresh context has not seen the writer's reasoning and so cannot excuse the draft (the self-correction result in section 3 favours external feedback). It also fits the project's rule that advisory agents report and supervisors implement.
- Escalate to Opus only if the eval (section 7) shows a visible gap between Sonnet and Opus. Per the team notes, do not pick the tier on taste alone.

Do not build two sets of rules. The agent file should be about 20 lines: role, inputs, outputs, "apply the ux-copy skill".

Also: Anthropic recommends putting style definitions in the user message for the mannered-prose fix, so the skill text should be injectable into a dispatch prompt, not only auto-loaded.

## 7. DRAFT instruction set (for the skill)

> Status: draft. Not tested. Rules 1 to 12 are positive; the banned list is short and every item has a source.

### Who you write for
A person using a USB audio dongle, on a small screen, a web page, or a release note. They want to know what happened, what changed for them, or what to do next. They do not care how the firmware works.

### Rules
1. **Lead with what the reader gets or must do.** Cause and mechanism go in the commit message, not the changelog. (Apple: put the most important information first.)
2. **One idea per sentence, one fact per changelog bullet.** If a bullet has "and" joining two outcomes, split it. (GOV.UK bullets: one sentence each.)
3. **Say the plain thing.** When a literal phrase exists, use it. No metaphor or flourish. (Anthropic "mannered prose"; GOV.UK; Orwell 1 and 5.)
4. **Cut any word that carries nothing.** Read it aloud. (Apple "check each word"; Orwell 3.)
5. **Active voice, with a subject.** "The board restarts", not "The board is restarted". Name the actor. (Orwell 4.)
6. **Use the reader's word, not the code's.** No image, updater, resync, deferred, segments, "18-bit". Use the word on the screen or the box. If a term must stay, use it once and keep it everywhere. (Apple, Microsoft.)
7. **Labels are short, verb-first when they act, nouns when they name.** Sentence case. "Update now", "Audio delay". No cute labels. (Apple, GOV.UK, Material.)
8. **A setting's help text describes what it does when on.** Do not describe the off state. (Apple, Settings.)
9. **Errors and warnings: what is wrong, then what to do.** No blame, no "oops", no "we". "Unable to connect. Check the headphones are on." (Apple.)
10. **Do not claim a result you cannot back.** "Reliably", "improved", "faster" need a number or a specific symptom that went away.
11. **Same word for the same thing, across screen, web, README and changelog.** (Apple language patterns, Material.)
12. **Device text fits the budget the layout gives it.** If it does not fit, shorten the wording. Do not shrink the font or abbreviate to a code.

### Banned patterns (short, with evidence)
| Pattern | Replace with | Evidence |
|---|---|---|
| Em dash | A full stop or comma | Measured; Claude 4.x range 7.5 to 9.1 per 1,000 words vs human 3.2, but only 0.2 to 1.3 once prose-instructed. [data] |
| "Not just X, but Y"; "It is not X, it is Y" | State Y. | 6.3x human rate in some models (fiction). [data] |
| Three parallel items for rhythm when there are two or four real ones | List the real items. | Expert annotators cite it (35.9% sentence-structure cue). [data] |
| "Seamless", "robust", "powerful", "crucial", "leverage", "empower", "streamline", "key" (adjective), "transform" | The specific benefit. | GOV.UK list [primary]; expert vocabulary cue 53.1% [data] |
| "Please", "simply", "just", "oops", "uh-oh", exclamation marks | Delete. | Apple, GOV.UK [primary] |
| "We" in errors | Passive-free subject: the board, the dongle, the page. | Apple [primary] |
| "Note that", "It's worth noting", "In summary", "Overall" | Delete. | [anecdote] listed widely, no rate. Keep because deleting costs nothing. |
| Headers, bold or bullets inside a single-sentence message | Plain sentence. | Anthropic prose guidance [primary]; markdown leakage [data] |

Everything not on this list is allowed. Do not grow the list from taste. Add an item only with a source or a measurement from our own text.

### Before/after examples to embed
Use three to five from section 5, each with a one-line reason. **Do not use the same strings as the eval set** (section 8); take examples from the changelog of earlier releases (v0.12 to v0.16) or write fresh ones.

### Self-check (run on every draft, in order)
1. Count facts per sentence. More than one, split.
2. Find the subject and verb of each sentence. No subject, add one.
3. Search for each banned pattern. Replace with the positive rule, not a synonym.
4. For every adjective ("reliable", "improved", "better"), name the symptom or number, or delete.
5. Any word the reader would not say aloud? Replace with the word on screen or the box.
6. Check the facts still match the code. If you changed meaning to improve flow, revert.
7. Length: not longer than the original unless the original was missing a needed fact.

## 8. How to test it (before/after eval on our 10 strings)

Goal: find out whether the skill produces copy Andreas prefers, and whether it beats a plain "make this clearer" prompt.

Arms, same model for all (Sonnet 5.5; add an Opus arm only if arms B and C disagree):
- **A, baseline:** "Rewrite this UI string to be clearer." No guidance.
- **B, rules only:** rules 1 to 12 plus the banned list, no examples.
- **C, full skill:** B plus the embedded examples and the self-check.
- **D, reviewer pass:** output of C passed through the `copy-editor` sub-agent.
- **Human baseline:** the S1 to S10 "after" drafts in section 5, written by hand by me from the rules above. These are not independent (same author as the rules), so treat them as a reference, not a gold standard. If Andreas rewrites two or three himself, use those instead.

Inputs: S1 to S10 verbatim, each with a two-line fact note (what the code does) so the model cannot invent facts. **Hold out S1 to S10 from the skill's examples.** If a string was used as an example, drop it from scoring.

Scoring:
- **Blind ranking by Andreas**, strings shuffled, arm labels hidden, rank 1 to 5 per string. 10 strings by 5 arms is about 50 items, 15 minutes. This is the only score that matters.
- **Fact check**, mechanical: for each output, a checklist of the facts from the fact note that must survive; count dropped or invented facts. Any invented fact fails the output.
- **Mechanical lint**: em dashes, banned-list hits, words per string against the original, sentences over 20 words.
- Optional readability score (Flesch). Treat as a sanity check only; I found no evidence it predicts UX-copy quality.

Reading the result:
- C or D beats A on rank in at least 7 of 10 strings, with zero invented facts: ship the skill.
- B is as good as C: drop the examples and keep the skill smaller.
- A is as good as B and C: the rules add nothing for this model on this text; keep only the lint.
- Fact failures in any arm: tighten rule 10 and the fact-note step.

Cost: 10 strings by 4 model arms by 1 run is 40 short generations. Repeat with 3 samples per cell if rankings look noisy, since single samples are a weak read.

Limitations of this plan: ten strings, one rater, one model. It can show a clear win or a clear nothing, not fine ranking.

## 9. Open questions
- Does Andreas want contractions on the device? (Sources disagree; current copy has none.)
- Who owns facts for changelog entries: the release author or the copy agent? Recommendation: release author supplies the fact note; copy-editor never changes meaning.
- Is the `sxgt` info-text work the first real consumer? It would give the eval a live test beyond these ten strings.
- Verify before relying: the Kobak figure and the Juzek and Ward claim were read through search summaries, not the full papers.

## 10. Sources not used or not trusted
- The "124% usability improvement" figure for concise copy: secondary only. https://www.nngroup.com/articles/3-cs-microcopy/ has no data.
- Practitioner pages claiming examples beat rules (e.g. https://intl.cloud.baidu.com/en/article/13038342): assertions, no data.
- Claude Opus 5.5 em dash drop of 99%: single blog, not verified.
- Microsoft's "bits and bytes" guide: not found in results, not cited.
