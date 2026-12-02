---
status: accepted
---

# Report quiet turns without ending them

Harnesses can stay open without observable prompt progress. Silence is also normal while a model thinks or a tool runs.

Drivers report a stalled turn after 90 seconds without owned progress. They pause the timer while a permission or question waits. A subsequent owned update clears the indication. Stop remains available throughout the turn. Each driver owns its timer because it can tell whether the harness activity belongs to this turn. Changes in the stalled flag are saved as turn progress entries and projected into the thread summary. A pending request takes precedence in the summary, and a turn end clears the stalled state.

Automatically cancelling on silence could interrupt working tools or model requests. Replaying a quiet prompt could repeat work that the harness accepted. The report leaves the decision to stop with the person.

ACP v1 separately bounds the wait for a correlated prompt response to one hour from dispatch. At that limit avcode records an interrupted turn with completion unconfirmed, keeps the harness session id, and makes no automatic retry. The 90-second stalled indication remains independent of that limit.
