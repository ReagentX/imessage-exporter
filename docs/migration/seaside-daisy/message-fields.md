# Message fields and methods

## Translations

`Message::cache_translations()` and the method `Message::has_translation(db)` are removed. Row decoding now populates the field `has_translation`. Replace code that builds a set of translated messages before reading them:

```rust,ignore
let translated = Message::cache_translations(db)?;
if translated.contains(&message.guid) {
    let translation = message.get_translation(db)?;
}
```

Read the field on each message instead:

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

`get_translation()` is unchanged. The field is `false` if the query omits `message_summary_info`; see [custom queries](queries-and-exports.md#custom-message-queries).

## Shared locations

`share_status` and `share_direction` hold the stored codes instead of booleans:

| 5.0 | 6.0 |
| --- | --- |
| `share_status: bool` | `share_status: i32`, with `0` for `false` and `1` for `true` |
| `share_direction: Option<bool>` | `share_direction: Option<i32>`, with `Some(0)` for `Some(false)` and `Some(1)` for `Some(true)` |

Both can hold other codes. To tell a started share from a stopped one, call `shared_location_kind()` instead of comparing `share_status`. It returns `None` for a code it does not recognize, and no longer requires `group_action_type` to be `0`.

`is_from_me()` treats a `NULL` `share_direction` as `0`. A shared-location row with a `NULL` direction and a nonzero `other_handle` is now from the database owner.

## Kept messages

Replace `is_kept_audio_message()` with `is_kept_message()`. Both are `true` for every kept message, whatever its kind. To find kept audio messages only, match the kind:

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

`is_url()`, `is_handwriting()`, `is_digital_touch()`, `is_poll()`, and `is_poll_update()` can now be `true` for an edited message. `variant()` still returns `Variant::Edited` for it. Call `custom_balloon()` to get the kind of app message whether or not it was edited.

## Message literals

`Message` has five new public fields. Add them to any struct literal:

| Field | Value for an ordinary message |
| --- | --- |
| `message_action_type: Option<i32>` | `None` |
| `error: i64` | `0` |
| `is_unattributed: bool` | `false` |
| `conversation_av_mode: Option<ConversationAVMode>` | `None` |
| `has_translation: bool` | `false` |

[Back to the migration guide](README.md).
