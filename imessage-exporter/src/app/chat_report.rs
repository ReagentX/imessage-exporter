/*!
 Per-chat activity report: participants, message count, and last message date.
*/

use std::{
    fmt::Write as _,
    fs::File,
    io::{BufWriter, Write, stdout},
    path::PathBuf,
};

use imessage_database::{
    chrono::{DateTime, SecondsFormat, TimeZone, Utc},
    error::table::TableError,
    rusqlite::Connection,
    tables::{chat::Chat, chat_handle::ChatToHandle, handle::Handle},
    util::{dates::to_utc, query_context::QueryContext},
};

use crate::app::{error::RuntimeError, zone::Zone};

/// Supported report formats, as listed in the CLI help.
pub const SUPPORTED_REPORT_FORMATS: &str = "csv, json";

/// Column names, in output order.
const COLUMNS: [&str; 7] = [
    "chat_id",
    "chat_identifier",
    "display_name",
    "service",
    "participants",
    "message_count",
    "last_message_date",
];

/// Separator between handle IDs in the CSV `participants` column.
const PARTICIPANT_SEPARATOR: &str = ";";

// MARK: Options
/// Output format for the chat report.
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub enum ReportFormat {
    /// Comma-separated values with a header row.
    Csv,
    /// A JSON array with one object per chat.
    Json,
}

impl ReportFormat {
    /// Parse a report format from CLI input.
    pub fn from_cli(format: &str) -> Option<Self> {
        match format.to_lowercase().as_str() {
            "csv" => Some(Self::Csv),
            "json" => Some(Self::Json),
            _ => None,
        }
    }
}

/// Settings for a chat report run.
#[derive(PartialEq, Eq, Debug)]
pub struct ChatReport {
    /// Output format.
    pub format: ReportFormat,
    /// Only include chats whose last message is before this instant.
    pub last_message_before: Option<DateTime<Utc>>,
    /// File to write; `None` writes to stdout.
    pub path: Option<PathBuf>,
}

/// Parse `YYYY-MM-DD` as midnight on that date in `zone`.
///
/// Uses the same parsing and zone rules as `--start-date` and `--end-date`.
pub fn parse_cutoff(date: &str, zone: &Zone) -> Result<DateTime<Utc>, RuntimeError> {
    let mut context = QueryContext::default();
    context
        .set_end(date, zone)
        .map_err(|why| RuntimeError::InvalidOptions(format!("{why}")))?;
    let stamp = context
        .end
        .ok_or_else(|| RuntimeError::InvalidOptions(format!("{date} is not a valid date!")))?;
    Ok(to_utc(stamp)?)
}

// MARK: Rows
/// One row of the chat report.
#[derive(PartialEq, Eq, Debug)]
pub struct ChatSummary {
    /// Chat row ID.
    pub chat_id: i32,
    /// The chat's `chat_identifier`.
    pub chat_identifier: String,
    /// The non-empty custom display name, if any.
    pub display_name: Option<String>,
    /// Service name, as shown in exports.
    pub service: String,
    /// Handle IDs (phone numbers or emails) of the chat's participants, sorted.
    pub participants: Vec<String>,
    /// Number of messages joined to this chat.
    pub message_count: i64,
    /// Date of the most recent message, if the chat has any messages.
    pub last_message: Option<DateTime<Utc>>,
}

/// Build one summary per chat row, oldest last message first.
///
/// Chats without messages come first, then chats ordered by last message
/// date, then by chat row ID.
pub fn build_summaries(db: &Connection) -> Result<Vec<ChatSummary>, TableError> {
    let chats = Chat::by_rowid(db)?;
    let handles = Handle::ids_by_rowid(Handle::load(db)?);
    let chat_participants = ChatToHandle::participants_by_chat(db)?;
    let last_activity = ChatToHandle::get_last_activity(db)?;
    let message_counts = ChatToHandle::get_message_counts(db)?;

    let mut summaries: Vec<ChatSummary> = chats
        .into_values()
        .map(|chat| {
            let mut participants: Vec<String> = chat_participants
                .get(&chat.rowid)
                .into_iter()
                .flatten()
                .filter_map(|handle_id| handles.get(handle_id).cloned())
                .collect();
            participants.sort();
            participants.dedup();

            ChatSummary {
                chat_id: chat.rowid,
                display_name: chat.display_name().map(str::to_string),
                service: chat.service().to_string(),
                participants,
                message_count: message_counts.get(&chat.rowid).copied().unwrap_or(0),
                last_message: last_activity
                    .get(&chat.rowid)
                    .and_then(|stamp| to_utc(*stamp).ok()),
                chat_identifier: chat.chat_identifier,
            }
        })
        .collect();

    summaries.sort_by(|a, b| {
        a.last_message
            .cmp(&b.last_message)
            .then(a.chat_id.cmp(&b.chat_id))
    });
    Ok(summaries)
}

/// Keep chats whose last message is before `cutoff`, and chats with no messages.
pub fn filter_before(summaries: Vec<ChatSummary>, cutoff: &DateTime<Utc>) -> Vec<ChatSummary> {
    summaries
        .into_iter()
        .filter(|summary| match &summary.last_message {
            Some(date) => date < cutoff,
            None => summary.message_count == 0,
        })
        .collect()
}

// MARK: Output
/// Format a date as RFC 3339 in `zone`, or an empty string.
fn format_date<Tz: TimeZone>(date: Option<&DateTime<Utc>>, zone: &Tz) -> Option<String>
where
    Tz::Offset: std::fmt::Display,
{
    date.map(|date| {
        date.with_timezone(zone)
            .to_rfc3339_opts(SecondsFormat::Secs, false)
    })
}

/// Quote a CSV field when it contains a separator, quote, or line break.
fn csv_field(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

/// Encode a JSON string literal, including the surrounding quotes.
fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Write the report as CSV with a header row.
pub fn write_csv<W: Write, Tz: TimeZone>(
    summaries: &[ChatSummary],
    zone: &Tz,
    out: &mut W,
) -> std::io::Result<()>
where
    Tz::Offset: std::fmt::Display,
{
    writeln!(out, "{}", COLUMNS.join(","))?;
    for summary in summaries {
        writeln!(
            out,
            "{},{},{},{},{},{},{}",
            summary.chat_id,
            csv_field(&summary.chat_identifier),
            csv_field(summary.display_name.as_deref().unwrap_or_default()),
            csv_field(&summary.service),
            csv_field(&summary.participants.join(PARTICIPANT_SEPARATOR)),
            summary.message_count,
            format_date(summary.last_message.as_ref(), zone).unwrap_or_default(),
        )?;
    }
    Ok(())
}

/// Write the report as a JSON array with one object per line.
pub fn write_json<W: Write, Tz: TimeZone>(
    summaries: &[ChatSummary],
    zone: &Tz,
    out: &mut W,
) -> std::io::Result<()>
where
    Tz::Offset: std::fmt::Display,
{
    let optional = |value: Option<&str>| value.map_or_else(|| "null".to_string(), json_string);

    writeln!(out, "[")?;
    for (idx, summary) in summaries.iter().enumerate() {
        let participants: Vec<String> = summary
            .participants
            .iter()
            .map(|p| json_string(p))
            .collect();
        let separator = if idx + 1 < summaries.len() { "," } else { "" };
        writeln!(
            out,
            "  {{\"{}\": {}, \"{}\": {}, \"{}\": {}, \"{}\": {}, \"{}\": [{}], \"{}\": {}, \"{}\": {}}}{separator}",
            COLUMNS[0],
            summary.chat_id,
            COLUMNS[1],
            json_string(&summary.chat_identifier),
            COLUMNS[2],
            optional(summary.display_name.as_deref()),
            COLUMNS[3],
            json_string(&summary.service),
            COLUMNS[4],
            participants.join(", "),
            COLUMNS[5],
            summary.message_count,
            COLUMNS[6],
            optional(format_date(summary.last_message.as_ref(), zone).as_deref()),
        )?;
    }
    writeln!(out, "]")?;
    Ok(())
}

// MARK: Run
/// Build the report and write it to the selected file or stdout.
pub fn run(db: &Connection, report: &ChatReport, zone: &Zone) -> Result<(), RuntimeError> {
    let mut summaries = build_summaries(db)?;
    if let Some(cutoff) = &report.last_message_before {
        summaries = filter_before(summaries, cutoff);
    }

    let mut out: BufWriter<Box<dyn Write>> = match &report.path {
        // Never overwrite an existing file
        Some(path) => BufWriter::new(Box::new(File::create_new(path)?)),
        None => BufWriter::new(Box::new(stdout().lock())),
    };

    match report.format {
        ReportFormat::Csv => write_csv(&summaries, zone, &mut out)?,
        ReportFormat::Json => write_json(&summaries, zone, &mut out)?,
    }
    out.flush()?;

    if let Some(path) = &report.path {
        eprintln!("Wrote {} chats to {}", summaries.len(), path.display());
    }
    Ok(())
}

// MARK: Tests
#[cfg(test)]
mod tests {
    use imessage_database::{
        chrono::{FixedOffset, TimeZone, Utc},
        rusqlite::Connection,
    };

    use super::{
        ChatSummary, ReportFormat, build_summaries, csv_field, filter_before, json_string,
        parse_cutoff, write_csv, write_json,
    };
    use crate::app::zone::Zone;

    fn chat_ids(summaries: &[ChatSummary]) -> Vec<i32> {
        summaries.iter().map(|s| s.chat_id).collect()
    }

    /// Synthetic database: chat 1 (two people, named), chat 2 (one person,
    /// older), chat 3 (no messages). Dates are nanoseconds since 2001-01-01.
    fn fake_db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE chat (ROWID INTEGER PRIMARY KEY, chat_identifier TEXT, service_name TEXT, display_name TEXT);
             CREATE TABLE handle (ROWID INTEGER PRIMARY KEY, id TEXT, person_centric_id TEXT);
             CREATE TABLE chat_handle_join (chat_id INTEGER, handle_id INTEGER);
             CREATE TABLE chat_message_join (chat_id INTEGER, message_id INTEGER, message_date INTEGER DEFAULT 0);
             INSERT INTO chat VALUES
                (1, 'chat100', 'iMessage', 'Book Club, \"Fridays\"'),
                (2, '+15555550100', 'SMS', ''),
                (3, 'steve@example.com', 'iMessage', NULL);
             INSERT INTO handle VALUES (1, '+15555550100', NULL), (2, 'steve@example.com', NULL);
             INSERT INTO chat_handle_join VALUES (1, 2), (1, 1), (2, 1), (3, 2);
             -- 2023-01-01T00:00:00Z and 2023-06-01T00:00:00Z
             INSERT INTO chat_message_join VALUES
                (1, 1, 694224000000000000),
                (1, 2, 707270400000000000),
                (2, 3, 694224000000000000);",
        )
        .unwrap();
        db
    }

    fn utc() -> FixedOffset {
        FixedOffset::east_opt(0).unwrap()
    }

    #[test]
    fn can_parse_report_format_any_case() {
        assert_eq!(ReportFormat::from_cli("csv"), Some(ReportFormat::Csv));
        assert_eq!(ReportFormat::from_cli("JSON"), Some(ReportFormat::Json));
        assert_eq!(ReportFormat::from_cli("txt"), None);
    }

    #[test]
    fn can_build_summaries() {
        let summaries = build_summaries(&fake_db()).unwrap();

        // No-message chat first, then oldest last message first
        assert_eq!(chat_ids(&summaries), vec![3, 2, 1]);

        let book_club = &summaries[2];
        assert_eq!(book_club.chat_identifier, "chat100");
        assert_eq!(
            book_club.display_name.as_deref(),
            Some("Book Club, \"Fridays\"")
        );
        assert_eq!(book_club.service, "iMessage");
        assert_eq!(
            book_club.participants,
            vec!["+15555550100", "steve@example.com"]
        );
        assert_eq!(book_club.message_count, 2);
        assert_eq!(
            book_club.last_message,
            Some(Utc.with_ymd_and_hms(2023, 6, 1, 0, 0, 0).unwrap())
        );

        // Empty display names are reported as missing
        assert_eq!(summaries[1].display_name, None);

        let empty = &summaries[0];
        assert_eq!(empty.message_count, 0);
        assert_eq!(empty.last_message, None);
    }

    #[test]
    fn filter_keeps_chats_before_cutoff_and_chats_without_messages() {
        let summaries = build_summaries(&fake_db()).unwrap();
        let cutoff = Utc.with_ymd_and_hms(2023, 3, 1, 0, 0, 0).unwrap();

        assert_eq!(chat_ids(&filter_before(summaries, &cutoff)), vec![3, 2]);
    }

    #[test]
    fn filter_excludes_chat_with_message_at_cutoff() {
        let summaries = build_summaries(&fake_db()).unwrap();
        let cutoff = Utc.with_ymd_and_hms(2023, 1, 1, 0, 0, 0).unwrap();

        assert_eq!(chat_ids(&filter_before(summaries, &cutoff)), vec![3]);
    }

    #[test]
    fn can_parse_cutoff_in_zone() {
        let zone = Zone::Fixed(FixedOffset::west_opt(7 * 3600).unwrap());
        let cutoff = parse_cutoff("2023-03-01", &zone).unwrap();

        assert_eq!(cutoff, Utc.with_ymd_and_hms(2023, 3, 1, 7, 0, 0).unwrap());
    }

    #[test]
    fn cant_parse_invalid_cutoff() {
        assert!(parse_cutoff("2023-13-01", &Zone::Local).is_err());
        assert!(parse_cutoff("March 1", &Zone::Local).is_err());
    }

    #[test]
    fn can_write_csv() {
        let summaries = build_summaries(&fake_db()).unwrap();
        let mut out = Vec::new();
        write_csv(&summaries, &utc(), &mut out).unwrap();

        let expected = "\
chat_id,chat_identifier,display_name,service,participants,message_count,last_message_date
3,steve@example.com,,iMessage,steve@example.com,0,
2,+15555550100,,SMS,+15555550100,1,2023-01-01T00:00:00+00:00
1,chat100,\"Book Club, \"\"Fridays\"\"\",iMessage,+15555550100;steve@example.com,2,2023-06-01T00:00:00+00:00
";
        assert_eq!(String::from_utf8(out).unwrap(), expected);
    }

    #[test]
    fn can_write_csv_in_zone() {
        let summaries = build_summaries(&fake_db()).unwrap();
        let zone = FixedOffset::west_opt(7 * 3600).unwrap();
        let mut out = Vec::new();
        write_csv(&summaries[1..2], &zone, &mut out).unwrap();

        assert!(
            String::from_utf8(out)
                .unwrap()
                .ends_with(",2022-12-31T17:00:00-07:00\n")
        );
    }

    #[test]
    fn can_write_json() {
        let summaries = build_summaries(&fake_db()).unwrap();
        let mut out = Vec::new();
        write_json(&summaries, &utc(), &mut out).unwrap();

        let expected = r#"[
  {"chat_id": 3, "chat_identifier": "steve@example.com", "display_name": null, "service": "iMessage", "participants": ["steve@example.com"], "message_count": 0, "last_message_date": null},
  {"chat_id": 2, "chat_identifier": "+15555550100", "display_name": null, "service": "SMS", "participants": ["+15555550100"], "message_count": 1, "last_message_date": "2023-01-01T00:00:00+00:00"},
  {"chat_id": 1, "chat_identifier": "chat100", "display_name": "Book Club, \"Fridays\"", "service": "iMessage", "participants": ["+15555550100", "steve@example.com"], "message_count": 2, "last_message_date": "2023-06-01T00:00:00+00:00"}
]
"#;
        assert_eq!(String::from_utf8(out).unwrap(), expected);
    }

    #[test]
    fn can_write_empty_json() {
        let mut out = Vec::new();
        write_json(&Vec::<ChatSummary>::new(), &utc(), &mut out).unwrap();

        assert_eq!(String::from_utf8(out).unwrap(), "[\n]\n");
    }

    #[test]
    fn can_escape_fields() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("line\nbreak"), "\"line\nbreak\"");
        assert_eq!(json_string("a\"b\\c\n\u{1}"), r#""a\"b\\c\n\u0001""#);
        assert_eq!(json_string("🦭"), "\"🦭\"");
    }
}
