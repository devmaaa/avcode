---
status: accepted
---

# Save large tool payloads with their thread entries

The app should be able to reopen a large diff or proposed plan without reading every large result when it opens a thread. Keep the full tool event in a separate SQLite row keyed by its thread and sequence. Save it with the inline preview in one transaction. The preview carries the sequence for each omitted reviewable field. The same request can return structured content and raw input so a person can inspect a waiting permission request in full. The app bounds a requested original to one tool entry and holds one result open per thread.

Increasing the inline budget would make paging and lag recovery transfer payloads the person never opened. A separate file per payload would require a second commit and cleanup protocol to keep files and the SQLite log in agreement. A table in the same database keeps the original and preview under the same write and deletion rules.

An original is kept only when omitted structured content or raw input can be reviewed and the encoded event fits the same 8 MiB bound the reader enforces. Omitted raw output alone has no review link. Paged replay can make a preview of a legacy tool row within the review bound and use that row as its original.

An update that omits content keeps the old content on the tool call, even when raw input or output has exceeded its budget. Existing log rows still open. A legacy row with a full payload can be read for review when it fits the same bounds.

Previewing a large field also preserves any existing omissions reported for the other fields. Permission review uses the named tool and these omission facts from the same log entries in live delivery and replay. An omission without a saved original leaves the full input unavailable.
