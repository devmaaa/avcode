---
status: accepted
---

# The engine is separate from the app

Everything that is not interface (threads, drivers, harness processes, discovery, the MCP server, saved history) lives in engine crates that do not depend on GPUI, and the app reaches the engine only by sending commands and receiving thread events. GPUI is the riskiest choice in the project (ADR 0001); this boundary means that replacing the interface, or adding a second one, does not touch the engine. Zeron did exactly that when it retired its GPUI interface.

## Consequences

The boundary is the same whether the engine runs inside the app process or as its own process. ADR 0007 chooses the first for now; a separate process would let threads keep running after the window closes.
