# Announcements and group actions

## New match arms

Handle the following variants in exhaustive matches on `Announcement`.

| 5.0 variant | 6.0 variant |
| --- | --- |
| `AudioMessageKept` | `MessageKept(KeptMessage)`, for kept messages of every kind |
| No equivalent | `EmergencyLocationSent`, for `item_type` `8` |
| No equivalent | `TranscriptSharingStopped`, for `item_type` `7` |
| No equivalent | `UnknownEvent(UnknownEvent)`, for an unrecognized event with no subject and no body |

Match on `KeptMessage::Audio`, `Video`, or `App` for known codes. Use `Unspecified` for a missing code and `Unknown(i32)` for an unrecognized one.

In 5.0, you’d get `None` from `get_announcement()` and `false` from `is_announcement()` for the three events without a 5.0 equivalent. In 6.0, handle them as announcements instead of ordinary messages.

Update exhaustive matches on `GroupAction` as well.

| 5.0 result | 6.0 variant |
| --- | --- |
| `NameChange("")` for an empty title, or `None` for a missing one | `NameRemoved` |
| `None` | `GroupIconChangedHidden` |
| `None` | `ChatBackgroundChangedHidden` |
| `None` | `ChatBackgroundSensitive` |

Add a match arm for `StickerEffect::Malformed`. For an unterminated effect name, expect `Malformed` from `get_sticker_effect()` in 6.0 and `Other("Unknown")` in 5.0. In either version, you’ll see `Unknown` in the formatted output.

## Events without an actor

For `Announcement::GroupAction`, check `is_unattributed` before naming the sender. With `true`, omit the sender’s name as in Messages, except for `ParticipantLeft` and `PhoneNumberChanged`. Always name the person who left or changed their number.

```rust,no_run
use imessage_database::{
    message_types::variants::Announcement,
    tables::messages::{Message, models::GroupAction},
};

fn has_actor(message: &Message) -> bool {
    match message.get_announcement() {
        Some(Announcement::EmergencyLocationSent | Announcement::UnknownEvent(_)) => false,
        Some(Announcement::GroupAction(
            GroupAction::ParticipantLeft | GroupAction::PhoneNumberChanged(_),
        )) => true,
        _ => !message.is_unattributed,
    }
}
```

Omit the actor for `EmergencyLocationSent` and `UnknownEvent` regardless of `is_unattributed`.

Call `is_failed()` to check for delivery failures on group events.

## FaceTime and SharePlay

You’ll still get `true` from `is_shareplay()` for both FaceTime and SharePlay. To choose the label, check `conversation_av_mode`. Use SharePlay for `Some(ConversationAVMode::AVLess)` and FaceTime for every other value, including `None`.

[Back to the migration guide](README.md).
