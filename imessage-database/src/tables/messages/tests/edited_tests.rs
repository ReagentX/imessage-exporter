#[cfg(test)]
mod tests {
    use crate::{
        message_types::edited::{EditStatus, EditedMessage, EditedMessagePart},
        tables::messages::Message,
    };

    #[test]
    fn can_get_fully_unsent_true_single() {
        let mut m = Message::blank();
        m.edited_parts = Some(EditedMessage {
            parts: vec![EditedMessagePart {
                status: EditStatus::Unsent,
                edit_history: vec![],
                unsend_failed: false,
            }],
            unsupported_handles: vec![],
        });

        assert!(m.is_fully_unsent());
    }

    #[test]
    fn can_get_fully_unsent_true_multiple() {
        let mut m = Message::blank();
        m.edited_parts = Some(EditedMessage {
            parts: vec![
                EditedMessagePart {
                    status: EditStatus::Unsent,
                    edit_history: vec![],
                    unsend_failed: false,
                },
                EditedMessagePart {
                    status: EditStatus::Unsent,
                    edit_history: vec![],
                    unsend_failed: false,
                },
            ],
            unsupported_handles: vec![],
        });

        assert!(m.is_fully_unsent());
    }

    #[test]
    fn can_get_fully_unsent_false() {
        let mut m = Message::blank();
        m.edited_parts = Some(EditedMessage {
            parts: vec![EditedMessagePart {
                status: EditStatus::Original,
                edit_history: vec![],
                unsend_failed: false,
            }],
            unsupported_handles: vec![],
        });

        assert!(!m.is_fully_unsent());
    }

    #[test]
    fn can_get_fully_unsent_false_multiple() {
        let mut m = Message::blank();
        m.edited_parts = Some(EditedMessage {
            parts: vec![
                EditedMessagePart {
                    status: EditStatus::Unsent,
                    edit_history: vec![],
                    unsend_failed: false,
                },
                EditedMessagePart {
                    status: EditStatus::Original,
                    edit_history: vec![],
                    unsend_failed: false,
                },
            ],
            unsupported_handles: vec![],
        });

        assert!(!m.is_fully_unsent());
    }

    #[test]
    fn can_get_part_edited_true() {
        let mut m = Message::blank();
        m.edited_parts = Some(EditedMessage {
            parts: vec![
                EditedMessagePart {
                    status: EditStatus::Edited,
                    edit_history: vec![],
                    unsend_failed: false,
                },
                EditedMessagePart {
                    status: EditStatus::Original,
                    edit_history: vec![],
                    unsend_failed: false,
                },
            ],
            unsupported_handles: vec![],
        });

        assert!(m.is_part_edited(0));
    }

    #[test]
    fn can_get_part_edited_false() {
        let mut m = Message::blank();
        m.edited_parts = Some(EditedMessage {
            parts: vec![
                EditedMessagePart {
                    status: EditStatus::Edited,
                    edit_history: vec![],
                    unsend_failed: false,
                },
                EditedMessagePart {
                    status: EditStatus::Original,
                    edit_history: vec![],
                    unsend_failed: false,
                },
            ],
            unsupported_handles: vec![],
        });

        assert!(!m.is_part_edited(1));
    }

    #[test]
    fn can_get_part_edited_blank() {
        let m = Message::blank();

        assert!(!m.is_part_edited(0));
    }

    #[test]
    fn can_get_fully_unsent_none() {
        let m = Message::blank();

        assert!(!m.is_fully_unsent());
    }

    #[test]
    fn can_get_part_edited_multiple_parts() {
        let mut m = Message::blank();
        m.edited_parts = Some(EditedMessage {
            parts: vec![
                EditedMessagePart {
                    status: EditStatus::Edited,
                    edit_history: vec![],
                    unsend_failed: false,
                },
                EditedMessagePart {
                    status: EditStatus::Edited,
                    edit_history: vec![],
                    unsend_failed: false,
                },
            ],
            unsupported_handles: vec![],
        });

        assert!(m.is_part_edited(0));
        assert!(m.is_part_edited(1));
        assert!(!m.is_part_edited(2));
    }
}

#[cfg(test)]
mod summary_tests {
    use std::fs;

    use plist::{Dictionary, Value};

    use crate::{
        message_types::{
            edited::EditStatus,
            text_effects::text_effect::TextEffect,
            variants::{Announcement, CustomBalloon, Variant},
        },
        tables::messages::{
            Message,
            models::{AttributedRange, BubbleComponent},
        },
    };

    /// Build a `message_summary_info` dictionary with `parts` body parts, unsent
    /// at the indexes in `unsent`; omit `rp` if `unsent` is empty.
    fn summary(parts: i64, unsent: &[i64]) -> Dictionary {
        let mut ranges = Dictionary::new();
        for idx in 0..parts {
            let mut range = Dictionary::new();
            range.insert("lo".to_string(), Value::Integer(idx.into()));
            range.insert("le".to_string(), Value::Integer(1.into()));
            ranges.insert(idx.to_string(), Value::Dictionary(range));
        }

        let mut dict = Dictionary::new();
        dict.insert("otr".to_string(), Value::Dictionary(ranges));
        if !unsent.is_empty() {
            let indexes = unsent.iter().map(|idx| Value::Integer((*idx).into()));
            dict.insert("rp".to_string(), Value::Array(indexes.collect()));
        }
        dict
    }

    fn to_bytes(dict: Dictionary) -> Vec<u8> {
        let mut bytes = vec![];
        Value::Dictionary(dict)
            .to_writer_binary(&mut bytes)
            .unwrap();
        bytes
    }

    /// Parse a row with no `attributedBody`.
    fn parsed(date_edited: i64, summary: &[u8]) -> Message {
        let mut msg = Message::blank();
        msg.date_edited = date_edited;
        msg.parse_body(None, Some(summary), false);
        msg
    }

    /// Assert that `summary` holds the `rp` key bytes, and that a row with no
    /// edit date ignores them.
    fn assert_ignored_without_date(summary: &[u8]) {
        assert!(summary.windows(3).any(|bytes| bytes == b"\x52rp"));

        let msg = parsed(0, summary);
        assert_eq!(msg.edited_parts, None);
        assert!(!msg.is_edited());
        assert!(!msg.is_fully_unsent());
        assert!(!msg.is_announcement());
        assert_eq!(msg.variant(), Variant::Normal);
        assert_eq!(msg.text, None);
        assert_eq!(msg.components, []);
    }

    #[test]
    fn undated_fully_unsent() {
        for parts in [1, 2] {
            let unsent: Vec<i64> = (0..parts).collect();
            let msg = parsed(0, &to_bytes(summary(parts, &unsent)));

            assert!(msg.is_edited(), "{parts}");
            assert_eq!(msg.variant(), Variant::Edited, "{parts}");
            assert!(msg.is_fully_unsent(), "{parts}");
            assert_eq!(
                msg.get_announcement(),
                Some(Announcement::FullyUnsent),
                "{parts}"
            );
        }
    }

    #[test]
    fn undated_partially_unsent() {
        let body = fs::read("test_data/typedstream/MultiPartWithDeleted").unwrap();
        let mut msg = Message::blank();
        msg.parse_body(Some(&body), Some(&to_bytes(summary(4, &[3]))), false);

        assert!(msg.is_edited());
        assert_eq!(msg.variant(), Variant::Edited);
        assert!(!msg.is_fully_unsent());
        assert_eq!(msg.get_announcement(), None);

        let statuses: Vec<&EditStatus> = msg
            .edited_parts
            .as_ref()
            .unwrap()
            .parts
            .iter()
            .map(|part| &part.status)
            .collect();
        assert_eq!(
            statuses,
            [
                &EditStatus::Original,
                &EditStatus::Original,
                &EditStatus::Original,
                &EditStatus::Unsent
            ]
        );
        assert!(matches!(
            msg.components[..],
            [
                BubbleComponent::Run(_),
                BubbleComponent::Run(_),
                BubbleComponent::Run(_),
                BubbleComponent::Retracted
            ]
        ));
    }

    /// Parse an app message with two body parts, unsent at the indexes in `unsent`.
    fn app_message(bundle_id: &str, date_edited: i64, unsent: &[i64]) -> Message {
        let body = fs::read("test_data/typedstream/AppMessage").unwrap();
        let mut msg = Message::blank();
        msg.associated_message_type = Some(0);
        msg.balloon_bundle_id = Some(bundle_id.to_string());
        msg.date_edited = date_edited;
        msg.parse_body(Some(&body), Some(&to_bytes(summary(2, unsent))), true);
        msg
    }

    const URL: &str = "com.apple.messages.URLBalloonProvider";
    const HANDWRITING: &str = "com.apple.Handwriting.HandwritingProvider";
    const DIGITAL_TOUCH: &str = "com.apple.DigitalTouchBalloonProvider";
    const POLLS: &str = "com.apple.messages.Polls";

    #[test]
    fn edited_app_message_keeps_its_balloon() {
        // The first message is not edited.
        for (date_edited, unsent) in [(0, &[][..]), (1, &[]), (0, &[0]), (1, &[0])] {
            for (bundle_id, balloon) in [
                (URL, CustomBalloon::URL),
                (HANDWRITING, CustomBalloon::Handwriting),
                (DIGITAL_TOUCH, CustomBalloon::DigitalTouch),
                (POLLS, CustomBalloon::Polls),
                ("com.app", CustomBalloon::Application("com.app")),
            ] {
                let msg = app_message(bundle_id, date_edited, unsent);
                assert_eq!(msg.components, [BubbleComponent::App]);
                assert_eq!(msg.custom_balloon(), Some(balloon));
                assert_eq!(msg.is_url(), bundle_id == URL);
                assert_eq!(msg.is_handwriting(), bundle_id == HANDWRITING);
                assert_eq!(msg.is_digital_touch(), bundle_id == DIGITAL_TOUCH);
                assert_eq!(msg.is_poll(), bundle_id == POLLS);
                assert!(!msg.is_poll_update());

                let is_edited = date_edited != 0 || !unsent.is_empty();
                assert_eq!(msg.is_edited(), is_edited);
                assert_eq!(msg.variant() == Variant::Edited, is_edited);
            }
        }
    }

    #[test]
    fn edited_poll_votes_and_updates_are_not_polls() {
        for (date_edited, unsent) in [(0, &[][..]), (1, &[]), (0, &[0]), (1, &[0])] {
            let mut msg = app_message(POLLS, date_edited, unsent);
            msg.associated_message_guid = Some("original poll".to_string());
            assert!(msg.is_poll_update());
            assert!(!msg.is_poll());
            assert_eq!(msg.custom_balloon(), None);

            msg.associated_message_type = Some(4000);
            assert!(msg.is_poll_vote());
            assert!(!msg.is_poll_update());
            assert!(!msg.is_poll());
            assert_eq!(msg.custom_balloon(), None);
        }
    }

    #[test]
    fn fully_unsent_app_message_has_no_balloon() {
        for date_edited in [0, 1] {
            for bundle_id in [URL, HANDWRITING, DIGITAL_TOUCH, POLLS, "com.app"] {
                let msg = app_message(bundle_id, date_edited, &[0, 1]);
                assert_eq!(
                    msg.components,
                    [BubbleComponent::Retracted, BubbleComponent::Retracted]
                );
                assert_eq!(msg.custom_balloon(), None);
                assert!(!msg.is_url() && !msg.is_handwriting());
                assert!(!msg.is_digital_touch() && !msg.is_poll());
            }
        }
    }

    #[test]
    fn undated_key_bytes_inside_a_value() {
        let mut dict = summary(1, &[]);
        dict.insert("ams".to_string(), Value::String("aRrpb".to_string()));
        let bytes = to_bytes(dict);

        assert_ignored_without_date(&bytes);
        assert!(parsed(1, &bytes).edited_parts.is_some());
    }

    #[test]
    fn undated_key_bytes_beside_edit_history() {
        let edited = Value::from_file("test_data/edited_message/Edited.plist").unwrap();
        let mut dict = edited.into_dictionary().unwrap();
        dict.insert("ams".to_string(), Value::String("Rrp".to_string()));
        let bytes = to_bytes(dict);

        assert_ignored_without_date(&bytes);
        assert!(parsed(1, &bytes).is_part_edited(0));
    }

    #[test]
    fn undated_unsent_parts_without_part_ranges() {
        let mut dict = summary(1, &[0]);
        dict.remove("otr");

        assert_ignored_without_date(&to_bytes(dict));
    }

    #[test]
    fn undated_unsent_index_out_of_range() {
        assert_ignored_without_date(&to_bytes(summary(1, &[1])));
    }

    #[test]
    fn undated_event_rows_keep_only_unsent_parts() {
        for item_type in [1, 6] {
            for (unsent, expected) in [(&[0][..], true), (&[][..], false)] {
                let mut msg = Message::blank();
                msg.item_type = item_type;
                msg.parse_body(None, Some(&to_bytes(summary(1, unsent))), false);
                assert_eq!(msg.edited_parts.is_some(), expected, "{item_type}");
                assert_eq!(msg.is_edited(), expected, "{item_type}");
            }
        }
    }

    #[test]
    fn partially_unsent_without_body_content_uses_the_text() {
        let summary = to_bytes(summary(2, &[0]));
        let blank = fs::read("test_data/typedstream/Blank").unwrap();
        // Cut the body off after its text, before the first attribute range.
        let full = fs::read("test_data/typedstream/AttributedBodyTextOnly").unwrap();

        for date_edited in [0, 1] {
            for (body, row_text, balloon, expected) in [
                (&[0, 1, 2][..], Some("plain text"), None, "plain text"),
                (&blank, Some("plain text"), None, "plain text"),
                (&full[..132], None, None, "Noter test"),
                (&full[..135], None, None, "Noter test"),
                (
                    &[0, 1, 2],
                    Some("plain text"),
                    Some("com.app"),
                    "plain text",
                ),
            ] {
                let mut msg = Message::blank();
                msg.date_edited = date_edited;
                msg.text = row_text.map(Into::into);
                msg.balloon_bundle_id = balloon.map(Into::into);
                msg.parse_body(Some(body), Some(&summary), false);

                assert_eq!(msg.text.as_deref(), Some(expected));
                assert_eq!(
                    msg.components,
                    [BubbleComponent::Run(vec![AttributedRange::text(
                        0,
                        expected.len(),
                        vec![TextEffect::Default],
                    )])]
                );
                assert!(msg.is_edited());
            }
        }
    }

    #[test]
    fn partially_unsent_without_body_content_or_text() {
        let summary = to_bytes(summary(2, &[0]));
        let blank = fs::read("test_data/typedstream/Blank").unwrap();

        for date_edited in [0, 1] {
            for (body, text) in [(&[0, 1, 2][..], None), (&blank, Some(""))] {
                let mut msg = Message::blank();
                msg.date_edited = date_edited;
                msg.parse_body(Some(body), Some(&summary), false);

                assert_eq!(msg.text.as_deref(), text);
                assert_eq!(msg.components, [BubbleComponent::Retracted]);
            }
        }
    }

    #[test]
    fn empty_text_does_not_prevent_legacy_recovery() {
        // Without a valid header, only the legacy parser can read the body.
        let mut damaged = fs::read("test_data/typedstream/AttributedBodyTextOnly").unwrap();
        damaged[0] = 0;

        for (date_edited, unsent) in [(0, &[0][..]), (0, &[]), (1, &[0])] {
            let summary = to_bytes(summary(2, unsent));
            for row_text in [None, Some("")] {
                for (body, recovered) in [(&damaged[..], Some("Noter test")), (&[0, 1, 2], None)] {
                    let mut msg = Message::blank();
                    msg.date_edited = date_edited;
                    msg.text = row_text.map(Into::into);
                    msg.parse_body(Some(body), Some(&summary), false);

                    assert_eq!(msg.text.as_deref(), recovered.or(row_text));
                    let expected = match recovered {
                        Some(text) => vec![BubbleComponent::Run(vec![AttributedRange::text(
                            0,
                            text.len(),
                            vec![TextEffect::Default],
                        )])],
                        None if unsent.is_empty() => vec![],
                        None => vec![BubbleComponent::Retracted],
                    };
                    assert_eq!(msg.components, expected, "{date_edited}, {unsent:?}");
                }
            }
        }
    }

    #[test]
    fn fully_unsent_with_subject_keeps_one_component_per_part() {
        let summary = to_bytes(summary(2, &[0, 1]));
        let blank = fs::read("test_data/typedstream/Blank").unwrap();
        let body = fs::read("test_data/typedstream/AttributedBodyTextOnly").unwrap();

        for date_edited in [0, 1] {
            // Nothing else is left on the first row; the others keep unsent content.
            for (body, row_text, balloon, text) in [
                (None, None, None, None),
                (None, Some("plain text"), None, Some("plain text")),
                (Some(&blank), None, Some("com.app"), Some("")),
                (Some(&body), None, None, Some("Noter test")),
            ] {
                let mut msg = Message::blank();
                msg.date_edited = date_edited;
                msg.subject = Some("Subject".to_string());
                msg.text = row_text.map(Into::into);
                msg.balloon_bundle_id = balloon.map(Into::into);
                msg.parse_body(body.map(Vec::as_slice), Some(&summary), false);

                assert!(msg.is_edited());
                assert!(msg.is_fully_unsent());
                assert_eq!(msg.get_announcement(), None);
                assert_eq!(
                    msg.components,
                    [BubbleComponent::Retracted, BubbleComponent::Retracted]
                );
                assert_eq!(msg.text.as_deref(), text);
                assert_eq!(msg.balloon_bundle_id.as_deref(), balloon);
            }
        }
    }

    #[test]
    fn fully_unsent_with_empty_subject() {
        let summary = to_bytes(summary(2, &[0, 1]));
        for date_edited in [0, 1] {
            let mut msg = Message::blank();
            msg.date_edited = date_edited;
            msg.subject = Some(String::new());
            msg.parse_body(None, Some(&summary), false);

            assert!(msg.is_fully_unsent());
            assert_eq!(msg.get_announcement(), Some(Announcement::FullyUnsent));
        }
    }

    #[test]
    fn empty_part_list_is_not_fully_unsent() {
        let msg = parsed(1, &to_bytes(summary(0, &[])));

        assert_eq!(msg.edited_parts.as_ref().unwrap().items(), 0);
        assert!(!msg.is_fully_unsent());
        assert_eq!(msg.get_announcement(), None);
    }

    #[test]
    fn rows_without_a_body_or_unsent_parts_are_unchanged() {
        let original = to_bytes(summary(1, &[]));
        for (date_edited, summary) in [(0, None), (1, None), (1, Some(&original[..]))] {
            let mut msg = Message::blank();
            msg.date_edited = date_edited;
            msg.parse_body(None, summary, false);
            assert_eq!(msg.text, None);
            assert_eq!(msg.components, []);

            let mut msg = Message::blank();
            msg.date_edited = date_edited;
            msg.text = Some("plain text".to_string());
            msg.parse_body(None, summary, false);
            assert_eq!(msg.text.as_deref(), Some("plain text"));
            assert!(matches!(msg.components[..], [BubbleComponent::Run(_)]));
        }
    }
}
