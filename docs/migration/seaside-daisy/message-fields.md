# Message fields and methods

## Translations

In 5.0, you could call `Message::has_translation(db)` for each message or build a set of translated message GUIDs up front with `Message::cache_translations()`.

```rust,ignore
let translated = Message::cache_translations(db)?;
if translated.contains(&message.guid) {
    let translation = message.get_translation(db)?;
}
```

In 6.0, we check for translation metadata as we decode each row. Replace both methods with a check of `message.has_translation`.

```rust,no_run
use imessage_database::{
    error::message::MessageError, message_types::translation::Translation,
    rusqlite::Connection, tables::messages::Message,
};

fn translation(
    db: &Connection,
    message: &Message,
) -> Result<Option<Translation>, MessageError> {
    if message.has_translation {
        message.get_translation(db)
    } else {
        Ok(None)
    }
}
```

Continue to call `get_translation()` to read the translation. If you omit `message_summary_info` from a [custom query](queries-and-exports.md#custom-message-queries), you’ll always get `false` for `has_translation`.

## Shared locations

Use the integer codes stored in `share_status` and `share_direction`.

| 5.0 | 6.0 |
| --- | --- |
| `share_status: bool` | `share_status: i32`, with `0` for `false` and `1` for `true` |
| `share_direction: Option<bool>` | `share_direction: Option<i32>`, with `Some(0)` for `Some(false)` and `Some(1)` for `Some(true)` |

You may encounter codes other than `0` and `1` in either field. To tell whether someone started or stopped sharing their location, call `shared_location_kind()` instead of comparing `share_status` directly. Expect `None` for an unrecognized code. In 5.0, you’d get `None` for a nonzero `group_action_type`. In 6.0, we ignore that field.

In `is_from_me()`, we now treat `NULL` in `share_direction` as `0`. For a shared location with a `NULL` direction and a nonzero `other_handle`, we identify the database owner as the sender.

## Kept messages

Replace `is_kept_audio_message()` with `is_kept_message()`. Despite the old name, you get `true` for every kind of kept message in both versions. To select only audio messages, match on `KeptMessage::Audio`.

```rust,no_run
use imessage_database::{
    message_types::variants::{Announcement, KeptMessage},
    tables::messages::Message,
};

fn kept_audio(message: &Message) -> bool {
    matches!(
        message.get_announcement(),
        Some(Announcement::MessageKept(KeptMessage::Audio))
    )
}
```

## App messages

For an edited app message, you still get `Variant::Edited` from `variant()`. In 6.0, you can also get `true` from `is_url()`, `is_handwriting()`, `is_digital_touch()`, `is_poll()`, or `is_poll_update()`.

Call `custom_balloon()` to identify the app balloon even after an edit. For poll votes and updates, expect `None`.

## Message literals

Add these five public fields to each `Message` literal.

| Field | Value for an ordinary message |
| --- | --- |
| `message_action_type: Option<i32>` | `None` |
| `error: i64` | `0` |
| `is_unattributed: bool` | `false` |
| `conversation_av_mode: Option<ConversationAVMode>` | `None` |
| `has_translation: bool` | `false` |

[Back to the migration guide](README.md).
