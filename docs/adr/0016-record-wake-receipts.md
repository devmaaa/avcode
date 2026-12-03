---
status: accepted
---

# Record wake receipt separately from dispatch

The engine saves a wake and commits the possibility of delivery before its driver writes the prompt. Evidence that the harness took up the input closes the wake. A dispatched wake that Claude reports as cancelled or failed before starting stays available for explicit delivery. An unresolved attempt, including a lifecycle completion with no evidence of a start, can repeat work or spend tokens if replayed. Its results stay available for an explicit resend with a duplicate-delivery warning.

Codex echoes a client message ID on the corresponding user-message item. A matching live item or saved item from the verified harness session can establish receipt. A bounded history lookup only runs when an ordinary turn reconnects to that session. [Codex saved item parameters](https://raw.githubusercontent.com/openai/codex/rust-v0.171.0/codex-rs/app-server-protocol/schema/typescript/v2/ThreadItemsListParams.ts)
