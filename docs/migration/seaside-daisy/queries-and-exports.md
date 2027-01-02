# Queries, dependencies, and exports

## Custom message queries

Keep selecting the same six required columns. In 6.0, you can read more metadata from `message_summary_info` and select two additional optional columns, `message_action_type` and `error`.

| Result column | Fields and methods |
| --- | --- |
| `message_summary_info` | `has_translation` on every row, `edited_parts`, `is_unattributed` for group events, and `conversation_av_mode` for FaceTime and SharePlay rows |
| `message_action_type` | `message_action_type` for the kind of message kept |
| `error` | `error` and `is_failed()` |

You can now identify unsent parts without `date_edited`. To read the edit history, keep selecting both `date_edited` and `message_summary_info`.

If you omit `message_summary_info` or use `capabilities.without_body_inputs()`, you’ll get `false` for `has_translation` and `is_unattributed`, and `None` for `edited_parts` and `conversation_av_mode`. Without an edit date, you’ll also get `false` from `is_edited()` even if the sender unsent the message.

In the built-in queries, we select all three columns when available in the schema.

## Dependencies

You can import `rusqlite` 0.44.0, `plist` 1.11.1, and `chrono` 0.4.46 through `imessage_database`. If you depend on `rusqlite` directly, upgrade to 0.44. If you use `crabapple`, upgrade to 0.5.0. You can’t link two versions of the underlying SQLite library in the same build.

## Command line and exports

Keep using your existing commands. To omit the "Read by" note from exported messages, pass `--no-read-receipts`.

If you parse cache progress in a script, expect four steps instead of five. We no longer print `Caching translations`.

On some file systems, two conversations can have different filenames that open the same file, such as names that differ only by capitalization on macOS. In 5.0, you’d get their messages out of order and, in HTML, more than one footer. In 6.0, we write both conversations to that file in order, using the first filename we encounter.

If you parse exported text, update your scripts for the following changes.

| Row | 5.0 | 6.0 |
| --- | --- | --- |
| Kept video message | `kept an audio message.` | `kept a video message.` |
| Kept app message or kept message of unspecified kind | `kept an audio message.` | `kept a message.` |
| FaceTime call | `SharePlay Message` and `Ended` | `FaceTime` and `Call Ended` |
| Group event without an actor | Sender’s name | No sender, as in `The group photo was changed.` |
| Failed group event | No mark | ` (Failed)` after the timestamp |
| Group name removed | `named the conversation` with no name, or an empty message | `removed the name from the conversation.` |
| Group photo or background change hidden in Messages | Empty message | `changed the group photo.` or `changed the chat background.` |
| Background marked as possibly sensitive | Empty message | `set a chat background which may be sensitive.` |
| Unsent message without an edit date | Empty message | `unsent a message` |
| Fully unsent message with a subject | `unsent a message` | The subject and one `unsent this message part` line per part |
| Multiple unsent parts, or both unsent and edited parts | Time from sending to unsending for each unsent part | No time |
| Location sent to emergency services | Empty message | `Location sent to emergency services.` |
| End of a shared Emergency SOS transcript | Empty message | `stopped sharing Emergency SOS transcript of this conversation with you.` |
| Unrecognized location sharing code | `Started sharing location!` or `Stopped sharing location!` | `Unknown location sharing event`, with the stored codes |
| Any other unrecognized event with no subject and no body | Empty message | `Unknown event` or `Unknown group event`, with the stored codes |

In shared Emergency SOS transcripts, expect an introduction before the first exported message. On the sender line, you may see `Emergency Services`, `Information sent to dispatcher`, or a name followed by `to: Emergency Services`.

[Back to the migration guide](README.md).
