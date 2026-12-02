---
status: accepted
---

# Long messages are read in parts

A harness can write a reply of several megabytes, or one line or word thousands of characters long. Until now the conversation drew the first 24 KiB or 160 lines, cut a reply at any word longer than 1.5 KiB, and pointed to Copy message for the rest. A conclusion after a long URL, or anything past the start of a long log, could not be read in the thread.

A message longer than one display part is now split into parts of at most 24 KiB and 160 lines, at line breaks, as its text arrives. A part that starts inside a code fence carries the fence's opening line, so each part draws as valid Markdown. The message shows one part, says which of how many, and offers First, Earlier, Later and Last. Find opens the part that holds the current result and marks it there. A long word or line wraps; only a single line longer than a whole part is split between parts. Copy message copies the exact source.

The boundaries are found once and extended as chunks arrive, so the work per chunk follows the chunk, not the message. Drawing a part costs the same as drawing any message within the old bound.

## Considered options

- **Draw the whole message in one row.** Simple, but laying out megabytes of Markdown in one list row stalls the window and defeats the conversation's virtual list.
- **Window the message inside its row as the person scrolls.** The best reading experience, but GPUI's text view lays out a whole document; windowing it means a second virtual list inside the outer one, with selection and Find across its windows. Too large for this step.
- **Elide long words in the display text.** Keeps the rest of a short reply visible, but changes the drawn source, breaks link and code syntax, and moves Find's positions.

## Consequences

- Every part of a saved reply is readable in the thread, and Find never counts a result it cannot show.
- Moving between parts replaces what the row shows; the row's height changes with it.
- Selection works within the part on screen. Copying a whole long message stays with Copy message.
