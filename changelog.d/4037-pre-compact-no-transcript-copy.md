### The pre-compact hook no longer copies the transcript

Fixes [#4037](https://github.com/rysweet/amplihack-rs/issues/4037).

#### Changed

- `pre-compact` no longer writes `transcript_pre_compact.jsonl`. **The
  transcript is now the only record of the conversation, and Claude Code
  deletes transcripts after its `cleanupPeriodDays` setting.** If you relied on
  the copy, raise that setting or copy the transcript yourself. Existing copies
  are left as they are.
- In `compaction_metadata.jsonl`, `transcript_path` is now the transcript's own
  path, and the new field `transcript_bytes` is its length at the compaction
  (`null` when it cannot be read).
- The transcript is read only up to the first user request, and not at all when
  the session's original request is already saved.
