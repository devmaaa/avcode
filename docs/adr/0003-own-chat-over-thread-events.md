---
status: accepted
---

# avcode draws its own chat

avcode renders each conversation itself from thread events instead of embedding a terminal that shows the harness's own interface. Drawing it costs much more work (streamed markdown, tool call cards, diffs, permission requests), but it is the only way to get one consistent interface across harnesses, child timelines for subagents, and control over how tool calls and permission requests are presented.

## Considered options

- **Embedded terminal showing each harness's TUI** (Matou). Little rendering work and always in step with the harness, but every harness looks and behaves differently, and avcode could not show or steer what happens inside a turn.
