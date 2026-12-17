---
name: ux-copy
description: Rules for writing user-facing text in Pico Link. Use whenever you write or edit UI labels, setting names and help text, menu items, wizard messages, error or warning text, CHANGELOG entries, release notes, or README prose. Also use when asked to make a string clearer or shorter.
---

# ux-copy

Write for someone using a USB audio dongle. They're reading a small screen, a web page or a release note. They want to know what happened, what changed for them, or what to do next. They don't care how the firmware works.

You've got the facts from code, a bead or a fact note. Don't add facts. Don't change what a sentence claims to make it flow.

## Rules

1. Lead with what the reader gets or must do. Cause and mechanism go in the commit message.
2. One idea per sentence. One fact per changelog bullet. If "and" joins two outcomes, split it.
3. Say the plain thing. When a literal phrase exists, use it. No metaphor or flourish.
4. Cut any word that carries nothing. Read it aloud.
5. Use active voice when the subject is the product or the reader: "The dongle restarts", "Press the button". When the actor is a person or unknown, use passive voice and don't name anyone: "The button wasn't pressed in time", not "Nobody pressed the button". Never write "someone", "nobody" or "people" to stand in for an actor.
6. Use the reader's word, not the code's. If a term has to stay, use it everywhere the same way.
7. Labels are short. Verbs when they act ("Update now"), nouns when they name ("Audio delay"). Sentence case. No cute labels.
8. Help text for a setting says what it does when on. Don't describe the off state.
9. Errors and warnings say what's wrong, then what to do. No blame, no "oops", no "we".
10. Don't claim a result you can't back. "Reliably", "improved" and "faster" need a number or a named symptom that went away.
11. Same word for the same thing across device, web, README and changelog.
12. Device text fits the space the layout gives it. If it doesn't fit, shorten the words. Don't abbreviate to a code.

Contractions are fine ("doesn't", "it's"). Existing copy mostly avoids them. Don't rewrite a string only to change that.

## Avoid

Each of these has a plain replacement. The list is short on purpose. Add to it only from a source or a measurement of our own text.

| Avoid | Use instead |
|---|---|
| Em dash | A full stop or a comma |
| "Not just X, but Y", "It's not X, it's Y" | Say Y |
| Three parallel items for rhythm when there are two or four real ones | The real items |
| seamless, robust, powerful, crucial, leverage, empower, streamline, transform | The specific benefit |
| please, simply, just, oops, uh-oh, exclamation marks | Nothing |
| "We" in errors | The subject: the dongle, the board, the page |
| "Note that", "It's worth noting", "In summary", "Overall" | Nothing |
| Headers, bold or bullets inside a one-sentence message | A plain sentence |

When you remove one, write what the rule asks for. Swapping in a near-synonym ("seamless" to "smooth") keeps the problem.

## Examples

Changelog (v0.16.0), mechanism leading and two facts in one line.
- Before: "The radio on Pimoroni boards no longer drops audio when the Bluetooth chip reports a hardware error."
- After: "On Pimoroni boards, audio keeps playing when the Bluetooth chip reports an error."
- Why: The user's benefit is the verb. Only change it if the code agrees that audio keeps playing (check).

Setting help (invented example), describing the off state.
- Before: "Disable to stop the screen from dimming when idle."
- After: "Dims the screen after a period of inactivity."
- Why: Describes what it does when on. People infer the opposite.

Error (invented example), blame and no next step.
- Before: "Oops! We couldn't reach your headphones. Please try again."
- After: "Can't reach the headphones. Check they're on and in range."
- Why: Says what's wrong and what to do. No "oops", "we" or "please".

Label (invented example), code word on the screen.
- Before: "Rst BT pairing"
- After: "Reset pairing"
- Why: Verb first, a word the reader would say aloud, and "BT" is spelled out where it matters.

Wizard step (invented example), passive and stacked.
- Before: "The board will be restarted and the update is applied once the cable has been reconnected."
- After: "The board restarts. Unplug the cable and plug it back in to finish the update."
- Why: Two sentences, an actor in each, the action the user takes is stated.

## Self-check

Run on every draft, in order.

1. Count the facts in each sentence. More than one: split it.
2. Find the subject and verb. No subject: add one.
3. Search for each avoided pattern. Replace with the rule's positive form.
4. For each adjective ("reliable", "better"), name the symptom or number, or delete it.
5. Use active voice when the subject is the product or the reader: "The dongle restarts", "Press the button". When the actor is a person or unknown, use passive voice and don't name anyone: "The button wasn't pressed in time", not "Nobody pressed the button". Never write "someone", "nobody" or "people" to stand in for an actor.
6. Do the facts still match the code? If you changed meaning to improve flow, revert.
7. Is it longer than the original? Only fine if the original was missing a needed fact.

## When you can't verify a fact

Don't guess. Keep the original claim or mark the string "needs a check" with the question: "Does X actually do Y?" A rewrite that sounds better and says something untrue is worse than the original.
