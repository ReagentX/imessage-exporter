use std::{
    collections::{
        HashMap, HashSet,
        hash_map::Entry::{Occupied, Vacant},
    },
    fs::File,
    io::{BufWriter, IsTerminal, Write, stderr},
    path::PathBuf,
};

use imessage_database::tables::messages::Message;

use crate::{
    app::{
        error::RuntimeError,
        progress::ExportProgress,
        runtime::{Config, ORPHANED},
    },
    exporters::{
        formatter::{MessageFormatter, RenderContext},
        shared::{
            date_span::{DateSpan, Timestamp},
            transcript::introduction_name,
        },
    },
};

/// Capacity for each chat file's [`BufWriter`].
const FILE_BUFFER_CAPACITY: usize = 64 * 1024;

/// Shared per-export mutable state held by every concrete `MessageWriter`.
/// Holds the file cache (one [`BufWriter`] per chatroom), the writer for
/// messages that don't belong to a chat, and the progress bar. The owning
/// formatter struct adds only the `&'a Config` reference and the
/// format-specific hooks declared on [`MessageWriter`].
pub struct ExportState {
    /// One open [`BufWriter`] per resolved chat filename.
    pub files: HashMap<String, BufWriter<File>>,
    /// Cache each chat's resolved filename by chat rowid
    pub route: HashMap<i32, String>,
    /// First-seen filename for each lowercased key.
    ///
    /// Case-insensitive filesystems map these names to one file, so they need one writer.
    canonical: HashMap<String, String>,
    /// Shared emergency transcripts whose introduction is written, as the
    /// deduplicated chat ID and the chat identifier.
    ///
    /// Several chat rows can share one file. Count rows with the same
    /// identifier as one transcript, and introduce each identifier separately.
    introduced: HashSet<(i32, String)>,
    /// Destination for messages that don't have a conversation route. Held in
    /// an [`Option`] so [`ExportState::finish`] can drop the writer before the
    /// file is stamped.
    pub orphaned: Option<BufWriter<File>>,
    /// Path to the orphaned file, retained for stamping after its writer drops.
    pub orphaned_path: PathBuf,
    /// Drives the on-screen progress indicator.
    pub pb: ExportProgress,
    /// Message date span per chat file, keyed like [`Self::files`]. Populated
    /// only when `use_message_times` is set.
    spans: HashMap<String, DateSpan>,
    /// Message date span for the orphaned file. The file opens eagerly, but
    /// stays unstamped when no message routes to it.
    orphaned_span: Option<DateSpan>,
}

impl ExportState {
    /// Open the orphaned file (creating it if missing) under
    /// `config.options.export_path` with the supplied extension, then build
    /// the empty file cache and progress bar.
    pub fn new(config: &Config, extension: &str) -> Result<Self, RuntimeError> {
        let mut orphaned_path = config.options.export_path.clone();
        orphaned_path.push(ORPHANED);
        orphaned_path.set_extension(extension);
        let file = File::options()
            .append(true)
            .create(true)
            .open(&orphaned_path)?;
        // `--no-progress` forces off; otherwise show only when stderr is a TTY
        // so headless invocations (CI, redirects to logfiles) stay clean.
        let pb_enabled = config.options.show_progress && stderr().is_terminal();
        Ok(Self {
            files: HashMap::new(),
            route: HashMap::new(),
            canonical: HashMap::new(),
            introduced: HashSet::new(),
            orphaned: Some(BufWriter::with_capacity(FILE_BUFFER_CAPACITY, file)),
            orphaned_path,
            pb: ExportProgress::new(pb_enabled),
            spans: HashMap::new(),
            orphaned_span: None,
        })
    }

    /// Widen the chat file's span to cover `at`, allocating the key only the
    /// first time a message lands in that file.
    fn record_chat(&mut self, filename: &str, at: Timestamp) {
        match self.spans.get_mut(filename) {
            Some(span) => span.extend(at),
            None => {
                self.spans.insert(filename.to_string(), DateSpan::new(at));
            }
        }
    }

    /// Widen the orphaned file's span to cover `at`.
    fn record_orphaned(&mut self, at: Timestamp) {
        match &mut self.orphaned_span {
            Some(span) => span.extend(at),
            None => self.orphaned_span = Some(DateSpan::new(at)),
        }
    }

    /// Drop every writer, then stamp each file with a recorded date span.
    ///
    /// Call-site details:
    /// - Write and flush footers first so buffered output cannot replace the
    ///   stamped modification time. Dropping a [`BufWriter`] discards flush
    ///   errors.
    /// - Files with no recorded span in the current export are left untouched,
    ///   including the orphaned file when no message routes to it.
    /// - Only files are stamped. Their parent directories remain unchanged.
    /// - No span is ever recorded while `use_message_times` is off, so this
    ///   stamps nothing in that case.
    fn finish(&mut self, config: &Config) {
        self.files.clear();
        self.orphaned = None;

        for (filename, span) in self.spans.drain() {
            span.apply(&config.options.export_path.join(filename));
        }
        if let Some(span) = self.orphaned_span.take() {
            span.apply(&self.orphaned_path);
        }
    }
}

/// Convert the message date into a file-span timestamp.
///
/// A date that [`Message::date`] cannot convert contributes nothing to the span.
fn message_timestamp(message: &Message) -> Option<Timestamp> {
    let date = message.date().ok()?;
    Some((date.timestamp(), date.timestamp_subsec_nanos()))
}

/// Return the cached orphaned writer, reopening the file for append if absent.
fn orphaned_writer(state: &mut ExportState) -> Result<&mut BufWriter<File>, RuntimeError> {
    let writer = match state.orphaned.take() {
        Some(writer) => writer,
        None => {
            let file = File::options()
                .append(true)
                .create(true)
                .open(&state.orphaned_path)?;
            BufWriter::with_capacity(FILE_BUFFER_CAPACITY, file)
        }
    };
    Ok(state.orphaned.insert(writer))
}

/// Format-specific hooks consumed by [`run_export`] and
/// [`get_or_create_file_for`]. Implementers hold the [`&'a Config`] and an
/// [`ExportState`], plus a small set of format-specific constants and
/// header/footer hooks.
pub trait MessageWriter<'a>: MessageFormatter<'a> {
    /// Format label substituted into the `"Exporting to … as <label>…"`
    /// status line (e.g. the file-extension name of the output format).
    const LABEL: &'static str;
    /// Initial capacity for the per-message buffer reused across iterations.
    const BUFFER_CAPACITY: usize;

    /// Access the per-export config (route resolution, database, options).
    fn config(&self) -> &'a Config;

    /// Borrow the shared per-export mutable state.
    fn state(&self) -> &ExportState;

    /// Mutably borrow the shared per-export mutable state.
    fn state_mut(&mut self) -> &mut ExportState;

    /// Write a per-file header. Called once for the orphaned file at the
    /// start of [`run_export`] and once when each chat file is first opened
    /// (skipped if the file already exists on disk, to avoid duplicate
    /// headers on group-name collisions). Return `Ok(())` to emit nothing.
    fn write_file_header(file: &mut BufWriter<File>) -> Result<(), RuntimeError>;

    /// Write a per-file footer. Called for every cached chat file and the
    /// orphaned file after iteration ends. Return `Ok(())` to emit nothing.
    fn write_file_footer(file: &mut BufWriter<File>) -> Result<(), RuntimeError>;

    /// Optional notice printed once before per-file footers are written.
    /// Return `None` to suppress the notice.
    fn footer_notice() -> Option<&'static str>;
}

/// Resolve the `BufWriter` for `message`, creating the chat file (and writing
/// its header) on first sight. Messages without a conversation route to the
/// shared orphaned writer.
///
/// For the first message of a shared emergency transcript, write the
/// introduction before returning the writer.
///
/// With `use_message_times` set, this also extends the destination file's date
/// span. Callers invoke it only for rendered messages.
pub fn get_or_create_file_for<'a, 'b, W>(
    writer: &'b mut W,
    message: &Message,
) -> Result<&'b mut BufWriter<File>, RuntimeError>
where
    W: MessageWriter<'a>,
{
    let config = writer.config();
    // Skip date conversion when the export will not apply the resulting span.
    let at = config
        .options
        .use_message_times
        .then(|| message_timestamp(message))
        .flatten();
    match config.conversation(message) {
        Some((chatroom, conversation_id)) => {
            let chatroom_rowid = chatroom.rowid;
            let needs_introduction = chatroom.is_emergency_transcript()
                && writer
                    .state_mut()
                    .introduced
                    .insert((*conversation_id, chatroom.chat_identifier.clone()));
            let introduction = needs_introduction.then(|| {
                let mut out = String::new();
                writer
                    .format_transcript_introduction(introduction_name(chatroom, config), &mut out);
                out
            });
            let state = writer.state_mut();
            // Reuse the chat's filename if we've already resolved it; otherwise
            // compute it once and memoize. `config`/`chatroom` are `&'a` and
            // independent of the `state` borrow.
            let filename = match state.route.get(&chatroom_rowid) {
                Some(name) => name.clone(),
                None => {
                    let name = config.filename(chatroom);
                    let name = state
                        .canonical
                        .entry(name.to_lowercase())
                        .or_insert(name)
                        .clone();
                    state.route.insert(chatroom_rowid, name.clone());
                    name
                }
            };
            if let Some(at) = at {
                state.record_chat(&filename, at);
            }
            let file = match state.files.entry(filename) {
                Occupied(entry) => entry.into_mut(),
                Vacant(entry) => {
                    let mut path = config.options.export_path.clone();
                    path.push(entry.key());
                    // If the file already exists, don't write the headers again.
                    // This can happen if multiple chats use the same group name.
                    let file_exists = path.exists();
                    let file = File::options().append(true).create(true).open(&path)?;
                    let mut buf = BufWriter::with_capacity(FILE_BUFFER_CAPACITY, file);
                    if !file_exists {
                        W::write_file_header(&mut buf)?;
                    }
                    entry.insert(buf)
                }
            };
            if let Some(introduction) = introduction {
                file.write_all(introduction.as_bytes())?;
            }
            Ok(file)
        }
        None => {
            let state = writer.state_mut();
            if let Some(at) = at {
                state.record_orphaned(at);
            }
            orphaned_writer(state)
        }
    }
}

fn advance_progress(pb: &ExportProgress, current_message: &mut u64) {
    *current_message += 1;
    if current_message.is_multiple_of(99) {
        pb.set_position(*current_message);
    }
}

/// Stream every message in the database, dispatching announcements and
/// regular messages to `writer.format_announcement` /
/// `writer.format_message_into`. Tapbacks, poll votes and poll updates are
/// rendered in context by their parent messages, so they're skipped here.
/// Duplicate ROWIDs are dropped (see [issue #135]).
///
/// Per-message formatting errors (corrupt edited blobs, unparseable balloons,
/// etc.) are caught, logged to `stderr` (with `rowid` + `guid`), and tallied. The
/// export continues for the remaining messages. A one-line summary is emitted
/// after the progress bar only when one or more messages were skipped.
/// Row-deserialization errors and I/O errors remain fatal.
///
/// With `use_message_times` set, teardown stamps each transcript that received
/// a message during the current export: creation time from its earliest
/// rendered message and modification time from its latest. Writers are dropped
/// first. Directories remain unchanged, and metadata failures do not fail the
/// export.
///
/// [issue #135]: https://github.com/ReagentX/imessage-exporter/issues/135
pub fn run_export<'a, W>(writer: &mut W) -> Result<(), RuntimeError>
where
    W: MessageWriter<'a>,
{
    eprintln!(
        "Exporting to {} as {}...",
        writer.config().options.export_path.display(),
        W::LABEL,
    );

    W::write_file_header(orphaned_writer(writer.state_mut())?)?;

    let mut current_message_row = -1;
    let mut current_message = 0;
    let mut failures: u64 = 0;
    let total_messages = Message::get_count(
        writer.config().data_source.db(),
        &writer.config().data_source.capabilities,
        &writer.config().options.query_context,
    )?;
    writer.state().pb.start(total_messages);

    let mut statement = Message::stream_rows(
        writer.config().data_source.db(),
        &writer.config().data_source.capabilities,
        &writer.config().options.query_context,
    )?;

    // Reused across iterations so each message doesn't allocate a fresh
    // output buffer. Capacity grows naturally to fit the largest message
    // and `clear()` retains it.
    let mut msg_buf = String::with_capacity(W::BUFFER_CAPACITY);
    for message in Message::rows(&mut statement, [])? {
        let msg = message?;

        // Early escape if we try and render the same message GUID twice
        // See https://github.com/ReagentX/imessage-exporter/issues/135
        if msg.rowid == current_message_row {
            advance_progress(&writer.state().pb, &mut current_message);
            continue;
        }
        current_message_row = msg.rowid;

        // Tapbacks, poll votes, and poll updates are rendered in context by
        // their parent messages, never at the top level, so we can skip them here
        if !msg.is_edited() && (msg.is_tapback() || msg.is_poll_vote() || msg.is_poll_update()) {
            advance_progress(&writer.state().pb, &mut current_message);
            continue;
        }

        if msg.is_announcement() {
            msg_buf.clear();
            writer.format_announcement(&msg, &mut msg_buf);
            let file = get_or_create_file_for(writer, &msg)?;
            file.write_all(msg_buf.as_bytes())?;
        }
        // Message tapbacks and poll votes are rendered in context, so no need to render them separately
        else if !msg.is_tapback() && !msg.is_poll_vote() && !msg.is_poll_update() {
            msg_buf.clear();
            match writer.format_message_into(&msg, RenderContext::TopLevel, &mut msg_buf) {
                Ok(()) => {
                    let file = get_or_create_file_for(writer, &msg)?;
                    file.write_all(msg_buf.as_bytes())?;
                }
                Err(why) => {
                    failures += 1;
                    eprintln!(
                        "Skipping message (rowid={}, guid={}): {}",
                        msg.rowid, msg.guid, why
                    );
                }
            }
        }
        advance_progress(&writer.state().pb, &mut current_message);
    }
    writer.state().pb.finish();

    if failures > 0 {
        eprintln!("{failures} messages skipped due to formatting errors.");
    }

    if let Some(notice) = W::footer_notice() {
        eprintln!("{notice}");
    }
    let config = writer.config();
    let state = writer.state_mut();
    for file in state.files.values_mut() {
        W::write_file_footer(file)?;
        // Surface flush errors (disk full, quota, unmount, NFS hiccup) here
        // rather than letting `BufWriter::Drop` discard them silently.
        file.flush()?;
    }
    let orphaned = orphaned_writer(state)?;
    W::write_file_footer(orphaned)?;
    orphaned.flush()?;

    // Stamp only after every footer write and checked flush succeeds.
    state.finish(config);

    Ok(())
}

// MARK: Tests
#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeSet,
        fs::{File, metadata, read, read_dir, read_to_string},
        io::{BufWriter, Write},
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    use imessage_database::{
        rusqlite::{Connection, params},
        tables::{chat::Chat, messages::Message},
    };

    use crate::{
        Config, HTML, Options, TXT,
        app::{contacts::Name, export_type::ExportType, runtime::ORPHANED},
        exporters::shared::{
            driver::{MessageWriter, get_or_create_file_for, run_export},
            test_support::{
                ORDINARY, PERSON, SAMPLE_DATE_LATER, SERVICES, TRANSCRIPT, insert_message,
                transcript_config, unsent_summary,
            },
        },
    };

    /// Whole Unix seconds, so no assertion can trip over a filesystem that
    /// truncates sub-second precision.
    fn seconds(time: SystemTime) -> i64 {
        time.duration_since(UNIX_EPOCH)
            .expect("time is after the Unix epoch")
            .as_secs() as i64
    }

    /// Read the fixture's earliest and latest message dates through the same
    /// conversion path as the exporter.
    fn expected_span(config: &Config) -> (i64, i64) {
        let mut statement = Message::stream_rows(
            config.data_source.db(),
            &config.data_source.capabilities,
            &config.options.query_context,
        )
        .unwrap();
        let dates: Vec<i64> = Message::rows(&mut statement, [])
            .unwrap()
            .map(|message| message.unwrap().date().unwrap().timestamp())
            .collect();
        (
            *dates.iter().min().expect("fixture has messages"),
            *dates.iter().max().expect("fixture has messages"),
        )
    }

    /// The fixture's `chat` and `chat_message_join` tables are empty, so every
    /// message routes here.
    fn orphaned_file(config: &Config, extension: &str) -> PathBuf {
        config
            .options
            .export_path
            .join(format!("{ORPHANED}.{extension}"))
    }

    #[test]
    fn can_stamp_export_with_message_times() {
        let mut options = Options::fake_options(ExportType::Txt);
        options.use_message_times = true;
        let config = Config::fake_app(options);

        let (earliest, latest) = expected_span(&config);
        assert_ne!(
            earliest, latest,
            "fixture must span two distinct dates to catch first-seen/last-seen bugs"
        );

        let mut exporter = TXT::new(&config).unwrap();
        run_export(&mut exporter).unwrap();

        let metadata = metadata(orphaned_file(&config, "txt")).unwrap();
        assert!(metadata.len() > 0, "export wrote no messages");
        assert_eq!(seconds(metadata.modified().unwrap()), latest);

        // Birth time is settable only on macOS and Windows.
        #[cfg(any(target_vendor = "apple", windows))]
        assert_eq!(seconds(metadata.created().unwrap()), earliest);
    }

    /// HTML writes a footer after the last message; stamping before that write
    /// would replace the expected modification time.
    #[test]
    fn can_stamp_html_export_with_message_times() {
        let mut options = Options::fake_options(ExportType::Html);
        options.use_message_times = true;
        let config = Config::fake_app(options);

        let (earliest, latest) = expected_span(&config);
        assert_ne!(
            earliest, latest,
            "fixture must span two distinct dates to catch first-seen/last-seen bugs"
        );

        let mut exporter = HTML::new(&config).unwrap();
        run_export(&mut exporter).unwrap();

        let metadata = metadata(orphaned_file(&config, "html")).unwrap();
        assert!(metadata.len() > 0, "export wrote no messages");
        assert_eq!(seconds(metadata.modified().unwrap()), latest);

        // Birth time is settable only on macOS and Windows.
        #[cfg(any(target_vendor = "apple", windows))]
        assert_eq!(seconds(metadata.created().unwrap()), earliest);
    }

    #[test]
    fn cannot_stamp_export_without_message_times() {
        let options = Options::fake_options(ExportType::Txt);
        assert!(!options.use_message_times);
        let config = Config::fake_app(options);

        let (_, latest) = expected_span(&config);
        let before = seconds(SystemTime::now());

        let mut exporter = TXT::new(&config).unwrap();
        run_export(&mut exporter).unwrap();

        let modified = seconds(
            metadata(orphaned_file(&config, "txt"))
                .unwrap()
                .modified()
                .unwrap(),
        );
        assert_ne!(modified, latest);
        assert!(
            modified >= before,
            "unstamped file should keep its wall-clock mtime: {modified} < {before}"
        );
    }

    #[test]
    fn cannot_stamp_file_without_messages() {
        let mut options = Options::fake_options(ExportType::Txt);
        options.use_message_times = true;
        // Exclude every fixture message; the orphaned file is still created.
        options
            .query_context
            .set_start("2100-01-01", &options.timezone)
            .unwrap();
        let config = Config::fake_app(options);

        let before = seconds(SystemTime::now());

        let mut exporter = TXT::new(&config).unwrap();
        run_export(&mut exporter).unwrap();

        let metadata = metadata(orphaned_file(&config, "txt")).unwrap();
        assert_eq!(metadata.len(), 0);
        assert!(
            seconds(metadata.modified().unwrap()) >= before,
            "an empty file must keep its real timestamps"
        );
    }

    fn add_case_colliding_chats(config: &mut Config) {
        for (rowid, name) in [(1, "Apple"), (2, "apple")] {
            config.chatrooms.insert(
                rowid,
                Chat {
                    rowid,
                    chat_identifier: name.to_string(),
                    service_name: Some("SMS".to_string()),
                    display_name: None,
                    is_filtered: None,
                    is_blackholed: None,
                    is_pending_review: None,
                },
            );
            config.real_chatrooms.insert(rowid, rowid);
            config
                .chatroom_participants
                .insert(rowid, BTreeSet::from([rowid]));
            config.real_participants.insert(rowid, rowid);
            config.participants.insert(rowid, Name::fake_name(name));
        }
    }

    fn message_in(chat_id: i32, date: i64) -> Message {
        Message {
            chat_id: Some(chat_id),
            date,
            ..Config::fake_message()
        }
    }

    #[test]
    fn can_share_one_writer_for_case_colliding_filenames() {
        let mut options = Options::fake_options(ExportType::Txt);
        options.use_message_times = true;
        let mut config = Config::fake_app(options);
        add_case_colliding_chats(&mut config);
        assert_eq!(
            config.filename(&config.chatrooms[&1]).to_lowercase(),
            config.filename(&config.chatrooms[&2]).to_lowercase(),
            "fixture must produce filenames that differ only by case"
        );

        let mut exporter = TXT::new(&config).unwrap();
        get_or_create_file_for(&mut exporter, &message_in(1, 0)).unwrap();
        get_or_create_file_for(&mut exporter, &message_in(2, 1_000_000_000)).unwrap();

        let state = exporter.state();
        assert_eq!(state.route[&1], "Apple.txt", "first-seen spelling wins");
        assert_eq!(state.route[&2], "Apple.txt");
        assert_eq!(state.files.len(), 1);
        assert_eq!(state.spans.len(), 1, "one span covers both chats");
    }

    #[test]
    fn can_write_one_well_formed_html_file_for_case_colliding_filenames() {
        let mut config = Config::fake_app(Options::fake_options(ExportType::Html));
        add_case_colliding_chats(&mut config);

        let mut exporter = HTML::new(&config).unwrap();
        for (chat_id, marker) in [(1, "<p>first</p>"), (2, "<p>second</p>")] {
            get_or_create_file_for(&mut exporter, &message_in(chat_id, 0))
                .unwrap()
                .write_all(marker.as_bytes())
                .unwrap();
        }
        run_export(&mut exporter).unwrap();

        // Check the directory as well as the contents: with separate writers
        // on a case-sensitive filesystem, we would create two chat files.
        let orphaned = format!("{ORPHANED}.html");
        let chat_files: Vec<String> = read_dir(&config.options.export_path)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| *name != orphaned)
            .collect();
        assert_eq!(chat_files, ["Apple.html"]);

        let html = read_to_string(config.options.export_path.join("Apple.html")).unwrap();
        assert_eq!(html.matches("<html>").count(), 1, "{html}");
        assert_eq!(html.matches("</body></html>").count(), 1, "{html}");
        assert!(html.starts_with("<html>"), "{html}");
        assert!(html.ends_with("</body></html>"), "{html}");
        let first = html.find("<p>first</p>").expect("first chat written");
        let second = html.find("<p>second</p>").expect("second chat written");
        assert!(first < second, "messages stay in database order");
    }

    /// Text of the introduction for a person named Jane Doe.
    const INTRODUCTION: [&str; 2] = [
        "Jane Doe has contacted emergency services via satellite and cannot receive calls or text messages at this time. You\u{2019}re receiving this transcript because Jane Doe has listed you as an emergency contact.",
        "There may be delays due to satellite connection.",
    ];

    /// Export a [`transcript_config`] database with a person named Jane Doe.
    fn export_transcript(export_type: ExportType, insert: impl FnOnce(&Connection)) -> Config {
        let config = transcript_config(export_type, "Jane Doe", insert);
        export(&config);
        config
    }

    fn export(config: &Config) {
        match config.options.export_type.as_ref().unwrap() {
            ExportType::Txt => run_export(&mut TXT::new(config).unwrap()).unwrap(),
            ExportType::Html => run_export(&mut HTML::new(config).unwrap()).unwrap(),
        }
    }

    fn read_chat(config: &Config, chat: i32) -> String {
        let filename = config.filename(&config.chatrooms[&chat]);
        read_to_string(config.options.export_path.join(filename)).unwrap()
    }

    /// Messages from both senders in a transcript, the end of sharing, and
    /// labelled messages in an ordinary chat.
    fn insert_conversations(db: &Connection) {
        insert_message(db, 1, TRANSCRIPT, PERSON, "Medical ID: Jane Doe", Some(2));
        insert_message(db, 2, TRANSCRIPT, PERSON, "I fell & can't walk", Some(1));
        insert_message(db, 3, TRANSCRIPT, SERVICES, "Help is on the way", Some(1));
        insert_message(db, 4, TRANSCRIPT, PERSON, "Thank you", None);
        insert_message(db, 5, TRANSCRIPT, PERSON, "", None);
        db.execute_batch("UPDATE message SET item_type = 7, text = NULL WHERE ROWID = 5;")
            .unwrap();
        insert_message(db, 6, ORDINARY, PERSON, "I'm home", Some(1));
        insert_message(db, 7, ORDINARY, 0, "Call me", Some(1));
    }

    #[test]
    fn can_export_txt_emergency_transcript() {
        let config = export_transcript(ExportType::Txt, insert_conversations);

        let [first, second] = INTRODUCTION;
        let expected = format!(
            "{first}

{second}

May 17, 2022  5:30:42 PM
Information sent to dispatcher
Medical ID: Jane Doe

May 17, 2022  5:31:42 PM
Jane Doe to: Emergency Services
I fell & can't walk

May 17, 2022  5:32:42 PM
Emergency Services
Help is on the way

May 17, 2022  5:33:42 PM
Jane Doe
Thank you

May 17, 2022  5:34:42 PM Jane Doe stopped sharing Emergency SOS transcript of this conversation with you.

"
        );
        assert_eq!(read_chat(&config, TRANSCRIPT), expected);

        let expected = "May 17, 2022  5:35:42 PM
Jane Doe
I'm home

May 17, 2022  5:36:42 PM
Me
Call me

";
        assert_eq!(read_chat(&config, ORDINARY), expected);
    }

    #[test]
    fn can_export_html_emergency_transcript() {
        let config = export_transcript(ExportType::Html, insert_conversations);

        let header_path = config.options.export_path.join("header");
        let mut header = BufWriter::new(File::create(&header_path).unwrap());
        HTML::write_file_header(&mut header).unwrap();
        header.flush().unwrap();
        let header = read_to_string(header_path).unwrap();

        let message = |rowid: i32, class: &str, time: &str, sender: &str, text: &str| {
            format!(
                "<div class=\"message\">\n    <div class=\"{class}\">\n        <p>\n            <span class=\"timestamp\">\n                <a title=\"Reveal in Messages app\" href=\"sms://open?message-guid=guid-{rowid}\">May 17, 2022  {time}</a>\n                \n            </span>\n            \n            <span class=\"sender\">{sender}</span>\n        </p>\n        \n        \n        \n        \n        \n        <hr>\n<div class=\"message_part\">\n    <span class=\"bubble\">{text}</span>\n    </div>\n\n        \n        \n    </div>\n</div>\n"
            )
        };

        let [first, second] = INTRODUCTION;
        let expected = [
            header.clone(),
            format!(
                "\n<div class=\"announcement\">\n    <p>{first}</p>\n    <br>\n    <p>{second}</p>\n</div>\n"
            ),
            message(1, "received", "5:30:42 PM", "Information sent to dispatcher", "Medical ID: Jane Doe"),
            message(2, "received", "5:31:42 PM", "Jane Doe to: Emergency Services", "I fell &amp; can&apos;t walk"),
            message(3, "received", "5:32:42 PM", "Emergency Services", "Help is on the way"),
            message(4, "received", "5:33:42 PM", "Jane Doe", "Thank you"),
            "\n<div class=\"announcement\">\n    <p><span class=\"timestamp\">May 17, 2022  5:34:42 PM</span> Jane Doe stopped sharing Emergency SOS transcript of this conversation with you.</p>\n</div>\n".to_string(),
            "</body></html>".to_string(),
        ]
        .concat();
        assert_eq!(read_chat(&config, TRANSCRIPT), expected);

        let expected = [
            header,
            message(6, "received", "5:35:42 PM", "Jane Doe", "I&apos;m home"),
            message(7, "sent iMessage", "5:36:42 PM", "Me", "Call me"),
            "</body></html>".to_string(),
        ]
        .concat();
        assert_eq!(read_chat(&config, ORDINARY), expected);
    }

    /// Three unknown events, each with nothing else on the row, then with only
    /// a subject, only text, and only an attachment.
    #[test]
    fn unknown_events_with_content_export_as_messages() {
        let events = [
            ("item_type = 9", "Unknown event (item_type 9)."),
            (
                "item_type = 3, group_action_type = 8",
                "Unknown group event (item_type 3, group_action_type 8).",
            ),
            (
                "item_type = 4, share_status = 2",
                "Unknown location sharing event (share_status 2, share_direction 0).",
            ),
        ];
        let contents = [
            ("text = NULL", None),
            ("text = NULL, subject = 'A subject'", Some("A subject")),
            ("text = 'Some text'", Some("Some text")),
            ("text = '\u{FFFC}'", Some("/photos/photo.jpg")),
        ];
        let insert = |db: &Connection| {
            db.execute_batch(
                "INSERT INTO attachment (ROWID, guid, original_guid, filename, mime_type)
                 VALUES (100, 'photo', 'photo', '/photos/photo.jpg', 'image/jpeg');",
            )
            .unwrap();
            let mut rowid = 0;
            for (event, _) in events {
                for (content, _) in contents {
                    rowid += 1;
                    insert_message(db, rowid, ORDINARY, PERSON, "", None);
                    db.execute_batch(&format!(
                        "UPDATE message SET {event}, {content} WHERE ROWID = {rowid};"
                    ))
                    .unwrap();
                }
                db.execute(
                    "INSERT INTO message_attachment_join (message_id, attachment_id)
                     VALUES (?1, 100)",
                    [rowid],
                )
                .unwrap();
            }
        };

        let mut expected = String::new();
        let mut minute = 29;
        for (_, announcement) in events {
            for (_, content) in contents {
                minute += 1;
                expected.push_str(&format!("May 17, 2022  5:{minute}:42 PM"));
                expected.push_str(&match content {
                    None => format!(" {announcement}\n\n"),
                    Some(content) => format!("\nJane Doe\n{content}\n\n"),
                });
            }
        }
        let config = export_transcript(ExportType::Txt, insert);
        assert_eq!(read_chat(&config, ORDINARY), expected);

        let config = export_transcript(ExportType::Html, insert);
        let actual = read_chat(&config, ORDINARY);
        for (_, announcement) in events {
            assert_eq!(actual.matches(announcement).count(), 1, "{announcement}");
        }
        for (content, count) in [
            ("<div class=\"announcement\">", 3),
            ("<div class=\"message\">", 9),
            ("<span class=\"subject\">A subject</span>", 3),
            ("<span class=\"bubble\">Some text</span>", 3),
            ("<img src=\"/photos/photo.jpg\"", 3),
        ] {
            assert_eq!(actual.matches(content).count(), count, "{content}");
        }
    }

    #[test]
    fn shared_location_without_a_direction_names_the_same_sender_as_zero() {
        let insert = |db: &Connection| {
            for (rowid, direction) in [(1, Some(0)), (2, None), (3, Some(1))] {
                insert_message(db, rowid, ORDINARY, PERSON, "", None);
                db.execute(
                    "UPDATE message SET text = NULL, item_type = 4, other_handle = ?2,
                         share_direction = ?3
                     WHERE ROWID = ?1",
                    params![rowid, PERSON, direction],
                )
                .unwrap();
            }
        };

        let config = export_transcript(ExportType::Txt, insert);
        assert_eq!(
            read_chat(&config, ORDINARY),
            "May 17, 2022  5:30:42 PM
Me
Started sharing location!

May 17, 2022  5:31:42 PM
Me
Started sharing location!

May 17, 2022  5:32:42 PM
Jane Doe
Started sharing location!

"
        );

        let config = export_transcript(ExportType::Html, insert);
        let actual = read_chat(&config, ORDINARY);
        for (content, count) in [
            ("<div class=\"sent iMessage\">", 2),
            ("<span class=\"sender\">Me</span>", 2),
            ("<div class=\"received\">", 1),
            ("<span class=\"sender\">Jane Doe</span>", 1),
            ("Started sharing location!", 3),
        ] {
            assert_eq!(actual.matches(content).count(), count, "{content}");
        }
    }

    /// A poll, an update to it, and a vote are exported as one message, with the
    /// same edit on all three rows or none.
    #[test]
    fn edited_polls_export_once_with_their_votes() {
        let fixture =
            |path| read(format!("../imessage-database/test_data/{path}")).expect("fixture exists");
        let body = fixture("typedstream/AppMessage");
        let poll = fixture("app_message/PollCreate.plist");
        let vote = fixture("app_message/PollVote.plist");
        let one_of_two_unsent = Some(unsent_summary(2, &[0]));

        let mut unedited = None;
        for (date_edited, summary) in [
            (0, None),
            (SAMPLE_DATE_LATER, None),
            (0, one_of_two_unsent.clone()),
            (SAMPLE_DATE_LATER, one_of_two_unsent),
        ] {
            let insert = |db: &Connection| {
                for (rowid, associated_type, target, payload) in [
                    (1, 0, None, &poll),
                    (2, 2, Some("guid-1"), &poll),
                    (3, 4000, Some("guid-1"), &vote),
                ] {
                    insert_message(db, rowid, ORDINARY, PERSON, "", None);
                    db.execute(
                        "UPDATE message SET text = NULL, date_edited = ?2,
                             message_summary_info = ?3, associated_message_type = ?4,
                             associated_message_guid = ?5, payload_data = ?6,
                             attributedBody = ?7,
                             balloon_bundle_id = 'com.apple.messages.Polls'
                         WHERE ROWID = ?1",
                        params![
                            rowid,
                            date_edited,
                            summary,
                            associated_type,
                            target,
                            payload,
                            body
                        ],
                    )
                    .unwrap();
                }
            };

            let actual = [ExportType::Txt, ExportType::Html]
                .map(|export_type| read_chat(&export_transcript(export_type, insert), ORDINARY));
            assert_eq!(
                actual[0],
                "May 17, 2022  5:30:42 PM\nJane Doe\n- Option 1 (0)\n- Option 2 (1)\n  - +12223334444\n- Option 3 (0)\n- Option 4 (0)\n\n"
            );
            assert_eq!(actual[1].matches("<div class=\"message\">").count(), 1);
            assert_eq!(actual[1].matches("<div class=\"app\">").count(), 1);
            assert_eq!(&actual, unedited.get_or_insert_with(|| actual.clone()));
        }
    }

    #[test]
    fn introduces_a_transcript_before_a_first_announcement() {
        let insert = |db: &Connection| {
            insert_message(db, 1, TRANSCRIPT, PERSON, "", None);
            db.execute_batch("UPDATE message SET item_type = 8, text = NULL WHERE ROWID = 1;")
                .unwrap();
            insert_message(db, 2, TRANSCRIPT, PERSON, "Hello", Some(1));
        };
        for export_type in [ExportType::Txt, ExportType::Html] {
            let config = export_transcript(export_type, insert);
            let actual = read_chat(&config, TRANSCRIPT);

            assert_eq!(actual.matches(INTRODUCTION[0]).count(), 1, "{actual}");
            let introduction = actual.find(INTRODUCTION[1]).unwrap();
            let announcement = actual.find("Location sent to emergency services.").unwrap();
            assert!(introduction < announcement, "{actual}");
        }
    }

    #[test]
    fn introduces_a_transcript_when_a_date_filter_skips_its_start() {
        let mut config = transcript_config(ExportType::Txt, "Jane Doe", |db| {
            insert_message(db, 1, TRANSCRIPT, PERSON, "Skipped", Some(1));
            db.execute_batch("UPDATE message SET date = 0 WHERE ROWID = 1;")
                .unwrap();
            insert_message(db, 2, TRANSCRIPT, PERSON, "Hello", Some(1));
        });
        config
            .options
            .query_context
            .set_start("2022-05-17", &config.options.timezone)
            .unwrap();
        export(&config);

        let [first, second] = INTRODUCTION;
        assert_eq!(
            read_chat(&config, TRANSCRIPT),
            format!(
                "{first}\n\n{second}\n\nMay 17, 2022  5:31:42 PM\nJane Doe to: Emergency Services\nHello\n\n"
            )
        );
    }

    /// Chat 3 has the same participants as [`TRANSCRIPT`], so both are written
    /// to one file.
    #[test]
    fn introduces_each_transcript_once_in_a_shared_file() {
        for (identifier, introductions) in
            [("tsharing:+15555550100", 1), ("tsharing:+15555550101", 2)]
        {
            let config = export_transcript(ExportType::Txt, |db| {
                db.execute(
                    "INSERT INTO chat (ROWID, guid, chat_identifier, service_name)
                     VALUES (3, 'second', ?1, 'SMS')",
                    [identifier],
                )
                .unwrap();
                db.execute_batch(
                    "INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (3, 1), (3, 2);",
                )
                .unwrap();
                insert_message(db, 1, TRANSCRIPT, PERSON, "One", Some(1));
                insert_message(db, 2, 3, PERSON, "Two", Some(1));
                insert_message(db, 3, TRANSCRIPT, PERSON, "Three", Some(1));
            });

            let actual = read_chat(&config, TRANSCRIPT);
            assert_eq!(actual, read_chat(&config, 3));
            assert_eq!(
                actual.matches(INTRODUCTION[0]).count(),
                introductions,
                "{actual}"
            );
            assert!(actual.starts_with(INTRODUCTION[0]), "{actual}");
        }
    }
}
