#[cfg(test)]
mod tests {
    use plist::{Dictionary, Value};
    use rusqlite::Connection;

    use crate::{
        tables::messages::{Message, models::TranscriptLabel},
        test_support::schema_db,
    };

    /// Build a binary `message_summary_info` plist with one body part and
    /// `code` under `tsmt`, if any.
    fn summary(code: Option<Value>) -> Vec<u8> {
        let mut ranges = Dictionary::new();
        ranges.insert("0".to_string(), Value::Dictionary(Dictionary::new()));

        let mut dict = Dictionary::new();
        dict.insert("otr".to_string(), Value::Dictionary(ranges));
        if let Some(code) = code {
            dict.insert("tsmt".to_string(), code);
        }

        let mut bytes = vec![];
        Value::Dictionary(dict)
            .to_writer_binary(&mut bytes)
            .unwrap();
        bytes
    }

    fn summary_db() -> Connection {
        let db = schema_db(true, true, true);
        db.execute_batch("ALTER TABLE message ADD COLUMN message_summary_info BLOB")
            .unwrap();
        db
    }

    /// Store `summary` in a row and read its label by row ID. A second row with
    /// code `2` shows that the label comes from the message's own row.
    fn stored_label(summary_info: Option<&[u8]>) -> Option<TranscriptLabel> {
        let db = summary_db();
        db.execute(
            "INSERT INTO message (rowid, message_summary_info) VALUES (1, ?1), (2, ?2)",
            [summary_info, Some(&summary(Some(Value::from(2))))],
        )
        .unwrap();

        let mut message = Message::blank();
        message.rowid = 1;
        message.get_transcript_label(&db)
    }

    #[test]
    fn reads_known_codes() {
        for (code, expected) in [
            (1, TranscriptLabel::ToEmergencyServices),
            (2, TranscriptLabel::DispatcherInformation),
        ] {
            let bytes = summary(Some(Value::from(code)));
            assert_eq!(stored_label(Some(&bytes)), Some(expected), "{code}");
        }
    }

    #[test]
    fn unknown_code_keeps_its_value() {
        let bytes = summary(Some(Value::from(3)));
        assert_eq!(
            stored_label(Some(&bytes)),
            Some(TranscriptLabel::Unknown(3))
        );
    }

    #[test]
    fn zero_negative_and_absent_codes_have_no_label() {
        for code in [
            Some(Value::from(0)),
            Some(Value::from(-1)),
            Some(Value::from(i64::MIN)),
            None,
        ] {
            let bytes = summary(code.clone());
            assert_eq!(stored_label(Some(&bytes)), None, "{code:?}");
        }
    }

    #[test]
    fn code_that_is_not_an_integer_has_no_label() {
        for code in [
            Value::String("1".to_string()),
            Value::Real(1.0),
            Value::Boolean(true),
            Value::Data(vec![1]),
        ] {
            let bytes = summary(Some(code.clone()));
            assert_eq!(stored_label(Some(&bytes)), None, "{code:?}");
        }
    }

    #[test]
    fn row_without_a_readable_summary_has_no_label() {
        assert_eq!(stored_label(None), None);
        assert_eq!(stored_label(Some(&[])), None);
        assert_eq!(stored_label(Some(b"not a plist")), None);
    }

    #[test]
    fn missing_row_has_no_label() {
        assert_eq!(Message::blank().get_transcript_label(&summary_db()), None);
    }
}
