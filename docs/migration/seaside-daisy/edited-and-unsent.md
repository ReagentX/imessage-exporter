# Edited and unsent messages

## Unsent messages without an edit date

You may find `0` in `date_edited` even after the sender unsent a message. In 5.0, you’d decode an empty message in this case. In 6.0, you can read the unsent parts from `edited_parts`.

Use `is_edited()` instead of checking `date_edited`. For these messages, expect `true` from `is_edited()` and `Variant::Edited` from `variant()`.

```rust,no_run
use imessage_database::tables::messages::Message;

fn was_changed(message: &Message) -> bool {
    message.is_edited()
}
```

Check `date_edited` before decoding the timestamp, even with `Some` in `edited_parts`. If you decode `0`, you’ll get the Messages epoch without an error.

## Fully unsent messages

For an empty part list, expect `false` from `is_fully_unsent()` in 6.0 and `true` in 5.0.

Even after the sender unsends every part, you may still see a subject in Messages. Expect `Announcement::FullyUnsent` from `get_announcement()` only for a missing or empty subject. Otherwise, display the `subject` and the individual components.

```rust,no_run
use imessage_database::tables::messages::{Message, models::BubbleComponent};

fn describe(message: &Message) {
    if message.is_announcement() {
        return;
    }
    if let Some(subject) = message.subject.as_deref().filter(|subject| !subject.is_empty()) {
        println!("Subject: {subject}");
    }
    for component in &message.components {
        if matches!(component, BubbleComponent::Retracted) {
            println!("Unsent part");
        }
    }
}
```

In `components`, expect one `BubbleComponent::Retracted` per unsent part and nothing else, even on a row without a body. You can still read `text` and `balloon_bundle_id` from the row. Never display either for a fully unsent message.

## Partly unsent messages with an unreadable body

If you can recover only the plain text of a partly unsent message, you’ll find that text in `components` without any `Retracted` entries. In 5.0, you’d get only `Retracted` entries for a row with an edit date. To identify the unsent parts in 6.0, read `edited_parts`.

## Struct literals

Add `unsupported_handles` to `EditedMessage` literals and `unsend_failed` to `EditedMessagePart` literals.

```rust,no_run
use imessage_database::message_types::edited::{EditStatus, EditedMessage, EditedMessagePart};

fn unsent_part() -> EditedMessage {
    EditedMessage {
        parts: vec![EditedMessagePart {
            status: EditStatus::Unsent,
            edit_history: vec![],
            unsend_failed: false,
        }],
        unsupported_handles: vec![],
    }
}
```

Read `unsupported_handles` for the handle IDs of recipients who can’t edit or unsend messages on their devices. Check `unsend_failed` on each part. Expect `true` for an undelivered unsend request.

[Back to the migration guide](README.md).
