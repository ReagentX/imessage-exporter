/*!
 Message table rows, query helpers, and body parsing.

 # Iterating Over Message Data

 Compose the message query from probed [`Capabilities`]. For [`Message`],
 use [`Message::stream_rows()`] to prepare the query and [`Message::rows()`]
 to iterate over it; there is no [`Table`](crate::tables::table::Table)
 implementation for this type.

 ## Example
 ```no_run
 use imessage_database::{
     tables::{
         capabilities::Capabilities,
         messages::Message,
         table::get_connection,
     },
     util::{dirs::default_db_path, query_context::QueryContext},
 };

 // Get the default database path and connect to it
 let db_path = default_db_path().unwrap();
 let conn = get_connection(&db_path).unwrap();

 // Probe the schema once and use the result to compose every message query
 let capabilities = Capabilities::determine(&conn).unwrap();
 let query_context = QueryContext::default();

 let mut statement = Message::stream_rows(&conn, &capabilities, &query_context).unwrap();
 for message_result in Message::rows(&mut statement, []).unwrap() {
     match message_result {
         Ok(message) => println!("Message: {:#?}", message),
         Err(e) => eprintln!("Error: {:?}", e),
     }
 }
 ```

 # Iterating Over Filtered Message Data

 Use a [`QueryContext`] to specify filters and constraints for the message query.

 ## Example
 ```no_run
 use chrono::Utc;
 use imessage_database::{
     tables::{
         capabilities::Capabilities,
         messages::Message,
         table::get_connection,
     },
     util::{dirs::default_db_path, query_context::QueryContext},
 };

 // Get the default database path and connect to it
 let db_path = default_db_path().unwrap();
 let conn = get_connection(&db_path).unwrap();
 let capabilities = Capabilities::determine(&conn).unwrap();
 let mut query_context = QueryContext::default();

 // Customize the query context as needed
 // For example, filter messages by date using midnight in `Utc`:
 query_context.set_start("2023-01-01", &Utc).unwrap();
 query_context.set_end("2023-12-31", &Utc).unwrap();

 // Prepare the statement for streaming rows
 let mut statement = Message::stream_rows(&conn, &capabilities, &query_context).unwrap();

 // Iterate over the streamed rows and handle each message result
 for message_result in Message::rows(&mut statement, []).unwrap() {
     match message_result {
         Ok(message) => println!("Message: {:#?}", message),
         Err(e) => eprintln!("Error: {:?}", e),
     }
 }
 ```

 # Making Custom Message Queries

 [`Message`] includes a few fields that are derived by the default query and
 are not direct `message` table columns:

 - [`Message::chat_id`]
 - [`Message::num_attachments`]
 - [`Message::deleted_from`]
 - [`Message::num_replies`]

 [`Message::rows`] and [`Message::row`] resolve result columns by name once,
 then decode by ordinal. Column order is immaterial; column names are not. Six
 columns are mandatory: `rowid`, `guid`, `date`, `is_from_me`,
 `num_attachments`, and `num_replies`. A query that omits any of them fails to
 deserialize. Every other column [`Message`] reads may be omitted and takes its
 default. Thus,
 [`Message::filter_action`] and [`Message::filter_sub_action`] read as `None`
 against schemas without those columns.

 Body parsing uses optional `attributedBody`, `message_summary_info`, and
 `has_payload_data` result columns. The payload flag is `payload_data IS NOT
 NULL`; custom `m.*` projections can supply raw `payload_data` instead. Missing
 parser inputs are treated as absent, so a projection containing only `text`
 still produces plain-text body components. Text recovery failures preserve
 the row's metadata and any recovered body components or edit metadata.

 Built-in queries preserve the storage bytes of text-valued parser inputs in
 UTF-16 databases. Custom queries must cast such inputs to `BLOB` to prevent
 SQLite from transcoding them to UTF-8 before parsing.

 ## Sample Queries

 Custom queries must include those derived columns:

 ```sql
 SELECT
     *,
     c.chat_id,
     (SELECT COUNT(*) FROM message_attachment_join a WHERE m.ROWID = a.message_id) as num_attachments,
     d.chat_id as deleted_from,
     (SELECT COUNT(*) FROM message m2 WHERE m2.thread_originator_guid = m.guid) as num_replies
 FROM
     message as m
 LEFT JOIN chat_message_join as c ON m.ROWID = c.message_id
 LEFT JOIN chat_recoverable_message_join as d ON m.ROWID = d.message_id
 ORDER BY
     m.date;
 ```

 If a source database does not include recoverable-message or reply columns,
 synthesize the missing values:

 ```sql
 SELECT
     *,
     c.chat_id,
     (SELECT COUNT(*) FROM message_attachment_join a WHERE m.ROWID = a.message_id) as num_attachments,
     NULL as deleted_from,
     0 as num_replies
 FROM
     message as m
 LEFT JOIN chat_message_join as c ON m.ROWID = c.message_id
 ORDER BY
     m.date;
 ```

 ## Custom Query Example

 This returns an iterator over messages that have an associated emoji:


 ```no_run
 use imessage_database::{
     tables::{messages::Message, table::get_connection},
     util::dirs::default_db_path
 };

 let db_path = default_db_path().unwrap();
 let db = get_connection(&db_path).unwrap();

 let mut statement = db.prepare_cached("
 SELECT
     *,
     c.chat_id,
     (SELECT COUNT(*) FROM message_attachment_join a WHERE m.ROWID = a.message_id) as num_attachments,
     d.chat_id as deleted_from,
     (SELECT COUNT(*) FROM message m2 WHERE m2.thread_originator_guid = m.guid) as num_replies
 FROM
     message as m
 LEFT JOIN chat_message_join as c ON m.ROWID = c.message_id
 LEFT JOIN chat_recoverable_message_join as d ON m.ROWID = d.message_id
 WHERE m.associated_message_emoji IS NOT NULL
 ORDER BY
     m.date;
 ").unwrap();

 for message in Message::rows(&mut statement, []).unwrap() {
     println!("{:#?}", message);
 }
 ```
*/

use std::{
    collections::HashMap,
    fmt::Write,
    io::{Cursor, Read},
    sync::LazyLock,
};

use chrono::{DateTime, TimeZone, Utc};
use crabstep::TypedStreamDeserializer;
use memchr::memmem::Finder;
use plist::Value;
use rusqlite::{CachedStatement, Connection, Params, Result, Statement};

use crate::{
    error::{message::MessageError, table::TableError},
    message_types::{
        edited::{EditStatus, EditedMessage},
        expressives::{BubbleEffect, Expressive, ScreenEffect},
        polls::Poll,
        text_effects::text_effect::TextEffect,
        translation::Translation,
        variants::{
            Announcement, BalloonProvider, CustomBalloon, KeptMessage, Tapback, TapbackAction,
            UnknownEvent, Variant,
        },
    },
    tables::{
        capabilities::Capabilities,
        diagnostic::{MessageDiagnostic, count_query, table_exists},
        messages::{
            body::{parse_body_legacy, parse_body_typedstream},
            columns::MessageColumns,
            models::{
                BubbleComponent, ConversationAVMode, FilterAction, GroupAction, Service,
                SharedLocation, TranscriptLabel,
            },
            query_parts::{from_clause, message_query, prepare_message_query},
        },
        table::{
            CHAT_MESSAGE_JOIN, MESSAGE, MESSAGE_PAYLOAD, MESSAGE_SUMMARY_INFO, RECENTLY_DELETED,
            flatten_row, open_blob,
        },
    },
    util::{
        bundle_id::parse_balloon_bundle_id,
        dates::{readable_diff, to_utc},
        query_context::QueryContext,
        streamtyped,
    },
};

/// Searcher for the `rp` key (unsent part indexes) in the bytes of a binary
/// `message_summary_info` plist: `0x52` marks a two-character ASCII string.
/// Built once because we search the summary of nearly every row.
static UNSENT_PARTS_KEY: LazyLock<Finder<'static>> = LazyLock::new(|| Finder::new(b"\x52rp"));

/// Searcher for the first of two keys that mark translation metadata in the
/// bytes of `message_summary_info`. Built once because we search the summary
/// of every row.
static TRANSLATION_LANGUAGE_KEY: LazyLock<Finder<'static>> =
    LazyLock::new(|| Finder::new(b"translationLanguage"));

/// Searcher for the second translation key, needed only for a summary that
/// contains [`TRANSLATION_LANGUAGE_KEY`].
static TRANSLATED_TEXT_KEY: LazyLock<Finder<'static>> =
    LazyLock::new(|| Finder::new(b"translatedText"));

/// Row from the `message` table, with body and edit metadata parsed during row decoding.
#[derive(Debug)]
pub struct Message {
    /// Message row ID.
    pub rowid: i32,
    /// Message GUID.
    pub guid: String,
    /// Plain body text, decoded from `attributedBody` when available.
    pub text: Option<String>,
    /// Raw service name.
    pub service: Option<String>,
    /// Sender handle row ID.
    pub handle_id: Option<i32>,
    /// Address that received the message.
    pub destination_caller_id: Option<String>,
    /// Subject field.
    pub subject: Option<String>,
    /// Raw timestamp for when the message was written to the database.
    pub date: i64,
    /// Raw timestamp for when the message was read.
    pub date_read: i64,
    /// Raw timestamp for when the message was delivered.
    pub date_delivered: i64,
    /// `true` when the database owner sent the message.
    pub is_from_me: bool,
    /// `true` when the message was read by the recipient.
    pub is_read: bool,
    /// Message item type used by [`variant`](Self::variant).
    pub item_type: i32,
    /// Additional handle used by shared-location and group-action messages.
    pub other_handle: Option<i32>,
    /// Shared-location status code: `0` when sharing started, `1` when it stopped.
    pub share_status: i32,
    /// Shared-location direction code.
    pub share_direction: Option<i32>,
    /// Group title carried by group-name-change messages.
    pub group_title: Option<String>,
    /// Group action code.
    pub group_action_type: i32,
    /// Message action code; on a kept-message row (`item_type` 5), the kind
    /// of message kept ([`KeptMessage`]). `None` if the column is absent,
    /// `NULL`, or not an `i32`.
    pub message_action_type: Option<i32>,
    /// Messages' error code for the row; `0` for none.
    pub error: i64,
    /// GUID of the message this row references.
    pub associated_message_guid: Option<String>,
    /// Type code for the associated message, used by [`variant`](Self::variant).
    pub associated_message_type: Option<i32>,
    /// The [bundle ID](https://developer.apple.com/help/app-store-connect/reference/app-bundle-information) of the app that generated the [`AppMessage`](crate::message_types::app::AppMessage)
    pub balloon_bundle_id: Option<String>,
    /// Expressive-send identifier used by [`get_expressive`](Self::get_expressive).
    pub expressive_send_style_id: Option<String>,
    /// Indicates the first message in a thread of replies in [`get_replies()`](crate::tables::messages::Message::get_replies)
    pub thread_originator_guid: Option<String>,
    /// Body part index targeted by a reply.
    pub thread_originator_part: Option<String>,
    /// Raw timestamp for the most recent edit.
    pub date_edited: i64,
    /// Emoji associated with a custom emoji tapback.
    pub associated_message_emoji: Option<String>,
    /// The [`rowid`](crate::tables::chat::Chat::rowid) of the chat this message belongs to.
    ///
    /// `None` for a recovered deleted message; most callers should prefer
    /// [`chat_rowid()`](Self::chat_rowid).
    pub chat_id: Option<i32>,
    /// Number of attached files included in the message.
    pub num_attachments: i32,
    /// The [`rowid`](crate::tables::chat::Chat::rowid) of the chat the message was deleted from.
    ///
    /// Most callers should prefer [`chat_rowid()`](Self::chat_rowid).
    pub deleted_from: Option<i32>,
    /// Number of replies to the message.
    pub num_replies: i32,
    /// Raw message filter category code, read by [`filter_action`](Self::filter_action).
    pub filter_action: Option<i32>,
    /// Raw message filter subcategory code. This field has no parsed representation.
    pub filter_sub_action: Option<i32>,
    /// The components of the message body, parsed by a [`TypedStreamDeserializer`] or [`streamtyped::parse()`]
    pub components: Vec<BubbleComponent>,
    /// Parsed edit/unsent metadata from `message_summary_info`.
    /// `None` for a row with no edit date unless at least one part was unsent.
    pub edited_parts: Option<EditedMessage>,
    /// `true` for a group event (`item_type` 1–3) with `true` or a nonzero
    /// integer under `uat` in `message_summary_info`.
    /// `false` for every other `item_type`.
    pub is_unattributed: bool,
    /// `conversationAVMode` from `message_summary_info` on a FaceTime or
    /// SharePlay row (`item_type` 6). `None` for every other `item_type`, and
    /// when the key is absent or not an unsigned integer. The default mode
    /// in Messages for an absent key is [`ConversationAVMode::Video`].
    pub conversation_av_mode: Option<ConversationAVMode>,
    /// `true` when the bytes of `message_summary_info` contain both
    /// `translationLanguage` and `translatedText`, for any `item_type`.
    ///
    /// The bytes are searched, not decoded: `true` means there is translation
    /// metadata worth reading with [`get_translation`](Self::get_translation),
    /// which can still fail. It is `false` if the query omitted
    /// `message_summary_info`.
    pub has_translation: bool,
}

// MARK: Rows
impl Message {
    /// Resolve the column layout after the first step, then deserialize every
    /// row by ordinal. Pass either a [`rusqlite::Statement`] or a
    /// [`rusqlite::CachedStatement`] (via deref coercion).
    ///
    /// If a required column is absent, return [`TableError::QueryError`] for
    /// every row. Failed layout resolutions are not cached: retry resolution
    /// after each step.
    ///
    /// Resolve through the first [`Row`](rusqlite::Row) to use metadata after
    /// `sqlite3_step`: if the schema changed after preparation, the statement
    /// may be recompiled during that step.
    pub fn rows<'stmt, P: Params>(
        stmt: &'stmt mut Statement<'_>,
        params: P,
    ) -> Result<impl Iterator<Item = Result<Self, TableError>> + 'stmt, TableError>
    where
        Self: 'stmt,
    {
        let mut layout = None;
        let mapped = stmt.query_map(params, move |row| {
            let columns = match layout.as_ref() {
                Some(columns) => columns,
                None => layout.insert(MessageColumns::resolve(row.as_ref())?),
            };
            Ok(Self::from_row_mapped(row, columns))
        })?;
        Ok(mapped.map(flatten_row))
    }

    /// Resolve the stepped row's column layout, then deserialize by ordinal.
    /// Return [`TableError::QueryError`] if no row is found, a required column
    /// is absent, or deserialization fails.
    pub fn row<P: Params>(stmt: &mut Statement<'_>, params: P) -> Result<Self, TableError> {
        flatten_row(stmt.query_row(params, |row| {
            let columns = MessageColumns::resolve(row.as_ref())?;
            Ok(Self::from_row_mapped(row, &columns))
        }))
    }
}

// MARK: Diagnostic
impl Message {
    /// Compute diagnostic data for the `message` table.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use imessage_database::util::dirs::default_db_path;
    /// use imessage_database::tables::table::get_connection;
    /// use imessage_database::tables::messages::Message;
    ///
    /// let db_path = default_db_path().unwrap();
    /// let conn = get_connection(&db_path).unwrap();
    /// Message::run_diagnostic(&conn);
    /// ```
    pub fn run_diagnostic(db: &Connection) -> Result<MessageDiagnostic, TableError> {
        let messages_without_chat = count_query(
            db,
            &format!(
                "
            SELECT
                COUNT(m.rowid)
            FROM
            {MESSAGE} as m
            LEFT JOIN {CHAT_MESSAGE_JOIN} as c ON m.rowid = c.message_id
            WHERE
                c.chat_id is NULL
            ORDER BY
                m.date
            "
            ),
        )?;

        let messages_in_multiple_chats = count_query(
            db,
            &format!(
                "
            SELECT
                COUNT(*)
            FROM (
            SELECT DISTINCT
                message_id
              , COUNT(chat_id) AS c
            FROM {CHAT_MESSAGE_JOIN}
            GROUP BY
                message_id
            HAVING c > 1);
            "
            ),
        )?;

        let total_messages = count_query(
            db,
            &format!(
                "
            SELECT
                COUNT(rowid)
            FROM
                {MESSAGE}
            "
            ),
        )?;

        // Recently deleted messages are stored in a separate table when present.
        let recoverable_messages = if table_exists(db, RECENTLY_DELETED)? {
            Some(count_query(
                db,
                &format!("SELECT COUNT(*) FROM {RECENTLY_DELETED}"),
            )?)
        } else {
            None
        };

        // The date range is nullable when the message table is empty.
        let mut date_range = db.prepare(&format!("SELECT MIN(date), MAX(date) FROM {MESSAGE}"))?;
        let (first_message_date, last_message_date): (Option<i64>, Option<i64>) = date_range
            .query_row([], |r| Ok((r.get(0).ok(), r.get(1).ok())))
            .unwrap_or((None, None));

        Ok(MessageDiagnostic {
            total_messages,
            messages_without_chat,
            messages_in_multiple_chats,
            recoverable_messages,
            first_message_date,
            last_message_date,
        })
    }
}

// MARK: Cache
impl Message {
    /// Cache tapback messages by target message GUID and body component index.
    ///
    /// Builds a map like:
    ///
    /// ```json
    /// {
    ///     "message_guid": {
    ///         0: [Message, Message],
    ///         1: [Message]
    ///     }
    /// }
    /// ```
    ///
    /// The `0` and `1` keys are component indexes in the target message body.
    /// Return an empty map without querying if `associated_message_guid` is
    /// absent from the schema.
    pub fn tapbacks_by_target(
        db: &Connection,
        capabilities: &Capabilities,
    ) -> Result<HashMap<String, HashMap<usize, Vec<Message>>>, TableError> {
        let mut map: HashMap<String, HashMap<usize, Vec<Message>>> = HashMap::new();

        if !capabilities.associated_message_guids {
            return Ok(map);
        }

        // The cache only maps each tapback to its target GUID and component
        // index, and tapback rendering never reads a body, so this full scan
        // skips the derived features' correlated subqueries and join and the
        // body inputs' blob reads and typedstream decode.
        let cache_capabilities = capabilities
            .without_derived_features()
            .without_body_inputs();
        let mut statement = db.prepare_cached(&message_query(
            &cache_capabilities,
            Some("WHERE m.associated_message_guid IS NOT NULL"),
        ))?;

        for message in Self::rows(&mut statement, [])? {
            let message = message?;
            if message.is_tapback()
                && let Some((idx, tapback_target_guid)) = message.clean_associated_guid()
            {
                map.entry(tapback_target_guid.to_string())
                    .or_default()
                    .entry(idx)
                    .or_default()
                    .push(message);
            }
        }

        Ok(map)
    }
}

/// Decode an unsigned `conversationAVMode` integer from `message_summary_info`.
fn read_av_mode(summary: &Value) -> Option<ConversationAVMode> {
    ConversationAVMode::from_code(
        summary
            .as_dictionary()?
            .get("conversationAVMode")?
            .as_unsigned_integer(),
    )
}

/// `true` for `true` or a nonzero integer under `uat` in `message_summary_info`.
fn marks_unattributed(summary: &Value) -> bool {
    match summary.as_dictionary().and_then(|dict| dict.get("uat")) {
        Some(Value::Boolean(flag)) => *flag,
        Some(Value::Integer(int)) => int.as_signed() != Some(0),
        _ => false,
    }
}

// MARK: Impl
impl Message {
    // MARK: Text Gen
    /// Populate body fields from supplied bytes without reading the database.
    ///
    /// Use `None` for an absent or unreadable input. `has_payload` is the
    /// non-nullness of `payload_data`, including non-blob values.
    /// Parse summary bytes only for:
    ///
    /// - rows with an edit date ([`Self::date_edited`]), to populate [`Self::edited_parts`];
    /// - rows with no edit date whose summary contains the bytes of the `rp` key,
    ///   to populate [`Self::edited_parts`] if at least one part was unsent;
    /// - group events (`item_type` 1–3), to populate [`Self::is_unattributed`];
    /// - FaceTime or SharePlay rows (`item_type` 6), to populate [`Self::conversation_av_mode`].
    ///
    /// Search the summary bytes of every row, without parsing them, to populate
    /// [`Self::has_translation`].
    ///
    /// Parsing is best effort: preserve parsed body components and edit
    /// metadata if text cannot be recovered. If only some parts were unsent and
    /// the body yields no content for the others, use the plain text instead.
    /// If every part was unsent, ignore any content left on the row.
    pub(super) fn parse_body(
        &mut self,
        attributed_body: Option<&[u8]>,
        message_summary_info: Option<&[u8]>,
        has_payload: bool,
    ) {
        // Few summaries contain the first key, so nearly every row costs one search.
        self.has_translation = message_summary_info.is_some_and(|bytes| {
            TRANSLATION_LANGUAGE_KEY.find(bytes).is_some()
                && TRANSLATED_TEXT_KEY.find(bytes).is_some()
        });

        // Check whether summary fields are needed before parsing the plist: we decode every row here.
        let is_group_event = matches!(self.item_type, 1..=3);
        let is_shareplay = self.is_shareplay();
        let has_edit_date = self.date_edited != 0;
        let summary = message_summary_info
            .filter(|bytes| {
                is_group_event
                    || is_shareplay
                    || has_edit_date
                    || UNSENT_PARTS_KEY.find(bytes).is_some()
            })
            .and_then(|bytes| Value::from_reader(Cursor::new(bytes)).ok());

        // The key bytes can also occur inside other data. Without an edit date,
        // only an unsent part shows that the message changed.
        self.edited_parts = summary
            .as_ref()
            .and_then(|payload| EditedMessage::from_map(payload).ok())
            .filter(|edited| {
                has_edit_date
                    || edited
                        .parts
                        .iter()
                        .any(|part| matches!(part.status, EditStatus::Unsent))
            });
        let is_unattributed = is_group_event && summary.as_ref().is_some_and(marks_unattributed);
        let conversation_av_mode = summary
            .as_ref()
            .filter(|_| is_shareplay)
            .and_then(read_av_mode);

        // Initialize variables for the text, components, and balloon bundle ID that will be parsed from the body
        let mut text = None;
        let mut components = vec![];
        let mut balloon_bundle_id = None;
        let mut lacks_content = false;

        if let Some(body) = attributed_body {
            // An empty column is not recovered text: with it in place of `None`,
            // the legacy parser below would never run.
            let plain_text = || self.text.clone().filter(|text| !text.is_empty());

            // Attempt to deserialize the typedstream data
            let mut typedstream = TypedStreamDeserializer::new(body);
            match parse_body_typedstream(typedstream.iter_root().ok(), self.edited_parts.as_ref()) {
                Some(parsed) => {
                    text = parsed.text;

                    // Retracted components come from the edit metadata, not the
                    // body. If the body adds nothing to them, the parts that were
                    // not unsent survive only in the plain text.
                    lacks_content = !self.is_fully_unsent()
                        && !parsed.components.is_empty()
                        && parsed
                            .components
                            .iter()
                            .all(|part| matches!(part, BubbleComponent::Retracted));
                    if lacks_content && text.as_deref().is_none_or(str::is_empty) {
                        text = plain_text().or(text);
                    }

                    // Single-link messages can render as URL previews even
                    // when `balloon_bundle_id` is missing.
                    let is_single_url = match &parsed.components[..] {
                        [BubbleComponent::Run(ranges)] => match &ranges[..] {
                            [range] if range.attachment.is_none() => {
                                matches!(&range.effects[..], [TextEffect::Link(_)])
                            }
                            _ => false,
                        },
                        _ => false,
                    };

                    // App payloads render as a single app component.
                    if self.balloon_bundle_id.is_some() {
                        components = vec![BubbleComponent::App];
                    } else if is_single_url && has_payload {
                        // URL previews may omit `balloon_bundle_id` while still carrying
                        // preview payload data.
                        balloon_bundle_id =
                            Some("com.apple.messages.URLBalloonProvider".to_string());
                        components = vec![BubbleComponent::App];
                    } else {
                        components = parsed.components;
                    }
                }
                None => {
                    // Typedstream failed entirely; try self.text before legacy parser
                    text = plain_text();
                }
            }

            // A failed legacy parse must not discard valid components or edit metadata.
            if text.is_none() {
                text = streamtyped::parse(body.to_vec()).ok();
            }
        }

        // Older message rows may already have the plain text field populated.
        let text = text.or_else(|| self.text.clone());

        // The balloon bundle ID can be set in the single URL case, otherwise it should fall back to the existing balloon bundle ID on the message
        let balloon_bundle_id = balloon_bundle_id.or_else(|| self.balloon_bundle_id.clone());

        // If typedstream did not produce components, derive simple text ranges.
        if (components.is_empty() || lacks_content)
            && text.as_deref().is_some_and(|text| !text.is_empty())
        {
            components = parse_body_legacy(&text);
        }

        // Something the sender unsent must never be displayed: if every part was
        // unsent, a body, text, or app data left on the row is not content. With
        // no body or text, unsent parts are recorded only in the edit metadata.
        if (components.is_empty() || self.is_fully_unsent())
            && let Some(parsed) = parse_body_typedstream(None, self.edited_parts.as_ref())
        {
            components = parsed.components;
        }

        self.text = text;
        self.components = components;
        self.balloon_bundle_id = balloon_bundle_id;
        self.is_unattributed = is_unattributed;
        self.conversation_av_mode = conversation_av_mode;
    }

    // MARK: Dates
    /// Decode [`date`](Self::date) to an instant.
    ///
    /// Stored as nanoseconds (seconds in older rows) since the Messages epoch,
    /// `2001-01-01 00:00:00` UTC. Call `with_timezone()` to render in another zone.
    pub fn date(&self) -> Result<DateTime<Utc>, MessageError> {
        to_utc(self.date)
    }

    /// Decode [`date_delivered`](Self::date_delivered) to an instant.
    ///
    /// Stored as nanoseconds (seconds in older rows) since the Messages epoch,
    /// `2001-01-01 00:00:00` UTC. Call `with_timezone()` to render in another zone.
    pub fn date_delivered(&self) -> Result<DateTime<Utc>, MessageError> {
        to_utc(self.date_delivered)
    }

    /// Decode [`date_read`](Self::date_read) to an instant.
    ///
    /// Stored as nanoseconds (seconds in older rows) since the Messages epoch,
    /// `2001-01-01 00:00:00` UTC. Call `with_timezone()` to render in another zone.
    pub fn date_read(&self) -> Result<DateTime<Utc>, MessageError> {
        to_utc(self.date_read)
    }

    /// Decode [`date_edited`](Self::date_edited) to an instant.
    ///
    /// Stored as nanoseconds (seconds in older rows) since the Messages epoch,
    /// `2001-01-01 00:00:00` UTC. Call `with_timezone()` to render in another zone.
    pub fn date_edited(&self) -> Result<DateTime<Utc>, MessageError> {
        to_utc(self.date_edited)
    }

    /// Calculate the elapsed time until the message was read or delivered.
    ///
    /// This can happen in two ways:
    ///
    /// - You received a message, then waited to read it
    /// - You sent a message, and the recipient waited to read it
    ///
    /// In the former case, this computes the difference from the date received (`date`) to the date read (`date_read`).
    /// In the latter case, this computes the difference from the date sent (`date`) to the date delivered (`date_delivered`).
    ///
    /// Not all messages get tagged with the read properties.
    /// If more than one message has been sent in a thread before getting read,
    /// only the most recent message will get the tag.
    ///
    /// Use the calendar in `zone` to count whole years; see
    /// [`readable_diff`](crate::util::dates::readable_diff).
    #[must_use]
    pub fn time_until_read<Tz: TimeZone>(&self, zone: &Tz) -> Option<String> {
        // Message we received
        if !self.is_from_me && self.date_read != 0 && self.date != 0 {
            return readable_diff(
                &self.date().ok()?.with_timezone(zone),
                &self.date_read().ok()?.with_timezone(zone),
            );
        }
        // Message we sent
        else if self.is_from_me && self.date_delivered != 0 && self.date != 0 {
            return readable_diff(
                &self.date().ok()?.with_timezone(zone),
                &self.date_delivered().ok()?.with_timezone(zone),
            );
        }
        None
    }

    // MARK: Bools
    /// `true` when the message is a thread reply.
    #[must_use]
    pub fn is_reply(&self) -> bool {
        self.thread_originator_guid.is_some()
    }

    /// `true` when the message is an [`Announcement`].
    #[must_use]
    pub fn is_announcement(&self) -> bool {
        self.get_announcement().is_some()
    }

    /// `true` when the message is a [`Tapback`] to another message.
    #[must_use]
    pub fn is_tapback(&self) -> bool {
        matches!(self.variant(), Variant::Tapback(..))
    }

    /// `true` when the message has an [`Expressive`] send effect.
    #[must_use]
    pub fn is_expressive(&self) -> bool {
        self.expressive_send_style_id.is_some()
    }

    /// `true` when the message has a [URL preview](crate::message_types::url),
    /// [edited or not](Self::custom_balloon).
    #[must_use]
    pub fn is_url(&self) -> bool {
        matches!(self.custom_balloon(), Some(CustomBalloon::URL))
    }

    /// `true` when the message is a [`HandwrittenMessage`](crate::message_types::handwriting::HandwrittenMessage),
    /// [edited or not](Self::custom_balloon).
    #[must_use]
    pub fn is_handwriting(&self) -> bool {
        matches!(self.custom_balloon(), Some(CustomBalloon::Handwriting))
    }

    /// `true` when the message is a [`Digital Touch`](crate::message_types::digital_touch) message,
    /// [edited or not](Self::custom_balloon).
    #[must_use]
    pub fn is_digital_touch(&self) -> bool {
        matches!(self.custom_balloon(), Some(CustomBalloon::DigitalTouch))
    }

    /// `true` when the message is a [`Poll`], [edited or not](Self::custom_balloon).
    #[must_use]
    pub fn is_poll(&self) -> bool {
        matches!(self.custom_balloon(), Some(CustomBalloon::Polls))
    }

    /// `true` when the message is a [`PollVote`](crate::message_types::polls::PollVote).
    #[must_use]
    pub fn is_poll_vote(&self) -> bool {
        self.associated_message_type == Some(4000)
    }

    /// `true` when the message adds or updates poll options, edited or not.
    #[must_use]
    pub fn is_poll_update(&self) -> bool {
        matches!(self.get_app_variant(), Some(Variant::PollUpdate))
    }

    /// `true` when the message has [edited or unsent](crate::message_types::edited) parts:
    /// [`date_edited`](Self::date_edited) is nonzero or [`edited_parts`](Self::edited_parts)
    /// is populated.
    ///
    /// Messages can store an unsent message with no edit date. For such a row,
    /// the result depends on body parsing: it is `false` if the query omitted
    /// `message_summary_info`.
    #[must_use]
    pub fn is_edited(&self) -> bool {
        self.date_edited != 0 || self.edited_parts.is_some()
    }

    /// `true` when the specified message component was [edited](crate::message_types::edited::EditStatus::Edited).
    #[must_use]
    pub fn is_part_edited(&self, index: usize) -> bool {
        if let Some(edited_parts) = &self.edited_parts
            && let Some(part) = edited_parts.part(index)
        {
            return matches!(part.status, EditStatus::Edited);
        }
        false
    }

    /// `true` when the message has at least one component and all of them were
    /// [unsent](crate::message_types::edited::EditStatus::Unsent).
    ///
    /// A [`subject`](Self::subject) can remain on such a message; see
    /// [`get_announcement`](Self::get_announcement).
    #[must_use]
    pub fn is_fully_unsent(&self) -> bool {
        self.edited_parts.as_ref().is_some_and(|ep| {
            !ep.parts.is_empty()
                && ep
                    .parts
                    .iter()
                    .all(|part| matches!(part.status, EditStatus::Unsent))
        })
    }

    /// `true` when the message contains [`Attachment`](crate::tables::attachment::Attachment)s.
    ///
    /// Attachments can be queried with [`Attachment::from_message()`](crate::tables::attachment::Attachment::from_message).
    #[must_use]
    pub fn has_attachments(&self) -> bool {
        self.num_attachments > 0
    }

    /// `true` when the message begins a thread.
    #[must_use]
    pub fn has_replies(&self) -> bool {
        self.num_replies > 0
    }

    /// `true` for kept-message rows (`item_type` 5).
    #[must_use]
    pub fn is_kept_message(&self) -> bool {
        self.item_type == 5
    }

    /// `true` for a failed group event: `item_type` 1–3 with nonzero low 32
    /// bits in [`error`](Self::error), matching the check in Messages.
    /// `false` for every other row: we have not verified the meaning of
    /// nonzero `error` values for other item types.
    #[must_use]
    pub fn is_failed(&self) -> bool {
        matches!(self.item_type, 1..=3) && self.error & 0xFFFF_FFFF != 0
    }

    /// `true` when the message is a [SharePlay/FaceTime](crate::message_types::variants::Variant::SharePlay) message.
    #[must_use]
    pub fn is_shareplay(&self) -> bool {
        self.item_type == 6
    }

    /// `true` when the message was sent by the database owner.
    ///
    /// For a shared location (`item_type` 4), treat a `NULL`
    /// [`share_direction`](Self::share_direction) as `0`, as in
    /// [`shared_location_kind`](Self::shared_location_kind).
    #[must_use]
    pub fn is_from_me(&self) -> bool {
        // Share direction and other handle are only populated for shared location messages,
        // so this check is only necessary for those
        if self.item_type == 4
            && let Some(other_handle) = self.other_handle
        {
            self.is_from_me || other_handle != 0 && self.share_direction.unwrap_or(0) == 0
        } else {
            self.is_from_me
        }
    }

    /// Return the [`SharedLocation`] for a legacy shared-location event.
    ///
    /// Return `None` unless [`share_status`](Self::share_status) and
    /// [`share_direction`](Self::share_direction) are both `0` or `1`: those
    /// are the only pairs with started or stopped text in Messages. Treat a
    /// `NULL` direction as `0`, matching an integer read of `NULL`.
    #[must_use]
    pub fn shared_location_kind(&self) -> Option<SharedLocation> {
        if self.item_type != 4 || !matches!(self.share_direction, None | Some(0 | 1)) {
            return None;
        }
        match self.share_status {
            0 => Some(SharedLocation::Started),
            1 => Some(SharedLocation::Stopped),
            _ => None,
        }
    }

    /// `true` when the message is present in the recoverable deleted-message table.
    ///
    /// Messages removed by deleting an entire conversation or by deleting a single message
    /// from a conversation are moved to a separate collection for up to 30 days. Messages
    /// present in this collection are restored to the conversations they belong to. Apple
    /// details this process [here](https://support.apple.com/en-us/HT202549#delete).
    ///
    /// Messages that have expired from this restoration process are permanently deleted and
    /// cannot be recovered.
    ///
    /// Note: This is not the same as an [`Unsent`](crate::message_types::edited::EditStatus::Unsent) message.
    #[must_use]
    pub fn is_deleted(&self) -> bool {
        self.deleted_from.is_some()
    }

    /// The [`rowid`](crate::tables::chat::Chat::rowid) of the chat this message belongs to.
    ///
    /// A recovered deleted message has no `chat_message_join` row, so its
    /// [`chat_id`](Self::chat_id) is `None` and [`deleted_from`](Self::deleted_from)
    /// is the only reference to its chat. Resolve a message's chat through this
    /// method so its transcript and attachments land in the same conversation.
    #[must_use]
    pub fn chat_rowid(&self) -> Option<i32> {
        self.chat_id.or(self.deleted_from)
    }

    /// Parse translation metadata for the message.
    pub fn get_translation(&self, db: &Connection) -> Result<Option<Translation>, MessageError> {
        if let Some(payload) = self.message_summary_info(db) {
            return Ok(Some(Translation::from_payload(&payload)?));
        }
        Ok(None)
    }

    /// Read the sender label of a message in a shared Emergency SOS transcript
    /// ([`Chat::is_emergency_transcript`](crate::tables::chat::Chat::is_emergency_transcript)).
    ///
    /// Calling this reads a `BLOB` from the database.
    ///
    /// The label is the integer under `tsmt` in `message_summary_info`. Return
    /// `None` if the summary or the key is missing, or if the value is `0`,
    /// negative, or not an integer: none of these has a label in Messages. The
    /// key was read from Apple's code and not seen in a real database.
    #[must_use]
    pub fn get_transcript_label(&self, db: &Connection) -> Option<TranscriptLabel> {
        TranscriptLabel::from_code(
            self.message_summary_info(db)?
                .as_dictionary()?
                .get("tsmt")?
                .as_unsigned_integer(),
        )
    }

    /// Parse the group action encoded by the message.
    #[must_use]
    pub fn group_action(&'_ self) -> Option<GroupAction<'_>> {
        GroupAction::from_message(self)
    }

    /// Parse the body component index targeted by a reply.
    fn get_reply_index(&self) -> usize {
        if let Some(parts) = &self.thread_originator_part {
            return match parts.split(':').next() {
                Some(part) => str::parse::<usize>(part).unwrap_or(0),
                None => 0,
            };
        }
        0
    }

    // MARK: SQL
    /// Build the SQL `WHERE` clause described by a [`QueryContext`].
    ///
    /// If `include_recoverable` is `true`, the filter includes messages from the recently deleted messages
    /// table that match the chat IDs. This allows recovery of deleted messages that are still
    /// present in the database but no longer visible in the Messages app.
    pub(crate) fn generate_filter_statement(
        context: &QueryContext,
        include_recoverable: bool,
    ) -> String {
        let mut filters = String::with_capacity(128);

        // Start date filter
        if let Some(start) = context.start {
            let _ = write!(filters, " m.date >= {start}");
        }

        // End date filter
        if let Some(end) = context.end {
            if !filters.is_empty() {
                filters.push_str(" AND ");
            }
            let _ = write!(filters, " m.date <= {end}");
        }

        // Chat ID filter, optionally including recoverable messages
        if let Some(chat_ids) = &context.selected_chat_ids {
            if !filters.is_empty() {
                filters.push_str(" AND ");
            }

            // Allocate the filter string for interpolation
            let ids = chat_ids
                .iter()
                .map(std::string::ToString::to_string)
                .collect::<Vec<String>>()
                .join(", ");

            if include_recoverable {
                let _ = write!(filters, " (c.chat_id IN ({ids}) OR d.chat_id IN ({ids}))");
            } else {
                let _ = write!(filters, " c.chat_id IN ({ids})");
            }
        }

        if !filters.is_empty() {
            return format!("WHERE {filters}");
        }
        filters
    }

    /// Count messages matching the provided query context.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use imessage_database::tables::{
    ///     capabilities::Capabilities,
    ///     messages::Message,
    ///     table::get_connection,
    /// };
    /// use imessage_database::util::dirs::default_db_path;
    /// use imessage_database::util::query_context::QueryContext;
    ///
    /// let db_path = default_db_path().unwrap();
    /// let conn = get_connection(&db_path).unwrap();
    /// let capabilities = Capabilities::determine(&conn).unwrap();
    /// let context = QueryContext::default();
    /// Message::get_count(&conn, &capabilities, &context);
    /// ```
    pub fn get_count(
        db: &Connection,
        capabilities: &Capabilities,
        context: &QueryContext,
    ) -> Result<i64, TableError> {
        // The unfiltered count skips the chat join: `chat_message_join` can
        // associate one message with several chats, and every extra
        // association would inflate `COUNT(*)`.
        let mut statement = if context.has_filters() {
            let filters =
                Self::generate_filter_statement(context, capabilities.recoverable_messages);
            db.prepare_cached(&format!(
                "SELECT COUNT(*){}\n{filters}",
                from_clause(capabilities)
            ))?
        } else {
            db.prepare_cached(&format!("SELECT COUNT(*) FROM {MESSAGE}"))?
        };
        // Execute query, defaulting to zero if it fails
        let count: i64 = statement.query_row([], |r| r.get(0)).unwrap_or(0);

        Ok(count)
    }

    /// Stream messages from the database with optional filters.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use imessage_database::tables::{
    ///     capabilities::Capabilities,
    ///     messages::Message,
    ///     table::get_connection,
    /// };
    /// use imessage_database::util::dirs::default_db_path;
    /// use imessage_database::util::query_context::QueryContext;
    ///
    /// let db_path = default_db_path().unwrap();
    /// let conn = get_connection(&db_path).unwrap();
    /// let capabilities = Capabilities::determine(&conn).unwrap();
    /// let context = QueryContext::default();
    ///
    /// let mut statement = Message::stream_rows(&conn, &capabilities, &context).unwrap();
    ///
    /// for message in Message::rows(&mut statement, []).unwrap() {
    ///     println!("{:#?}", message);
    /// }
    /// ```
    pub fn stream_rows<'a>(
        db: &'a Connection,
        capabilities: &Capabilities,
        context: &'a QueryContext,
    ) -> Result<CachedStatement<'a>, TableError> {
        let filters = context
            .has_filters()
            .then(|| Self::generate_filter_statement(context, capabilities.recoverable_messages));
        prepare_message_query(db, capabilities, filters.as_deref())
    }

    /// Parse the target body component index and GUID from `associated_message_guid`.
    ///
    /// Returns a tuple of (component index, message GUID) if present.
    #[must_use]
    pub fn clean_associated_guid(&self) -> Option<(usize, &str)> {
        if let Some(guid) = &self.associated_message_guid {
            if guid.starts_with("p:") {
                let mut split = guid.split('/');
                let index_str = split.next()?;
                let message_id = split.next()?;
                let index = str::parse::<usize>(&index_str.replace("p:", "")).unwrap_or(0);
                return Some((index, message_id.get(0..36)?));
            } else if guid.starts_with("bp:") {
                return Some((0, guid.get(3..39)?));
            }

            return Some((0, guid.get(0..36)?));
        }
        None
    }

    /// Parse the target body component index for a tapback.
    fn tapback_index(&self) -> usize {
        match self.clean_associated_guid() {
            Some((x, _)) => x,
            None => 0,
        }
    }

    /// Group replies by target body component index.
    pub fn get_replies(
        &self,
        db: &Connection,
        capabilities: &Capabilities,
    ) -> Result<HashMap<usize, Vec<Self>>, TableError> {
        let mut out_h: HashMap<usize, Vec<Self>> = HashMap::new();

        // No need to hit the DB if we know we don't have replies. A nonzero
        // `num_replies` also proves the schema has `thread_originator_guid`,
        // so the filter below always prepares.
        if self.has_replies() {
            // Use a parameterized filter so the prepared statement can be cached/reused
            let filters = "WHERE m.thread_originator_guid = ?1";
            let mut statement = prepare_message_query(db, capabilities, Some(filters))?;

            for message in Message::rows(&mut statement, [self.guid.as_str()])? {
                let m = message?;
                let idx = m.get_reply_index();
                match out_h.get_mut(&idx) {
                    Some(body_part) => body_part.push(m),
                    None => {
                        out_h.insert(idx, vec![m]);
                    }
                }
            }
        }

        Ok(out_h)
    }

    // MARK: Polls
    /// Load messages that vote on or update the parent poll.
    pub fn get_votes(
        &self,
        db: &Connection,
        capabilities: &Capabilities,
    ) -> Result<Vec<Self>, TableError> {
        let mut out_v: Vec<Self> = Vec::new();

        // No need to hit the DB if we know we don't have a poll. Polls carry
        // app payload data, which postdates `associated_message_guid`, so the
        // filter below always prepares.
        if self.is_poll() {
            // Use a parameterized filter so the prepared statement can be cached/reused
            let filters = "WHERE m.associated_message_guid = ?1";
            let mut statement = prepare_message_query(db, capabilities, Some(filters))?;

            for message in Message::rows(&mut statement, [self.guid.as_str()])? {
                out_v.push(message?);
            }
        }

        Ok(out_v)
    }

    /// Parse this message as a poll, including vote counts and option updates.
    pub fn as_poll(
        &self,
        db: &Connection,
        capabilities: &Capabilities,
    ) -> Result<Option<Poll>, MessageError> {
        if self.is_poll()
            && let Some(payload) = self.payload_data(db)
        {
            let mut poll = Poll::from_payload(&payload)?;

            // Get all votes associated with this poll
            let votes = self.get_votes(db, capabilities).unwrap_or_default();

            // Later poll-option updates are stored as messages referencing the original poll.
            for vote in votes.iter().rev() {
                // The most recent non-vote message is the latest poll update
                // and contains all of the possible options
                if !vote.is_poll_vote()
                    && let Some(vote_payload) = vote.payload_data(db)
                    && let Ok(update) = Poll::from_payload(&vote_payload)
                {
                    poll = update;
                    break;
                }
            }

            // Poll update messages share the same association field but do not cast votes.
            for vote in &votes {
                if vote.is_poll_vote()
                    && let Some(vote_payload) = vote.payload_data(db)
                {
                    poll.count_votes(&vote_payload)?;
                }
            }

            return Ok(Some(poll));
        }

        Ok(None)
    }

    // MARK: Variant
    /// Classify the message using its associated-message fields and app balloon bundle ID.
    ///
    /// Every message with [edited or unsent](Self::is_edited) parts is
    /// [`Variant::Edited`]; read its app balloon with
    /// [`custom_balloon`](Self::custom_balloon).
    #[must_use]
    pub fn variant(&'_ self) -> Variant<'_> {
        // Edited messages expose their original type through `edited_parts`.
        if self.is_edited() {
            return Variant::Edited;
        }

        // Handle different types of associated message types
        if let Some(associated_message_type) = self.associated_message_type {
            match associated_message_type {
                // Standard iMessages with either text or an app payload.
                0 | 2 | 3 => return self.get_app_variant().unwrap_or(Variant::Normal),
                // Tapbacks, added or removed.
                1000 | 2000..=2007 | 3000..=3007 => {
                    if let Some((action, tapback)) = self.get_tapback() {
                        return Variant::Tapback(self.tapback_index(), action, tapback);
                    }
                }
                // A vote was cast on a poll.
                4000 => return Variant::Vote,
                x => return Variant::Unknown(x),
            }
        }

        // Any other rarer cases belong here
        if self.is_shareplay() {
            return Variant::SharePlay;
        }

        Variant::Normal
    }

    /// Return the app balloon of the message, whatever its edit state.
    ///
    /// For a message with [edited or unsent](Self::is_edited) parts,
    /// [`variant`](Self::variant) is [`Variant::Edited`] and does not name the
    /// balloon. Such a message has one only if its
    /// [`components`](Self::components) include [`BubbleComponent::App`]: after
    /// every part is unsent, the bundle ID left on the row is not content.
    ///
    /// Return `None` for a poll vote or [poll update](Self::is_poll_update):
    /// both belong to the original poll.
    #[must_use]
    pub fn custom_balloon(&self) -> Option<CustomBalloon<'_>> {
        match self.get_app_variant()? {
            Variant::App(balloon) => Some(balloon),
            _ => None,
        }
    }

    /// Classify app-message variants from the balloon bundle ID, whatever the
    /// edit state of the message.
    #[must_use]
    fn get_app_variant(&self) -> Option<Variant<'_>> {
        // Any other type is a tapback, a poll vote, or unknown, whatever its bundle ID.
        if !matches!(self.associated_message_type, Some(0 | 2 | 3)) {
            return None;
        }
        // The bundle ID stays on the row after the app content is unsent.
        if self.is_edited() && !self.components.contains(&BubbleComponent::App) {
            return None;
        }

        let bundle_id = parse_balloon_bundle_id(self.balloon_bundle_id.as_deref())?;
        let custom = match bundle_id {
            "com.apple.messages.URLBalloonProvider" => CustomBalloon::URL,
            "com.apple.Handwriting.HandwritingProvider" => CustomBalloon::Handwriting,
            "com.apple.DigitalTouchBalloonProvider" => CustomBalloon::DigitalTouch,
            "com.apple.PassbookUIService.PeerPaymentMessagesExtension" => CustomBalloon::ApplePay,
            "com.apple.ActivityMessagesApp.MessagesExtension" => CustomBalloon::Fitness,
            "com.apple.mobileslideshow.PhotosMessagesApp" => CustomBalloon::Slideshow,
            "com.apple.SafetyMonitorApp.SafetyMonitorMessages" => CustomBalloon::CheckIn,
            "com.apple.findmy.FindMyMessagesApp" => CustomBalloon::FindMy,
            "com.apple.icloud.apps.messages.business.extension" => CustomBalloon::Business,
            "com.apple.messages.Polls" => {
                // Special case: Check if this is the original poll or an update
                if self
                    .associated_message_guid
                    .as_ref()
                    .is_none_or(|id| id == &self.guid)
                {
                    CustomBalloon::Polls
                } else {
                    return Some(Variant::PollUpdate);
                }
            }
            _ => CustomBalloon::Application(bundle_id),
        };
        Some(Variant::App(custom))
    }

    /// Classify tapback action and type from the associated message type.
    #[must_use]
    fn get_tapback(&self) -> Option<(TapbackAction, Tapback<'_>)> {
        match self.associated_message_type? {
            1000 => Some((TapbackAction::Added, Tapback::Sticker)),
            2000 => Some((TapbackAction::Added, Tapback::Loved)),
            2001 => Some((TapbackAction::Added, Tapback::Liked)),
            2002 => Some((TapbackAction::Added, Tapback::Disliked)),
            2003 => Some((TapbackAction::Added, Tapback::Laughed)),
            2004 => Some((TapbackAction::Added, Tapback::Emphasized)),
            2005 => Some((TapbackAction::Added, Tapback::Questioned)),
            2006 => Some((
                TapbackAction::Added,
                Tapback::Emoji(self.associated_message_emoji.as_deref()),
            )),
            2007 => Some((TapbackAction::Added, Tapback::Sticker)),
            3000 => Some((TapbackAction::Removed, Tapback::Loved)),
            3001 => Some((TapbackAction::Removed, Tapback::Liked)),
            3002 => Some((TapbackAction::Removed, Tapback::Disliked)),
            3003 => Some((TapbackAction::Removed, Tapback::Laughed)),
            3004 => Some((TapbackAction::Removed, Tapback::Emphasized)),
            3005 => Some((TapbackAction::Removed, Tapback::Questioned)),
            3006 => Some((
                TapbackAction::Removed,
                Tapback::Emoji(self.associated_message_emoji.as_deref()),
            )),
            3007 => Some((TapbackAction::Removed, Tapback::Sticker)),
            _ => None,
        }
    }

    /// Parse the announcement represented by this message.
    ///
    /// A [fully unsent](Self::is_fully_unsent) message is an announcement only
    /// if its [`subject`](Self::subject) is absent or empty: Messages still
    /// displays the subject after every part is unsent.
    ///
    /// An event that we do not recognize is an [`Announcement::UnknownEvent`]
    /// only if the row has nothing else to display: no subject and no body
    /// [`components`](Self::components). Otherwise, return `None`: the codes can
    /// belong to a new kind of message, and an announcement would replace its
    /// content. Attachments do not count by themselves, because they are
    /// displayed through the components that refer to them.
    #[must_use]
    pub fn get_announcement(&'_ self) -> Option<Announcement<'_>> {
        if let Some(action) = self.group_action() {
            return Some(Announcement::GroupAction(action));
        }

        if self.is_fully_unsent() && self.subject.as_deref().is_none_or(str::is_empty) {
            return Some(Announcement::FullyUnsent);
        }

        if self.is_kept_message() {
            return Some(Announcement::MessageKept(KeptMessage::from_code(
                self.message_action_type,
            )));
        }

        let unknown = match self.item_type {
            // All type-2 rows are handled in `group_action`; only unmapped type-1 and type-3
            // group events remain here.
            1 | 3 => UnknownEvent::Group {
                item_type: self.item_type,
                group_action_type: self.group_action_type,
            },
            4 if self.shared_location_kind().is_none() => UnknownEvent::Location {
                share_status: self.share_status,
                share_direction: self.share_direction,
            },
            7 => return Some(Announcement::TranscriptSharingStopped),
            8 => return Some(Announcement::EmergencyLocationSent),
            0..=6 => return None,
            other => UnknownEvent::ItemType(other),
        };
        let is_empty =
            self.subject.as_deref().is_none_or(str::is_empty) && self.components.is_empty();
        is_empty.then_some(Announcement::UnknownEvent(unknown))
    }

    /// Parse the message service.
    #[must_use]
    pub fn service(&'_ self) -> Service<'_> {
        Service::from_name(self.service.as_deref())
    }

    /// Parse the message's raw filter category.
    ///
    /// A raw `0` maps to [`FilterAction::Unfiltered`]; an absent or `NULL` value
    /// maps to `None`.
    #[must_use]
    pub fn filter_action(&self) -> Option<FilterAction> {
        FilterAction::from_code(self.filter_action)
    }

    // MARK: BLOBs
    /// Parse the [`MESSAGE_PAYLOAD`] `BLOB` column as a property list.
    ///
    /// Calling this reads a `BLOB` from the database.
    ///
    /// This column contains data used by iMessage app balloons and can be parsed with
    /// [`parse_ns_keyed_archiver()`](crate::util::plist::parse_ns_keyed_archiver).
    pub fn payload_data(&self, db: &Connection) -> Option<Value> {
        // Read the blob into memory first, then parse from a `Cursor`.
        Value::from_reader(Cursor::new(self.raw_payload_data(db)?)).ok()
    }

    /// Read the raw [`MESSAGE_PAYLOAD`] `BLOB` bytes.
    ///
    /// Calling this reads a `BLOB` from the database.
    ///
    /// This column contains data used by [`HandwrittenMessage`](crate::message_types::handwriting::HandwrittenMessage)s.
    pub fn raw_payload_data(&self, db: &Connection) -> Option<Vec<u8>> {
        let mut blob = open_blob(db, MESSAGE, MESSAGE_PAYLOAD, self.rowid.into())?;
        let mut buf = Vec::with_capacity(blob.len());
        blob.read_to_end(&mut buf).ok()?;
        Some(buf)
    }

    /// Parse the [`MESSAGE_SUMMARY_INFO`] `BLOB` column as a property list.
    ///
    /// Calling this reads a `BLOB` from the database.
    ///
    /// This column contains data used by [`edited`](crate::message_types::edited) iMessages.
    pub fn message_summary_info(&self, db: &Connection) -> Option<Value> {
        // Bulk-read the blob, then parse from memory.
        let mut blob = open_blob(db, MESSAGE, MESSAGE_SUMMARY_INFO, self.rowid.into())?;
        let mut buf = Vec::with_capacity(blob.len());
        blob.read_to_end(&mut buf).ok()?;
        Value::from_reader(Cursor::new(buf)).ok()
    }

    // MARK: Expressive
    /// Parse the expressive send effect.
    #[must_use]
    pub fn get_expressive(&'_ self) -> Expressive<'_> {
        match &self.expressive_send_style_id {
            Some(content) => match content.as_str() {
                "com.apple.MobileSMS.expressivesend.gentle" => {
                    Expressive::Bubble(BubbleEffect::Gentle)
                }
                "com.apple.MobileSMS.expressivesend.impact" => {
                    Expressive::Bubble(BubbleEffect::Slam)
                }
                "com.apple.MobileSMS.expressivesend.invisibleink" => {
                    Expressive::Bubble(BubbleEffect::InvisibleInk)
                }
                "com.apple.MobileSMS.expressivesend.loud" => Expressive::Bubble(BubbleEffect::Loud),
                "com.apple.messages.effect.CKConfettiEffect" => {
                    Expressive::Screen(ScreenEffect::Confetti)
                }
                "com.apple.messages.effect.CKEchoEffect" => Expressive::Screen(ScreenEffect::Echo),
                "com.apple.messages.effect.CKFireworksEffect" => {
                    Expressive::Screen(ScreenEffect::Fireworks)
                }
                "com.apple.messages.effect.CKHappyBirthdayEffect" => {
                    Expressive::Screen(ScreenEffect::Balloons)
                }
                "com.apple.messages.effect.CKHeartEffect" => {
                    Expressive::Screen(ScreenEffect::Heart)
                }
                "com.apple.messages.effect.CKLasersEffect" => {
                    Expressive::Screen(ScreenEffect::Lasers)
                }
                "com.apple.messages.effect.CKShootingStarEffect" => {
                    Expressive::Screen(ScreenEffect::ShootingStar)
                }
                "com.apple.messages.effect.CKSparklesEffect" => {
                    Expressive::Screen(ScreenEffect::Sparkles)
                }
                "com.apple.messages.effect.CKSpotlightEffect" => {
                    Expressive::Screen(ScreenEffect::Spotlight)
                }
                _ => Expressive::Unknown(content),
            },
            None => Expressive::None,
        }
    }

    /// Query a single message by [`GUID`](Self::guid).
    ///
    /// The returned message includes parsed [`components`](Self::components)
    /// and [`edited_parts`](Self::edited_parts) when available. Body parsing
    /// failures preserve the row's metadata.
    ///
    /// # Example
    /// ```no_run
    /// use imessage_database::{
    ///     tables::{
    ///         capabilities::Capabilities,
    ///         messages::Message,
    ///         table::get_connection,
    ///     },
    ///     util::dirs::default_db_path,
    /// };
    ///
    /// let db_path = default_db_path().unwrap();
    /// let conn = get_connection(&db_path).unwrap();
    /// let capabilities = Capabilities::determine(&conn).unwrap();
    ///
    /// if let Ok(message) = Message::from_guid("example-guid", &conn, &capabilities) {
    ///     println!("Text: {:?}", message.text);
    ///     println!("Body components: {:#?}", message.components);
    ///     println!("Edit history: {:#?}", message.edited_parts);
    /// }
    /// ```
    pub fn from_guid(
        guid: &str,
        db: &Connection,
        capabilities: &Capabilities,
    ) -> Result<Self, TableError> {
        let mut statement = prepare_message_query(db, capabilities, Some("WHERE m.guid = ?1"))?;

        Message::row(&mut statement, [guid])
    }
}

// MARK: Fixture
#[cfg(test)]
impl Message {
    #[must_use]
    /// Build a blank test message with default values.
    pub fn blank() -> Message {
        use std::vec;

        Message {
            rowid: i32::default(),
            guid: String::default(),
            text: None,
            service: Some("iMessage".to_string()),
            handle_id: Some(i32::default()),
            destination_caller_id: None,
            subject: None,
            date: i64::default(),
            date_read: i64::default(),
            date_delivered: i64::default(),
            is_from_me: false,
            is_read: false,
            item_type: 0,
            other_handle: None,
            share_status: 0,
            share_direction: None,
            group_title: None,
            group_action_type: 0,
            message_action_type: None,
            error: 0,
            associated_message_guid: None,
            associated_message_type: None,
            balloon_bundle_id: None,
            expressive_send_style_id: None,
            thread_originator_guid: None,
            thread_originator_part: None,
            date_edited: 0,
            associated_message_emoji: None,
            chat_id: None,
            num_attachments: 0,
            deleted_from: None,
            num_replies: 0,
            filter_action: None,
            filter_sub_action: None,
            components: vec![],
            edited_parts: None,
            is_unattributed: false,
            conversation_av_mode: None,
            has_translation: false,
        }
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use rusqlite::Connection;

    use crate::tables::messages::Message;

    fn diagnostic_db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "
            CREATE TABLE message (
                ROWID INTEGER PRIMARY KEY,
                date INTEGER
            );
            CREATE TABLE chat_message_join (
                chat_id INTEGER,
                message_id INTEGER
            );
            INSERT INTO message (ROWID, date) VALUES (1, 10), (2, 20);
            INSERT INTO chat_message_join (chat_id, message_id) VALUES (1, 1);
            ",
        )
        .unwrap();
        db
    }

    #[test]
    fn diagnostic_omits_recoverable_count_when_table_is_missing() {
        let db = diagnostic_db();

        let diagnostic = Message::run_diagnostic(&db).unwrap();

        assert_eq!(diagnostic.total_messages, 2);
        assert_eq!(diagnostic.messages_without_chat, 1);
        assert_eq!(diagnostic.recoverable_messages, None);
    }

    #[test]
    fn diagnostic_counts_recoverable_messages_when_table_exists() {
        let db = diagnostic_db();
        db.execute_batch(
            "
            CREATE TABLE chat_recoverable_message_join (
                chat_id INTEGER,
                message_id INTEGER
            );
            INSERT INTO chat_recoverable_message_join (chat_id, message_id) VALUES (1, 2);
            ",
        )
        .unwrap();

        let diagnostic = Message::run_diagnostic(&db).unwrap();

        assert_eq!(diagnostic.recoverable_messages, Some(1));
    }
}

#[cfg(test)]
mod shared_location_tests {
    use crate::tables::messages::{Message, models::SharedLocation};

    fn location(status: i32, direction: Option<i32>) -> Message {
        let mut message = Message::blank();
        message.item_type = 4;
        message.share_status = status;
        message.share_direction = direction;
        message
    }

    #[test]
    fn maps_status_and_direction_zero_or_one() {
        for direction in [0, 1] {
            assert_eq!(
                location(0, Some(direction)).shared_location_kind(),
                Some(SharedLocation::Started)
            );
            assert_eq!(
                location(1, Some(direction)).shared_location_kind(),
                Some(SharedLocation::Stopped)
            );
        }
    }

    #[test]
    fn maps_null_direction_as_zero() {
        assert_eq!(
            location(1, None).shared_location_kind(),
            Some(SharedLocation::Stopped)
        );
    }

    #[test]
    fn null_direction_has_the_same_sender_as_zero() {
        for (other_handle, is_from_me) in [(None, false), (Some(0), false), (Some(7), true)] {
            for direction in [None, Some(0)] {
                let mut message = location(0, direction);
                message.other_handle = other_handle;
                assert_eq!(
                    message.is_from_me(),
                    is_from_me,
                    "{other_handle:?}, {direction:?}"
                );
            }
        }

        let mut received = location(0, Some(1));
        received.other_handle = Some(7);
        assert!(!received.is_from_me());

        let mut other_type = location(0, None);
        other_type.other_handle = Some(7);
        other_type.item_type = 0;
        assert!(!other_type.is_from_me());
    }

    #[test]
    fn maps_regardless_of_group_action_type() {
        let mut message = location(1, Some(0));
        message.group_action_type = 1;
        assert_eq!(
            message.shared_location_kind(),
            Some(SharedLocation::Stopped)
        );
    }

    #[test]
    fn leaves_other_status_or_direction_unmapped() {
        assert_eq!(location(2, Some(0)).shared_location_kind(), None);
        assert_eq!(location(0, Some(2)).shared_location_kind(), None);
    }
}
