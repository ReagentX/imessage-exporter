# Queries, dependencies, and exports

## Custom message queries

The six required result columns are unchanged. `message_summary_info` now supplies more fields, and two optional columns are new. Select them when you need the corresponding data:

| Result column | Fields it supplies |
| --- | --- |
| `message_summary_info` | `has_translation` on every row, `edited_parts`, `is_unattributed` for group events, and `conversation_av_mode` for FaceTime and SharePlay rows |
| `message_action_type` | `message_action_type`, which gives the kind of a kept message |
| `error` | `error` and `is_failed()` |

Unsent parts no longer depend on `date_edited`. Edit history still does: keep selecting `date_edited` with `message_summary_info`.

A query that omits `message_summary_info`, including one prepared with `capabilities.without_body_inputs()`, leaves `has_translation` and `is_unattributed` `false`, and `edited_parts` and `conversation_av_mode` `None`. `is_edited()` is then `false` for an unsent message without an edit date. The built-in queries select every column above that the schema contains.

## Dependencies

`imessage_database` re-exports `rusqlite` 0.44.0, `plist` 1.11.1, and `chrono` 0.4.46. If you also depend on `rusqlite` directly, move to 0.44: Cargo cannot link two versions of its SQLite library. If you depend on `crabapple`, use 0.5.0 or later for the same reason.

## Command line and exports

Existing commands remain usable. `--no-read-receipts` is new, and omits the "Read by" note.

Building the cache now takes four steps instead of five, and no longer prints "Caching translations". Update scripts that parse that output.

Conversations whose file names differ only by letter case now share one file, named after the first of them to be exported. In 5.0 they were separate files on a case-sensitive file system.

Update automation that reads exported text for these changes:

| Row | 5.0 | 6.0 |
| --- | --- | --- |
| Kept video message | `kept an audio message.` | `kept a video message.` |
| Kept app message, or a kind that is not recorded | `kept an audio message.` | `kept a message.` |
| FaceTime call | `SharePlay Message` and `Ended` | `FaceTime` and `Call Ended` |
| Group event without an actor | Named a sender | No sender, as in `The group photo was changed.` |
| Group event that failed | No mark | ` (Failed)` after the timestamp |
| Group name removed | `named the conversation` with no name, or an empty message | `removed the name from the conversation.` |
| Group photo or background change that Messages hides | Empty message | `changed the group photo.` or `changed the chat background.` |
| Background marked as possibly sensitive | Empty message | `set a chat background which may be sensitive.` |
| Unsent message without an edit date | Empty message | `unsent a message` |
| Unsent message with a subject left | `unsent a message` | The subject, and one `unsent this message part` line for each part |
| Several parts unsent, or one unsent and another edited | Gave a time after sending for each unsent part | No time |
| Location sent to emergency services | Empty message | `Location sent to emergency services.` |
| End of a shared Emergency SOS transcript | Empty message | `stopped sharing Emergency SOS transcript of this conversation with you.` |
| Unrecognized location sharing code | `Started sharing location!` or `Stopped sharing location!` | `Unknown location sharing event`, with the stored codes |
| Any other unrecognized event with no subject and no body | Empty message | `Unknown event` or `Unknown group event`, with the stored codes |

Shared Emergency SOS transcripts now start with an introduction. The sender line of a message in one can be `Emergency Services`, `Information sent to dispatcher`, or a name followed by `to: Emergency Services`.

[Back to the migration guide](README.md).
