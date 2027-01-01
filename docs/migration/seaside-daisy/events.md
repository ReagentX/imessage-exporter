# Announcements and group actions

## New match arms

Update exhaustive matches on `Announcement`:

| 5.0 variant | 6.0 variant |
| --- | --- |
| `AudioMessageKept` | `MessageKept(KeptMessage)`, for kept messages of every kind |
| No equivalent | `EmergencyLocationSent`, for `item_type` `8` |
| No equivalent | `TranscriptSharingStopped`, for `item_type` `7` |
| No equivalent | `UnknownEvent(UnknownEvent)`, for an unrecognized event with no subject and no body |

`KeptMessage` is `Audio`, `Video`, `App`, `Unspecified` when the row records no kind, or `Unknown(i32)` for an unrecognized code.

In 5.0, `get_announcement()` returned `None` and `is_announcement()` returned `false` for the rows without an equivalent. Code that renders those rows as ordinary messages no longer receives them on that path.

Update exhaustive matches on `GroupAction`:

| 5.0 result | 6.0 variant |
| --- | --- |
| `NameChange("")` for an empty title, or `None` for a missing one | `NameRemoved` |
| `None` | `GroupIconChangedHidden` |
| `None` | `ChatBackgroundChangedHidden` |
| `None` | `ChatBackgroundSensitive` |

`StickerEffect` gains `Malformed`. `get_sticker_effect()` returns it where 5.0 returned `Other("Unknown")` for an effect name with no end. Both display as `Unknown`.

## Events without an actor

Check `is_unattributed` before naming the sender of a group event. When it is `true`, Messages displays the event without an actor. `ParticipantLeft` and `PhoneNumberChanged` are exceptions: their sender is the subject of the event, so name it regardless.

```rust,no_run
use imessage_database::{
    message_types::variants::Announcement,
    tables::messages::{Message, models::GroupAction},
};

fn has_actor(message: &Message) -> bool {
    !message.is_unattributed
        || matches!(
            message.get_announcement(),
            Some(Announcement::GroupAction(
                GroupAction::ParticipantLeft | GroupAction::PhoneNumberChanged(_)
            ))
        )
}
```

`EmergencyLocationSent` and `UnknownEvent` never have an actor.

Call `is_failed()` to find group events that were not delivered.

## FaceTime and SharePlay

`is_shareplay()` is still `true` for both FaceTime and SharePlay rows. To label them apart, read `conversation_av_mode`: `Some(ConversationAVMode::AVLess)` is SharePlay, and any other value is FaceTime.

[Back to the migration guide](README.md).
