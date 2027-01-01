# Edited and unsent messages

## Unsent messages without an edit date

An unsent message can have a `date_edited` of `0`. In 5.0 it decoded as an empty message. In 6.0, `edited_parts` is populated, `is_edited()` is `true`, and `variant()` returns `Variant::Edited`.

Replace checks of `date_edited` with `is_edited()`:

```rust,no_run
use imessage_database::tables::messages::Message;

fn was_changed(message: &Message) -> bool {
    message.is_edited()
}
```

Do not assume that a message with `edited_parts` has an edit date. Decoding `date_edited` when it is `0` produces the Messages epoch, not an error.

## Fully unsent messages

`is_fully_unsent()` returns `false` for a message with an empty part list. It returned `true` in 5.0.

`get_announcement()` returns `Announcement::FullyUnsent` only if the message has no subject left. When one remains, the message is not an announcement: display its `subject` and its components.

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

The `components` of a fully unsent message are now exactly one `BubbleComponent::Retracted` for each part, including when the row has no body. `text` and `balloon_bundle_id` still report what the row holds. Do not display either for a fully unsent message.

## Partly unsent messages with an unreadable body

When the body of a partly unsent message cannot be read and plain text survives, `components` holds that text and no `Retracted` entries. In 5.0, a row with an edit date held only `Retracted` entries. Read `edited_parts` to find which parts were unsent.

## Struct literals

Add `unsupported_handles` to `EditedMessage` literals, and `unsend_failed` to `EditedMessagePart` literals:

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

`unsupported_handles` lists the recipients whose devices do not support editing and unsending. `unsend_failed` is `true` for a part whose unsend was not delivered.

[Back to the migration guide](README.md).
