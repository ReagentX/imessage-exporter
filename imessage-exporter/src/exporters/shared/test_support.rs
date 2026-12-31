use imessage_database::{
    plist::{Dictionary, Value},
    tables::{attachment::Attachment, messages::Message, table::ME},
};

use crate::{
    Config, Options,
    app::{contacts::Name, export_type::ExportType},
    exporters::{
        formatter::{MessageFormatter, RenderContext},
        shared::attachment::ExportFile,
    },
};

/// May 18, 2022 00:29:42 UTC
pub(crate) const SAMPLE_DATE: i64 = 674526582885055488;
/// May 18, 2022 01:30:31 UTC
pub(crate) const SAMPLE_DATE_LATER: i64 = 674530231992568192;

/// Config for the given export type with no participants.
pub(crate) fn config(export_type: ExportType) -> Config {
    Config::fake_app(Options::fake_options(export_type))
}

/// Register the local user as participant 0.
pub(crate) fn with_me(config: &mut Config) {
    config.participants.insert(0, Name::fake_name(ME));
    config.real_participants.insert(0, 0);
}

/// Register a contact under `handle` with its own dedup id.
pub(crate) fn with_contact(config: &mut Config, handle: i32, name: &str) {
    config.participants.insert(handle, Name::fake_name(name));
    config.real_participants.insert(handle, handle);
}

/// A message from the local user at `SAMPLE_DATE` in chat 0 with one plain-text body component.
pub(crate) fn sent(text: &str) -> Message {
    let mut message = Config::fake_message_with_text(text);
    message.date = SAMPLE_DATE;
    message.is_from_me = true;
    message.chat_id = Some(0);
    message
}

/// A message from `handle` at `SAMPLE_DATE` with one plain-text body component.
pub(crate) fn received(text: &str, handle: i32) -> Message {
    let mut message = Config::fake_message_with_text(text);
    message.date = SAMPLE_DATE;
    message.handle_id = Some(handle);
    message
}

/// Build a binary `message_summary_info` plist with `parts` body parts, unsent
/// at the indexes in `unsent`.
pub(crate) fn unsent_summary(parts: i64, unsent: &[i64]) -> Vec<u8> {
    let ranges: Dictionary = (0..parts)
        .map(|idx| (idx.to_string(), Value::Dictionary(Dictionary::new())))
        .collect();
    let indexes = unsent.iter().map(|idx| Value::Integer((*idx).into()));

    let mut summary = Dictionary::new();
    summary.insert("otr".to_string(), Value::Dictionary(ranges));
    summary.insert("rp".to_string(), Value::Array(indexes.collect()));

    let mut bytes = vec![];
    Value::Dictionary(summary)
        .to_writer_binary(&mut bytes)
        .unwrap();
    bytes
}

/// Read a message from the local user at `SAMPLE_DATE` through the row reader.
/// `columns` is SQL for result columns beyond the required ones.
pub(crate) fn read_row(
    config: &Config,
    columns: &str,
    body: Option<&[u8]>,
    summary: &[u8],
) -> Message {
    let query = format!(
        "SELECT 1 AS rowid, 'guid' AS guid, {SAMPLE_DATE} AS date, 1 AS is_from_me,
                0 AS num_attachments, 0 AS num_replies, 'iMessage' AS service,
                ?1 AS attributedBody, ?2 AS message_summary_info, {columns}"
    );
    let mut statement = config.data_source.db().prepare(&query).unwrap();
    Message::row(&mut statement, [body, Some(summary)]).unwrap()
}

/// Build an export file for rendering `attachment` after a copy to `relative`
/// under the export root. Use the row's media type.
pub(crate) fn export_file<'a>(
    config: &Config,
    attachment: &'a Attachment,
    relative: &str,
) -> ExportFile<'a> {
    ExportFile {
        path: config.options.export_path.join(relative),
        media_type: attachment.mime_type(),
        name: attachment.filename().unwrap(),
    }
}

/// Render a top-level message to a string.
pub(crate) fn render<'a>(exporter: &impl MessageFormatter<'a>, message: &Message) -> String {
    let mut out = String::new();
    exporter
        .format_message_into(message, RenderContext::TopLevel, &mut out)
        .unwrap();
    out
}
