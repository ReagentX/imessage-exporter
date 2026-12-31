#[cfg(test)]
mod tests {
    use std::fs;

    use plist::{Dictionary, Value};

    use crate::{
        tables::{capabilities::Capabilities, messages::Message},
        test_support::schema_db,
    };

    const BOTH_KEYS: [&str; 2] = ["translationLanguage", "translatedText"];

    fn to_bytes(dict: Dictionary) -> Vec<u8> {
        let mut bytes = vec![];
        Value::Dictionary(dict)
            .to_writer_binary(&mut bytes)
            .unwrap();
        bytes
    }

    /// Build a binary `message_summary_info` plist with one body part and `keys`
    /// in the plist nested under `tmp`, where Messages stores a translation.
    fn summary(keys: &[&str]) -> Vec<u8> {
        let mut nested = Dictionary::new();
        for key in keys {
            nested.insert((*key).to_string(), Value::String("value".to_string()));
        }

        let mut ranges = Dictionary::new();
        ranges.insert("0".to_string(), Value::Dictionary(Dictionary::new()));

        let mut dict = Dictionary::new();
        dict.insert("otr".to_string(), Value::Dictionary(ranges));
        dict.insert("tmp".to_string(), Value::Data(to_bytes(nested)));
        to_bytes(dict)
    }

    /// Parse a row with no `attributedBody`.
    fn parsed(item_type: i32, date_edited: i64, summary: Option<&[u8]>) -> Message {
        let mut msg = Message::blank();
        msg.item_type = item_type;
        msg.date_edited = date_edited;
        msg.parse_body(None, summary, false);
        msg
    }

    #[test]
    fn stored_translations_have_both_keys() {
        for fixture in [
            "Translation",
            "TranslationReceived",
            "TranslatedWithInlineStickersAndEmojiSummaryInfo",
        ] {
            let bytes = fs::read(format!("test_data/app_message/{fixture}.plist")).unwrap();
            assert!(parsed(0, 0, Some(&bytes)).has_translation, "{fixture}");
        }
    }

    #[test]
    fn requires_both_keys() {
        assert!(parsed(0, 0, Some(&summary(&BOTH_KEYS))).has_translation);
        for keys in [&BOTH_KEYS[..1], &BOTH_KEYS[1..], &[]] {
            assert!(
                !parsed(0, 0, Some(&summary(keys))).has_translation,
                "{keys:?}"
            );
        }
        assert!(!parsed(0, 0, None).has_translation);
    }

    #[test]
    fn edited_row_keeps_both_translation_and_edits() {
        let msg = parsed(0, 1, Some(&summary(&BOTH_KEYS)));
        assert!(msg.has_translation);
        assert!(msg.edited_parts.is_some());
    }

    #[test]
    fn ignores_item_type() {
        let bytes = summary(&BOTH_KEYS);
        // Group events and SharePlay rows
        for item_type in [1, 2, 3, 6] {
            assert!(
                parsed(item_type, 0, Some(&bytes)).has_translation,
                "{item_type}"
            );
        }
    }

    #[test]
    fn row_reader_needs_the_summary_column() {
        let db = schema_db(true, true, true);
        db.execute_batch("ALTER TABLE message ADD COLUMN message_summary_info BLOB")
            .unwrap();
        db.execute(
            "INSERT INTO message (rowid, guid, date, is_from_me, message_summary_info)
             VALUES (1, 'translated', 1, 1, ?1), (2, 'untranslated', 2, 1, ?2), (3, 'null', 3, 1, NULL)",
            [summary(&BOTH_KEYS), summary(&[])],
        )
        .unwrap();

        let capabilities = Capabilities::determine(&db).unwrap();
        let read = |guid, capabilities: &Capabilities| {
            Message::from_guid(guid, &db, capabilities)
                .unwrap()
                .has_translation
        };
        assert!(read("translated", &capabilities));
        assert!(!read("untranslated", &capabilities));
        assert!(!read("null", &capabilities));
        assert!(!read("translated", &capabilities.without_body_inputs()));
    }
}
