/*!
 CLI option parsing and validation.
*/

use std::{env::home_dir, path::PathBuf};

use clap::{Arg, ArgAction, ArgMatches, Command, crate_version};

use imessage_database::{
    tables::{
        attachment::DEFAULT_MESSAGES_ROOT,
        table::{DEFAULT_PATH_IOS, DEFAULT_PATH_MACOS},
    },
    util::{
        dirs::{default_db_path, expand_home},
        platform::Platform,
        query_context::QueryContext,
    },
};

use crate::app::{
    chat_report::{ChatReport, ReportFormat, SUPPORTED_REPORT_FORMATS, parse_cutoff},
    compatibility::attachment_manager::{AttachmentManager, AttachmentManagerMode},
    error::RuntimeError,
    export_type::ExportType,
    zone::Zone,
};

// MARK: Constants
/// Default export directory name.
pub const DEFAULT_OUTPUT_DIR: &str = "imessage_export";

// CLI Arg Names
pub const OPTION_DB_PATH: &str = "db-path";
pub const OPTION_ATTACHMENT_ROOT: &str = "attachment-root";
pub const OPTION_ATTACHMENT_MANAGER: &str = "copy-method";
pub const OPTION_DIAGNOSTIC: &str = "diagnostics";
pub const OPTION_EXPORT_TYPE: &str = "format";
pub const OPTION_EXPORT_PATH: &str = "export-path";
pub const OPTION_START_DATE: &str = "start-date";
pub const OPTION_END_DATE: &str = "end-date";
pub const OPTION_DISABLE_LAZY_LOADING: &str = "no-lazy";
pub const OPTION_CUSTOM_NAME: &str = "custom-name";
pub const OPTION_PLATFORM: &str = "platform";
pub const OPTION_BYPASS_FREE_SPACE_CHECK: &str = "ignore-disk-warning";
pub const OPTION_USE_CALLER_ID: &str = "use-caller-id";
pub const OPTION_CONVERSATION_FILTER: &str = "conversation-filter";
pub const OPTION_CLEARTEXT_PASSWORD: &str = "cleartext-password";
pub const OPTION_CUSTOM_CONTACTS_DB_PATH: &str = "contacts-path";
pub const OPTION_NO_PROGRESS: &str = "no-progress";
pub const OPTION_USE_MESSAGE_TIMES: &str = "use-message-times";
pub const OPTION_NO_READ_RECEIPTS: &str = "no-read-receipts";
pub const OPTION_CHAT_REPORT: &str = "chat-report";
pub const OPTION_LAST_MESSAGE_BEFORE: &str = "last-message-before";
pub const OPTION_REPORT_PATH: &str = "report-path";

// Other CLI Text
pub const SUPPORTED_FILE_TYPES: &str = "txt, html";
pub const SUPPORTED_PLATFORMS: &str = "macOS, iOS";
pub const SUPPORTED_ATTACHMENT_MANAGER_MODES: &str = "clone, basic, full, disabled";
pub const ABOUT: &str = concat!(
    "The `imessage-exporter` binary exports iMessage data to\n",
    "`txt` or `html` formats. It can also run diagnostics\n",
    "to find problems with the iMessage database."
);

// MARK: Options
#[derive(PartialEq, Eq)]
pub struct Options {
    /// Database file or iOS backup root.
    pub db_path: PathBuf,
    /// Custom root for attachment lookup.
    pub attachment_root: Option<String>,
    /// Attachment copy/conversion manager.
    pub attachment_manager: AttachmentManager,
    /// Whether to emit diagnostic information to stdout.
    pub diagnostic: bool,
    /// Selected export format.
    pub export_type: Option<ExportType>,
    /// Directory where exported data is written.
    pub export_path: PathBuf,
    /// SQL query filters.
    pub query_context: QueryContext,
    /// Timezone for rendering timestamps and setting date-filter bounds.
    pub timezone: Zone,
    /// Whether to omit `loading="lazy"` in HTML exports.
    pub no_lazy: bool,
    /// Custom name for the database owner in output.
    pub custom_name: Option<String>,
    /// Whether to use the database owner's caller ID instead of `Me`.
    pub use_caller_id: bool,
    /// Database source platform.
    pub platform: Platform,
    /// Whether to disable the free disk space check.
    pub ignore_disk_space: bool,
    /// Participant-name filter for conversations.
    pub conversation_filter: Option<String>,
    /// Password for encrypted backups.
    pub cleartext_password: Option<String>,
    /// Custom contacts database path.
    pub contacts_path: Option<PathBuf>,
    /// Whether to show the export progress bar when the terminal supports it.
    pub show_progress: bool,
    /// Whether to stamp transcript and attachment files with message dates.
    pub use_message_times: bool,
    /// Whether to include the "Read by" note in exported messages.
    pub show_read_receipts: bool,
    /// Per-chat activity report to print instead of exporting.
    pub chat_report: Option<ChatReport>,
}

// Redact the cleartext backup password from debug output.
impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("db_path", &self.db_path)
            .field("attachment_root", &self.attachment_root)
            .field("attachment_manager", &self.attachment_manager)
            .field("diagnostic", &self.diagnostic)
            .field("export_type", &self.export_type)
            .field("export_path", &self.export_path)
            .field("query_context", &self.query_context)
            .field("timezone", &self.timezone)
            .field("no_lazy", &self.no_lazy)
            .field("custom_name", &self.custom_name)
            .field("use_caller_id", &self.use_caller_id)
            .field("platform", &self.platform)
            .field("ignore_disk_space", &self.ignore_disk_space)
            .field("conversation_filter", &self.conversation_filter)
            // Don't print the actual password if it's set
            .field(
                "cleartext_password",
                &self.cleartext_password.as_ref().map(|_| "***"),
            )
            .field("contacts_path", &self.contacts_path)
            .field("show_progress", &self.show_progress)
            .field("use_message_times", &self.use_message_times)
            .field("show_read_receipts", &self.show_read_receipts)
            .field("chat_report", &self.chat_report)
            .finish()
    }
}

// MARK: Validation
impl Options {
    pub fn from_args(args: &ArgMatches) -> Result<Self, RuntimeError> {
        let user_path: Option<&String> = args.get_one(OPTION_DB_PATH);
        let attachment_root: Option<&String> = args.get_one(OPTION_ATTACHMENT_ROOT);
        let attachment_manager_type: Option<&String> = args.get_one(OPTION_ATTACHMENT_MANAGER);
        let diagnostic = args.get_flag(OPTION_DIAGNOSTIC);
        let export_file_type: Option<&String> = args.get_one(OPTION_EXPORT_TYPE);
        let user_export_path: Option<&String> = args.get_one(OPTION_EXPORT_PATH);
        let start_date: Option<&String> = args.get_one(OPTION_START_DATE);
        let end_date: Option<&String> = args.get_one(OPTION_END_DATE);
        let no_lazy = args.get_flag(OPTION_DISABLE_LAZY_LOADING);
        let custom_name: Option<&String> = args.get_one(OPTION_CUSTOM_NAME);
        let use_caller_id = args.get_flag(OPTION_USE_CALLER_ID);
        let platform_type: Option<&String> = args.get_one(OPTION_PLATFORM);
        let ignore_disk_space = args.get_flag(OPTION_BYPASS_FREE_SPACE_CHECK);
        let conversation_filter: Option<&String> = args.get_one(OPTION_CONVERSATION_FILTER);
        let cleartext_password: Option<&String> = args.get_one(OPTION_CLEARTEXT_PASSWORD);
        let contacts_path: Option<&String> = args.get_one(OPTION_CUSTOM_CONTACTS_DB_PATH);
        let show_progress = !args.get_flag(OPTION_NO_PROGRESS);
        let use_message_times = args.get_flag(OPTION_USE_MESSAGE_TIMES);
        let show_read_receipts = !args.get_flag(OPTION_NO_READ_RECEIPTS);
        let chat_report_format: Option<&String> = args.get_one(OPTION_CHAT_REPORT);
        let last_message_before: Option<&String> = args.get_one(OPTION_LAST_MESSAGE_BEFORE);
        let report_path: Option<&String> = args.get_one(OPTION_REPORT_PATH);

        // Build the export type
        let export_type: Option<ExportType> = match export_file_type {
            Some(export_type_str) => {
                Some(ExportType::from_cli(export_type_str).ok_or(RuntimeError::InvalidOptions(format!(
                    "{export_type_str} is not a valid export type! Must be one of <{SUPPORTED_FILE_TYPES}>"
                )))?)
            }
            None => None,
        };

        // Anything in here requires `--format`
        if export_file_type.is_none() {
            let format_deps = [
                (attachment_manager_type.is_some(), OPTION_ATTACHMENT_MANAGER),
                (user_export_path.is_some(), OPTION_EXPORT_PATH),
                (no_lazy, OPTION_DISABLE_LAZY_LOADING),
                (start_date.is_some(), OPTION_START_DATE),
                (end_date.is_some(), OPTION_END_DATE),
                (custom_name.is_some(), OPTION_CUSTOM_NAME),
                (use_caller_id, OPTION_USE_CALLER_ID),
                (conversation_filter.is_some(), OPTION_CONVERSATION_FILTER),
                (!show_progress, OPTION_NO_PROGRESS),
                (use_message_times, OPTION_USE_MESSAGE_TIMES),
                (!show_read_receipts, OPTION_NO_READ_RECEIPTS),
            ];
            for (set, opt) in format_deps {
                if set {
                    return Err(RuntimeError::InvalidOptions(format!(
                        "Option --{opt} is enabled, which requires --{OPTION_EXPORT_TYPE}"
                    )));
                }
            }
        }

        // Anything in here requires `--chat-report`
        if chat_report_format.is_none() {
            let report_deps = [
                (last_message_before.is_some(), OPTION_LAST_MESSAGE_BEFORE),
                (report_path.is_some(), OPTION_REPORT_PATH),
            ];
            for (set, opt) in report_deps {
                if set {
                    return Err(RuntimeError::InvalidOptions(format!(
                        "Option --{opt} is enabled, which requires --{OPTION_CHAT_REPORT}"
                    )));
                }
            }
        }

        // Absent all of these, there is no work to do: bail before any data source is opened
        if !diagnostic && export_type.is_none() && chat_report_format.is_none() {
            return Err(RuntimeError::InvalidOptions(format!(
                "None of --{OPTION_EXPORT_TYPE}, --{OPTION_DIAGNOSTIC}, or --{OPTION_CHAT_REPORT} was set; nothing to do! Use --help to see usage."
            )));
        }

        // A chat report is its own run: it cannot be combined with an export
        if chat_report_format.is_some() && export_file_type.is_some() {
            return Err(RuntimeError::InvalidOptions(format!(
                "--{OPTION_CHAT_REPORT} is enabled; --{OPTION_EXPORT_TYPE} is disallowed"
            )));
        }

        // During `diagnostics`, none of these may be set
        let diag_conflicts = [
            (attachment_manager_type.is_some(), OPTION_ATTACHMENT_MANAGER),
            (user_export_path.is_some(), OPTION_EXPORT_PATH),
            (no_lazy, OPTION_DISABLE_LAZY_LOADING),
            (export_file_type.is_some(), OPTION_EXPORT_TYPE),
            (start_date.is_some(), OPTION_START_DATE),
            (end_date.is_some(), OPTION_END_DATE),
            (use_caller_id, OPTION_USE_CALLER_ID),
            (custom_name.is_some(), OPTION_CUSTOM_NAME),
            (conversation_filter.is_some(), OPTION_CONVERSATION_FILTER),
            (!show_progress, OPTION_NO_PROGRESS),
            (use_message_times, OPTION_USE_MESSAGE_TIMES),
            (!show_read_receipts, OPTION_NO_READ_RECEIPTS),
            (chat_report_format.is_some(), OPTION_CHAT_REPORT),
        ];
        for (set, opt) in diag_conflicts {
            if diagnostic && set {
                return Err(RuntimeError::InvalidOptions(format!(
                    "Diagnostics are enabled; `{opt}` is disallowed"
                )));
            }
        }

        // Prevent custom_name vs. use_caller_id collision
        if custom_name.is_some() && use_caller_id {
            return Err(RuntimeError::InvalidOptions(format!(
                "--{OPTION_CUSTOM_NAME} is enabled; --{OPTION_USE_CALLER_ID} is disallowed"
            )));
        }

        // Choose the zone before setting date filters to use midnight in the
        // same zone for filtering and rendering.
        let timezone = Zone::Local;

        // Build query context
        let mut query_context = QueryContext::default();
        if let Some(start) = start_date
            && let Err(why) = query_context.set_start(start, &timezone)
        {
            return Err(RuntimeError::InvalidOptions(format!("{why}")));
        }
        if let Some(end) = end_date
            && let Err(why) = query_context.set_end(end, &timezone)
        {
            return Err(RuntimeError::InvalidOptions(format!("{why}")));
        }

        // Build the chat report settings
        let chat_report = match chat_report_format {
            Some(format_str) => {
                let format = ReportFormat::from_cli(format_str).ok_or(RuntimeError::InvalidOptions(format!(
                    "{format_str} is not a valid report format! Must be one of <{SUPPORTED_REPORT_FORMATS}>"
                )))?;
                let last_message_before = last_message_before
                    .map(|date| parse_cutoff(date, &timezone))
                    .transpose()?;
                let path = report_path.map(PathBuf::from);
                if let Some(path) = &path
                    && path.exists()
                {
                    return Err(RuntimeError::InvalidOptions(format!(
                        "Supplied --{OPTION_REPORT_PATH} `{}` already exists!",
                        path.display()
                    )));
                }
                Some(ChatReport {
                    format,
                    last_message_before,
                    path,
                })
            }
            None => None,
        };

        // We have to allocate a PathBuf here because it can be created from data owned by this function in the default state
        let db_path = match user_path {
            Some(path) => PathBuf::from(path),
            None => default_db_path().ok_or_else(|| {
                RuntimeError::InvalidOptions(format!(
                    "Unable to determine the home directory; specify the database location with --{OPTION_DB_PATH}"
                ))
            })?,
        };

        // Build the Platform
        let platform = match platform_type {
            Some(platform_str) => {
                let platform =
                    Platform::from_cli(platform_str).ok_or(RuntimeError::InvalidOptions(format!(
                        "{platform_str} is not a valid platform! Must be one of <{SUPPORTED_PLATFORMS}>"
                    )))?;
                // For an explicit iOS platform, validate the backup root before reading its
                // manifest so we can report path hints instead of a manifest read error.
                if platform == Platform::iOS
                    && user_path.is_some()
                    && Platform::determine(&db_path)? == Platform::macOS
                {
                    return Err(RuntimeError::InvalidOptions(format!(
                        "--{OPTION_PLATFORM} is {platform}, but `{}` is a file, not a backup directory",
                        db_path.display()
                    )));
                }
                platform
            }
            // Defer validation of the default macOS database path to connection setup to avoid
            // repeating the filesystem checks and path diagnostics.
            None if user_path.is_none() => Platform::macOS,
            None => Platform::determine(&db_path)?,
        };

        // Prevent cleartext_password from being set if the source is not an iOS backup
        if cleartext_password.is_some() && !matches!(platform, Platform::iOS) {
            return Err(RuntimeError::InvalidOptions(format!(
                "--{OPTION_CLEARTEXT_PASSWORD} is enabled; it can only be used with iOS backups."
            )));
        }

        // Validate that the custom attachment root exists, if provided
        if let Some(path) = attachment_root {
            let custom_attachment_path = PathBuf::from(path);
            if !custom_attachment_path.exists() {
                return Err(RuntimeError::InvalidOptions(format!(
                    "Supplied --{OPTION_ATTACHMENT_ROOT} `{path}` does not exist!"
                )));
            }
        }

        // Warn the user that custom attachment roots have no effect on iOS backups
        if attachment_root.is_some() && platform == Platform::iOS {
            eprintln!(
                "Option --{OPTION_ATTACHMENT_ROOT} is enabled, but the platform is {}, so the root will have no effect!",
                Platform::iOS
            );
        }

        // Validate that the custom contacts database path exists, if provided
        if let Some(path) = contacts_path {
            let custom_contacts_path = PathBuf::from(path);
            if !custom_contacts_path.exists() {
                return Err(RuntimeError::InvalidOptions(format!(
                    "Supplied --{OPTION_CUSTOM_CONTACTS_DB_PATH} `{path}` does not exist!"
                )));
            }
        }

        // Determine the attachment manager mode
        let attachment_manager_mode = match attachment_manager_type {
            Some(manager) => {
                AttachmentManagerMode::from_cli(manager).ok_or(RuntimeError::InvalidOptions(format!(
                    "{manager} is not a valid attachment manager mode! Must be one of <{SUPPORTED_ATTACHMENT_MANAGER_MODES}>"
                )))?
            }
            None => AttachmentManagerMode::default(),
        };

        // Validate the provided export path
        let export_path = validate_path(user_export_path, export_type.as_ref())?;

        Ok(Options {
            db_path,
            attachment_root: attachment_root.cloned(),
            attachment_manager: AttachmentManager::from(attachment_manager_mode),
            diagnostic,
            export_type,
            export_path,
            query_context,
            timezone,
            no_lazy,
            custom_name: custom_name.cloned(),
            use_caller_id,
            platform,
            ignore_disk_space,
            conversation_filter: conversation_filter.cloned(),
            cleartext_password: cleartext_password.cloned(),
            contacts_path: contacts_path.cloned().map(PathBuf::from),
            show_progress,
            use_message_times,
            show_read_receipts,
            chat_report,
        })
    }

    /// Return the database path for the selected platform.
    pub fn get_db_path(&self) -> PathBuf {
        match self.platform {
            Platform::iOS => self.db_path.join(DEFAULT_PATH_IOS),
            Platform::macOS => self.db_path.clone(),
        }
    }
}

/// Return the default export directory: `imessage_export` under the home directory.
///
/// Falls back to `imessage_export` under the current directory when the home directory is unknown:
/// `home_dir()` yields `None` only when neither `HOME`/`USERPROFILE` nor the OS user record names one.
fn default_export_path() -> PathBuf {
    home_dir().unwrap_or_default().join(DEFAULT_OUTPUT_DIR)
}

/// Resolve and validate the export directory.
///
/// When an export type is selected, the directory must not already contain
/// files with that extension.
fn validate_path(
    export_path: Option<&String>,
    export_type: Option<&ExportType>,
) -> Result<PathBuf, RuntimeError> {
    // Build a path from the user-provided data or the default location
    let resolved_path = export_path.map_or_else(default_export_path, PathBuf::from);

    // If there is an export type selected, ensure we do not overwrite files of the same type
    if let Some(export_type) = export_type
        && resolved_path.exists()
    {
        // Get the word to use if there is a problem with the specified path
        let path_word = match export_path {
            Some(_) => "Specified",
            None => "Default",
        };

        // Ensure the directory exists and does not contain files of the same export type
        match resolved_path.read_dir() {
            Ok(files) => {
                let export_type_extension = export_type.to_string();
                for file in files.flatten() {
                    if file
                        .path()
                        .extension()
                        .is_some_and(|s| s.to_str().unwrap_or("") == export_type_extension)
                    {
                        return Err(RuntimeError::InvalidOptions(format!(
                            "{path_word} export path {} contains existing \"{export_type}\" export data!",
                            resolved_path.display()
                        )));
                    }
                }
            }
            Err(why) => {
                return Err(RuntimeError::InvalidOptions(format!(
                    "{path_word} export path {} is not a valid directory: {why}",
                    resolved_path.display()
                )));
            }
        }
    }

    Ok(resolved_path)
}

// MARK: CLI
/// Build the command line argument parser
fn get_command() -> Command {
    Command::new("iMessage Exporter")
        .version(crate_version!())
        .about(ABOUT)
        .arg_required_else_help(true)
        .arg(
            Arg::new(OPTION_DIAGNOSTIC)
            .short('d')
            .long(OPTION_DIAGNOSTIC)
            .help("Print diagnostic information and exit\n")
            .action(ArgAction::SetTrue)
            .display_order(0),
        )
        .arg(
            Arg::new(OPTION_EXPORT_TYPE)
            .short('f')
            .long(OPTION_EXPORT_TYPE)
            .help("Specify a single file format to export messages into\n")
            .display_order(1)
            .value_name(SUPPORTED_FILE_TYPES),
        )
        .arg(
            Arg::new(OPTION_ATTACHMENT_MANAGER)
            .short('c')
            .long(OPTION_ATTACHMENT_MANAGER)
            .help(format!("Specify an optional method to use when copying message attachments\n`clone` will copy all files without converting anything\n`basic` will copy all files and convert HEIC images to JPEG\n`full` will copy all files and convert HEIC files to JPEG, CAF to MP4, and MOV to MP4\nIf omitted, the default is `{}`\nImageMagick is required to convert images on non-macOS platforms\nffmpeg is required to convert audio on non-macOS platforms and video on all platforms\n", AttachmentManagerMode::default()))
            .display_order(2)
            .value_name(SUPPORTED_ATTACHMENT_MANAGER_MODES),
        )
        .arg(
            Arg::new(OPTION_DB_PATH)
                .short('p')
                .long(OPTION_DB_PATH)
                .help(format!("Specify an optional custom path for the iMessage database location\nFor macOS, specify a path to a `chat.db` file\nFor iOS, specify a path to the root of a device backup directory\nIf the iOS backup is encrypted, --{OPTION_CLEARTEXT_PASSWORD} can be passed or you will be prompted for the password\nIf omitted, the default directory is {}\n", default_db_path().map_or_else(|| format!("~/{DEFAULT_PATH_MACOS}"), |path| path.display().to_string())))
                .display_order(3)
                .value_name("path/to/source"),
        )
        .arg(
            Arg::new(OPTION_ATTACHMENT_ROOT)
                .short('r')
                .long(OPTION_ATTACHMENT_ROOT)
                .help(format!("Specify an optional custom path to look for attachment data in\nOnly use this if attachments are stored separately from the database's default location\nThe provided path should be absolute\nThis option affects both the `Attachments` and `StickerCache` directories\nAlso works with jailbroken iOS sms.db databases (use `--platform macOS`)\nHas no effect on iOS backups\nThe default location is {}\n", expand_home(DEFAULT_MESSAGES_ROOT)))
                .display_order(4)
                .value_name("path/to/messages/root"),
        )
        .arg(
            Arg::new(OPTION_PLATFORM)
            .short('a')
            .long(OPTION_PLATFORM)
            .help("Specify the platform the database was created on\nIf omitted, the platform type is determined automatically\n")
            .display_order(5)
            .value_name(SUPPORTED_PLATFORMS),
        )
        .arg(
            Arg::new(OPTION_EXPORT_PATH)
                .short('o')
                .long(OPTION_EXPORT_PATH)
                .help(format!("Specify an optional custom directory for outputting exported data\nIf omitted, the default directory is {}\n", default_export_path().display()))
                .display_order(6)
                .value_name("path/to/save/files"),
        )
        .arg(
            Arg::new(OPTION_START_DATE)
                .short('s')
                .long(OPTION_START_DATE)
                .help("The start date filter\nOnly messages sent on or after this date will be included\n")
                .display_order(7)
                .value_name("YYYY-MM-DD"),
        )
        .arg(
            Arg::new(OPTION_END_DATE)
                .short('e')
                .long(OPTION_END_DATE)
                .help("The end date filter\nOnly messages sent before this date will be included\n")
                .display_order(8)
                .value_name("YYYY-MM-DD"),
        )
        .arg(
            Arg::new(OPTION_DISABLE_LAZY_LOADING)
                .short('l')
                .long(OPTION_DISABLE_LAZY_LOADING)
                .help("Do not include `loading=\"lazy\"` in HTML export `img` tags\nThis will make pages load slower but PDF generation work\n")
                .action(ArgAction::SetTrue)
                .display_order(9),
        )
        .arg(
            Arg::new(OPTION_CUSTOM_NAME)
                .short('m')
                .long(OPTION_CUSTOM_NAME)
                .help(format!("Specify an optional custom name for the database owner's messages in exports\nConflicts with --{OPTION_USE_CALLER_ID}\n"))
                .display_order(10)
        )
        .arg(
            Arg::new(OPTION_USE_CALLER_ID)
                .short('i')
                .long(OPTION_USE_CALLER_ID)
                .help(format!("Use the database owner's caller ID in exports instead of \"Me\"\nConflicts with --{OPTION_CUSTOM_NAME}\n"))
                .action(ArgAction::SetTrue)
                .display_order(11)
        )
        .arg(
            Arg::new(OPTION_BYPASS_FREE_SPACE_CHECK)
                .short('b')
                .long(OPTION_BYPASS_FREE_SPACE_CHECK)
                .help("Bypass the disk space check when exporting data\nBy default, exports will not run if there is not enough free disk space\n")
                .action(ArgAction::SetTrue)
                .display_order(12)
        )
        .arg(
            Arg::new(OPTION_CONVERSATION_FILTER)
                .short('t')
                .long(OPTION_CONVERSATION_FILTER)
                .help("Filter exported conversations by contact names, numbers, or emails\nTo provide multiple filter criteria, use a comma-separated string\nAll conversations with the specified participants are exported, including group conversations\nExample: `-t steve@apple.com,5558675309`\n")
                .display_order(13)
                .value_name("filter"),
        )
        .arg(
            Arg::new(OPTION_CLEARTEXT_PASSWORD)
                .short('x')
                .long(OPTION_CLEARTEXT_PASSWORD)
                .help("Optional password for encrypted iOS backups\nThis is only used when the source is an encrypted iOS backup directory\nIf omitted on an encrypted backup, you will be prompted for the password (recommended)\nA password provided with this option is visible on screen, in the process table, and in your shell history\n")
                .display_order(14)
                .value_name("password"),
        )
        .arg(
            Arg::new(OPTION_CUSTOM_CONTACTS_DB_PATH)
                .short('n')
                .long(OPTION_CUSTOM_CONTACTS_DB_PATH)
                .help("Optional custom path for a macOS or iOS contacts database file\nThis should be resolved automatically, but can be manually provided\nHandles from the messages table will be mapped to names in the provided database\nGenerally, one of `AddressBook-v22.abcddb` or `AddressBook.sqlitedb`\nFor an iOS backup, pass this option to use a custom Contacts database instead of the copy in the backup\n")
                .display_order(15)
                .value_name("path"),
        )
        .arg(
            Arg::new(OPTION_NO_PROGRESS)
                .long(OPTION_NO_PROGRESS)
                .help("Disable the on-screen progress bar regardless of context\nBy default, the progress bar is shown only when stderr is a terminal,\nso headless invocations (CI, output redirected to a logfile) stay clean automatically.\nUse this flag to suppress the bar even in an interactive terminal.\n")
                .action(ArgAction::SetTrue)
                .display_order(16),
        )
        .arg(
            Arg::new(OPTION_USE_MESSAGE_TIMES)
                .long(OPTION_USE_MESSAGE_TIMES)
                .help("Stamp transcripts with the earliest and latest message dates in this export\nAlso set each new attachment file's creation time to its message date\nCreation time is set only on macOS and Windows\n")
                .action(ArgAction::SetTrue)
                .display_order(17),
        )
        .arg(
            Arg::new(OPTION_NO_READ_RECEIPTS)
                .long(OPTION_NO_READ_RECEIPTS)
                .help("Omit the \"Read by\" note from exported messages\nFor received messages: time from receipt to reading on this device\nFor sent messages: time from sending to delivery\n")
                .action(ArgAction::SetTrue)
                .display_order(18),
        )
        .arg(
            Arg::new(OPTION_CHAT_REPORT)
                .long(OPTION_CHAT_REPORT)
                .help(format!("Print a report of every chat and exit\nEach row lists the chat identifier, display name, service, participant handles,\nmessage count, and the date of the last message\nWrites to stdout unless --{OPTION_REPORT_PATH} is set\nConflicts with --{OPTION_EXPORT_TYPE} and --{OPTION_DIAGNOSTIC}\n"))
                .display_order(19)
                .value_name(SUPPORTED_REPORT_FORMATS),
        )
        .arg(
            Arg::new(OPTION_LAST_MESSAGE_BEFORE)
                .long(OPTION_LAST_MESSAGE_BEFORE)
                .help(format!("Only report chats whose last message was sent before this date\nChats with no messages are also included\nRequires --{OPTION_CHAT_REPORT}\n"))
                .display_order(20)
                .value_name("YYYY-MM-DD"),
        )
        .arg(
            Arg::new(OPTION_REPORT_PATH)
                .long(OPTION_REPORT_PATH)
                .help(format!("Write the chat report to this file instead of stdout\nThe file must not already exist\nRequires --{OPTION_CHAT_REPORT}\n"))
                .display_order(21)
                .value_name("path/to/report"),
        )
}

#[cfg(test)]
impl Options {
    pub fn fake_options(export_type: ExportType) -> Options {
        use imessage_database::chrono::FixedOffset;

        use crate::app::test_dir::unique_test_dir;

        Options {
            db_path: std::env::current_dir()
                .unwrap()
                .parent()
                .unwrap()
                .join("imessage-database/test_data/db/test.db"),
            attachment_root: None,
            attachment_manager: AttachmentManager::default(),
            diagnostic: false,
            export_type: Some(export_type),
            export_path: unique_test_dir("fake-options"),
            query_context: QueryContext::default(),
            // Use fixed -07:00 to match Pacific daylight time for fixture stamps
            // without depending on the host zone or daylight-saving rules.
            timezone: Zone::Fixed(FixedOffset::west_opt(7 * 3600).unwrap()),
            no_lazy: false,
            custom_name: None,
            use_caller_id: false,
            platform: Platform::macOS,
            ignore_disk_space: false,
            conversation_filter: None,
            cleartext_password: None,
            contacts_path: None,
            // The harness leaves stderr as a TTY, so a true default draws `\r`
            // bars over test output.
            show_progress: false,
            use_message_times: false,
            show_read_receipts: true,
            chat_report: None,
        }
    }
}

/// Parse arguments from the command line
pub fn from_command_line() -> ArgMatches {
    get_command().get_matches()
}

#[cfg(test)]
mod arg_tests {
    use std::fs;

    use imessage_database::util::{
        dirs::default_db_path, platform::Platform, query_context::QueryContext,
    };

    use crate::app::{
        chat_report::{ChatReport, ReportFormat, parse_cutoff},
        compatibility::attachment_manager::{AttachmentManager, AttachmentManagerMode},
        export_type::ExportType,
        options::{Options, get_command, validate_path},
        test_dir::unique_test_dir,
        zone::Zone,
    };

    #[test]
    fn can_build_option_diagnostic_flag() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-d"]);

        // Build the Options
        let actual = Options::from_args(&args).unwrap();

        // Expected data
        let expected = Options {
            db_path: default_db_path().unwrap(),
            attachment_root: None,
            attachment_manager: AttachmentManager::from(AttachmentManagerMode::Disabled),
            diagnostic: true,
            export_type: None,
            export_path: validate_path(None, None).unwrap(),
            query_context: QueryContext::default(),
            timezone: Zone::Local,
            no_lazy: false,
            custom_name: None,
            use_caller_id: false,
            platform: Platform::default(),
            ignore_disk_space: false,
            conversation_filter: None,
            cleartext_password: None,
            contacts_path: None,
            show_progress: true,
            use_message_times: false,
            show_read_receipts: true,
            chat_report: None,
        };

        assert_eq!(actual, expected);
    }

    #[test]
    fn cant_build_option_diagnostic_flag_with_export_type() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-d", "-f", "txt"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_diagnostic_flag_with_export_path() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-d", "-o", "~/test"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_diagnostic_flag_with_attachment_manager() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-d", "-c", "basic"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_diagnostic_flag_with_start_date() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-d", "-s", "2020-01-01"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_diagnostic_flag_with_end() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-d", "-e", "2020-01-01"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_diagnostic_flag_with_caller_id() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-d", "-i"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn can_build_option_export_html() {
        let dir = unique_test_dir("build-option-export-html");
        let dir_str = dir.to_string_lossy().into_owned();

        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-f", "html", "-o", &dir_str]);

        // Build the Options
        let actual = Options::from_args(&args).unwrap();

        // Expected data
        let expected = Options {
            db_path: default_db_path().unwrap(),
            attachment_root: None,
            attachment_manager: AttachmentManager::from(AttachmentManagerMode::Disabled),
            diagnostic: false,
            export_type: Some(ExportType::Html),
            export_path: validate_path(Some(&dir_str), None).unwrap(),
            query_context: QueryContext::default(),
            timezone: Zone::Local,
            no_lazy: false,
            custom_name: None,
            use_caller_id: false,
            platform: Platform::default(),
            ignore_disk_space: false,
            conversation_filter: None,
            cleartext_password: None,
            contacts_path: None,
            show_progress: true,
            use_message_times: false,
            show_read_receipts: true,
            chat_report: None,
        };

        assert_eq!(actual, expected);
    }

    #[test]
    fn can_build_option_export_txt_no_lazy() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-f", "txt", "-l"]);

        // Build the Options
        let actual = Options::from_args(&args).unwrap();

        // Expected data
        let expected = Options {
            db_path: default_db_path().unwrap(),
            attachment_root: None,
            attachment_manager: AttachmentManager::from(AttachmentManagerMode::Disabled),
            diagnostic: false,
            export_type: Some(ExportType::Txt),
            export_path: validate_path(None, None).unwrap(),
            query_context: QueryContext::default(),
            timezone: Zone::Local,
            no_lazy: true,
            custom_name: None,
            use_caller_id: false,
            platform: Platform::default(),
            ignore_disk_space: false,
            conversation_filter: None,
            cleartext_password: None,
            contacts_path: None,
            show_progress: true,
            use_message_times: false,
            show_read_receipts: true,
            chat_report: None,
        };

        assert_eq!(actual, expected);
    }

    #[test]
    fn cant_build_option_attachment_manager_no_export_type() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-c", "clone"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_export_path_no_export_type() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-o", "~/test"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_start_date_path_no_export_type() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-s", "2020-01-01"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_end_date_path_no_export_type() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-e", "2020-01-01"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_invalid_date() {
        let command = get_command();
        let args =
            command.get_matches_from(["imessage-exporter", "-f", "html", "-e", "2020-32-32"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_invalid_platform() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-a", "iPad", "-f", "txt"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_ios_platform_with_file_path() {
        let dir = crate::app::test_dir::unique_test_dir("ios-file-path");
        let file = dir.join("chat.db");
        std::fs::File::create(&file).unwrap();
        let path = file.to_string_lossy().into_owned();
        let command = get_command();
        let args =
            command.get_matches_from(["imessage-exporter", "-a", "ios", "-f", "txt", "-p", &path]);

        let error = Options::from_args(&args).unwrap_err().to_string();

        assert!(
            error.contains("is a file, not a backup directory"),
            "{error}"
        );
    }

    #[test]
    fn cant_build_option_ios_platform_with_directory_lacking_messages_database() {
        let dir = crate::app::test_dir::unique_test_dir("ios-empty-dir");
        let path = dir.to_string_lossy().into_owned();
        let command = get_command();
        let args =
            command.get_matches_from(["imessage-exporter", "-a", "ios", "-f", "txt", "-p", &path]);

        let error = Options::from_args(&args).unwrap_err().to_string();

        assert!(error.contains("contains no Messages database"), "{error}");
        assert!(!error.contains("not a database file"), "{error}");
    }

    #[test]
    fn can_build_option_valid_platform() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-a", "ios", "-f", "txt"]);

        // Build the Options
        let actual = Options::from_args(&args).unwrap();

        // Expected data
        let expected = Options {
            db_path: default_db_path().unwrap(),
            attachment_root: None,
            attachment_manager: AttachmentManager::from(AttachmentManagerMode::Disabled),
            diagnostic: false,
            export_type: Some(ExportType::Txt),
            export_path: validate_path(None, None).unwrap(),
            query_context: QueryContext::default(),
            timezone: Zone::Local,
            no_lazy: false,
            custom_name: None,
            use_caller_id: false,
            platform: Platform::iOS,
            ignore_disk_space: false,
            conversation_filter: None,
            cleartext_password: None,
            contacts_path: None,
            show_progress: true,
            use_message_times: false,
            show_read_receipts: true,
            chat_report: None,
        };

        assert_eq!(actual, expected);
    }

    #[test]
    fn can_build_option_ios_password() {
        let command = get_command();
        let args = command.get_matches_from([
            "imessage-exporter",
            "-a",
            "ios",
            "-f",
            "txt",
            "-x",
            "password",
        ]);

        // Build the Options
        let actual = Options::from_args(&args).unwrap();

        // Expected data
        let expected = Options {
            db_path: default_db_path().unwrap(),
            attachment_root: None,
            attachment_manager: AttachmentManager::from(AttachmentManagerMode::Disabled),
            diagnostic: false,
            export_type: Some(ExportType::Txt),
            export_path: validate_path(None, None).unwrap(),
            query_context: QueryContext::default(),
            timezone: Zone::Local,
            no_lazy: false,
            custom_name: None,
            use_caller_id: false,
            platform: Platform::iOS,
            ignore_disk_space: false,
            conversation_filter: None,
            cleartext_password: Some("password".to_string()),
            contacts_path: None,
            show_progress: true,
            use_message_times: false,
            show_read_receipts: true,
            chat_report: None,
        };

        assert_eq!(actual, expected);
    }

    #[test]
    fn cant_build_option_macos_password() {
        let command = get_command();
        let args = command.get_matches_from([
            "imessage-exporter",
            "-a",
            "macos",
            "-f",
            "txt",
            "-x",
            "password",
        ]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_invalid_export_type() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-f", "pdf"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn can_build_option_custom_name() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-f", "txt", "-m", "Name"]);

        // Build the Options
        let actual = Options::from_args(&args).unwrap();

        // Expected data
        let expected = Options {
            db_path: default_db_path().unwrap(),
            attachment_root: None,
            attachment_manager: AttachmentManager::from(AttachmentManagerMode::Disabled),
            diagnostic: false,
            export_type: Some(ExportType::Txt),
            export_path: validate_path(None, None).unwrap(),
            query_context: QueryContext::default(),
            timezone: Zone::Local,
            no_lazy: false,
            custom_name: Some("Name".to_string()),
            use_caller_id: false,
            platform: Platform::default(),
            ignore_disk_space: false,
            conversation_filter: None,
            cleartext_password: None,
            contacts_path: None,
            show_progress: true,
            use_message_times: false,
            show_read_receipts: true,
            chat_report: None,
        };

        assert_eq!(actual, expected);
    }

    #[test]
    fn can_build_option_caller_id() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-f", "txt", "-i"]);

        // Build the Options
        let actual = Options::from_args(&args).unwrap();

        // Expected data
        let expected = Options {
            db_path: default_db_path().unwrap(),
            attachment_root: None,
            attachment_manager: AttachmentManager::from(AttachmentManagerMode::Disabled),
            diagnostic: false,
            export_type: Some(ExportType::Txt),
            export_path: validate_path(None, None).unwrap(),
            query_context: QueryContext::default(),
            timezone: Zone::Local,
            no_lazy: false,
            custom_name: None,
            use_caller_id: true,
            platform: Platform::default(),
            ignore_disk_space: false,
            conversation_filter: None,
            cleartext_password: None,
            contacts_path: None,
            show_progress: true,
            use_message_times: false,
            show_read_receipts: true,
            chat_report: None,
        };

        assert_eq!(actual, expected);
    }

    #[test]
    fn can_build_option_contact_filter() {
        let command = get_command();
        let args =
            command.get_matches_from(["imessage-exporter", "-t", "steve@apple.com", "-f", "txt"]);

        // Build the Options
        let actual = Options::from_args(&args).unwrap();

        // Expected data
        let expected = Options {
            db_path: default_db_path().unwrap(),
            attachment_root: None,
            attachment_manager: AttachmentManager::from(AttachmentManagerMode::Disabled),
            diagnostic: false,
            export_type: Some(ExportType::Txt),
            export_path: validate_path(None, None).unwrap(),
            query_context: QueryContext::default(),
            timezone: Zone::Local,
            no_lazy: false,
            custom_name: None,
            use_caller_id: false,
            platform: Platform::default(),
            ignore_disk_space: false,
            conversation_filter: Some(String::from("steve@apple.com")),
            cleartext_password: None,
            contacts_path: None,
            show_progress: true,
            use_message_times: false,
            show_read_receipts: true,
            chat_report: None,
        };

        assert_eq!(actual, expected);
    }

    #[test]
    fn can_build_option_full() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-f", "txt", "-c", "full"]);

        // Build the Options
        let actual = Options::from_args(&args).unwrap();

        // Expected data
        let expected = Options {
            db_path: default_db_path().unwrap(),
            attachment_root: None,
            attachment_manager: AttachmentManager::from(AttachmentManagerMode::Full),
            diagnostic: false,
            export_type: Some(ExportType::Txt),
            export_path: validate_path(None, None).unwrap(),
            query_context: QueryContext::default(),
            timezone: Zone::Local,
            no_lazy: false,
            custom_name: None,
            use_caller_id: false,
            platform: Platform::default(),
            ignore_disk_space: false,
            conversation_filter: None,
            cleartext_password: None,
            contacts_path: None,
            show_progress: true,
            use_message_times: false,
            show_read_receipts: true,
            chat_report: None,
        };

        assert_eq!(actual, expected);
    }

    #[test]
    fn can_build_option_clone() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-f", "txt", "-c", "clone"]);

        // Build the Options
        let actual = Options::from_args(&args).unwrap();

        // Expected data
        let expected = Options {
            db_path: default_db_path().unwrap(),
            attachment_root: None,
            attachment_manager: AttachmentManager::from(AttachmentManagerMode::Clone),
            diagnostic: false,
            export_type: Some(ExportType::Txt),
            export_path: validate_path(None, None).unwrap(),
            query_context: QueryContext::default(),
            timezone: Zone::Local,
            no_lazy: false,
            custom_name: None,
            use_caller_id: false,
            platform: Platform::default(),
            ignore_disk_space: false,
            conversation_filter: None,
            cleartext_password: None,
            contacts_path: None,
            show_progress: true,
            use_message_times: false,
            show_read_receipts: true,
            chat_report: None,
        };

        assert_eq!(actual, expected);
    }

    #[test]
    fn cant_build_option_custom_name_and_caller_id() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-f", "txt", "-m", "Name", "-i"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_caller_id_no_export() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-i"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_custom_name_no_export() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-m", "Name"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_contact_filter_no_export() {
        let command = get_command();
        let args = command.get_matches_from(["imessage-exporter", "-t", "steve@apple.com"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_no_lazy_without_format() {
        let args = get_command().get_matches_from(["imessage-exporter", "-l"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_no_lazy_with_diagnostics() {
        let args = get_command().get_matches_from(["imessage-exporter", "-d", "-l"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn can_build_option_ignore_disk_space_flag() {
        let args = get_command().get_matches_from(["imessage-exporter", "-f", "txt", "-b"]);

        // Build the Options
        let actual = Options::from_args(&args).unwrap();

        // Expected data
        let expected = Options {
            db_path: default_db_path().unwrap(),
            attachment_root: None,
            attachment_manager: AttachmentManager::from(AttachmentManagerMode::Disabled),
            diagnostic: false,
            export_type: Some(ExportType::Txt),
            export_path: validate_path(None, None).unwrap(),
            query_context: QueryContext::default(),
            timezone: Zone::Local,
            no_lazy: false,
            custom_name: None,
            use_caller_id: false,
            platform: Platform::default(),
            ignore_disk_space: true,
            conversation_filter: None,
            cleartext_password: None,
            contacts_path: None,
            show_progress: true,
            use_message_times: false,
            show_read_receipts: true,
            chat_report: None,
        };

        assert_eq!(actual, expected);
    }

    #[test]
    fn cant_build_option_invalid_attachment_root() {
        let args = get_command().get_matches_from([
            "imessage-exporter",
            "-f",
            "txt",
            "-r",
            "/does/not/exist",
        ]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_invalid_contacts_path() {
        let args = get_command().get_matches_from([
            "imessage-exporter",
            "-f",
            "txt",
            "-n",
            "/does/not/exist",
        ]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_db_path_only() {
        let args = get_command().get_matches_from(["imessage-exporter", "-p", "/does/not/exist"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn can_build_option_no_progress() {
        let args =
            get_command().get_matches_from(["imessage-exporter", "-f", "txt", "--no-progress"]);
        let actual = Options::from_args(&args).unwrap();
        assert!(!actual.show_progress);
    }

    #[test]
    fn cant_build_option_no_progress_no_export_type() {
        let args = get_command().get_matches_from(["imessage-exporter", "--no-progress"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_diagnostic_flag_with_no_progress() {
        let args = get_command().get_matches_from(["imessage-exporter", "-d", "--no-progress"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn can_build_option_use_message_times() {
        let args = get_command().get_matches_from([
            "imessage-exporter",
            "-f",
            "txt",
            "--use-message-times",
        ]);
        let actual = Options::from_args(&args).unwrap();
        assert!(actual.use_message_times);
    }

    #[test]
    fn cant_build_option_use_message_times_no_export_type() {
        let args = get_command().get_matches_from(["imessage-exporter", "--use-message-times"]);
        let error = Options::from_args(&args).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Invalid options!\nOption --use-message-times is enabled, which requires --format"
        );
    }

    #[test]
    fn cant_build_option_diagnostic_flag_with_use_message_times() {
        let args =
            get_command().get_matches_from(["imessage-exporter", "-d", "--use-message-times"]);
        // `--use-message-times` requires `--format`, which diagnostics forbids.
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn can_build_option_no_read_receipts() {
        let args = get_command().get_matches_from([
            "imessage-exporter",
            "-f",
            "txt",
            "--no-read-receipts",
        ]);
        let actual = Options::from_args(&args).unwrap();
        assert!(!actual.show_read_receipts);
    }

    #[test]
    fn cant_build_option_no_read_receipts_no_export_type() {
        let args = get_command().get_matches_from(["imessage-exporter", "--no-read-receipts"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_diagnostic_flag_with_no_read_receipts() {
        let args =
            get_command().get_matches_from(["imessage-exporter", "-d", "--no-read-receipts"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn can_build_option_chat_report() {
        let args = get_command().get_matches_from(["imessage-exporter", "--chat-report", "CSV"]);
        let actual = Options::from_args(&args).unwrap();

        let expected = ChatReport {
            format: ReportFormat::Csv,
            last_message_before: None,
            path: None,
        };
        assert_eq!(actual.chat_report, Some(expected));
        assert!(actual.export_type.is_none());
        assert!(!actual.diagnostic);
    }

    #[test]
    fn can_build_option_chat_report_with_date_and_path() {
        let dir = unique_test_dir("chat-report-path");
        let path = dir.join("chats.json");
        let path_str = path.to_string_lossy().into_owned();

        let args = get_command().get_matches_from([
            "imessage-exporter",
            "--chat-report",
            "json",
            "--last-message-before",
            "2023-03-01",
            "--report-path",
            &path_str,
        ]);
        let actual = Options::from_args(&args).unwrap();
        let report = actual.chat_report.unwrap();

        assert_eq!(report.format, ReportFormat::Json);
        assert_eq!(
            report.last_message_before,
            Some(parse_cutoff("2023-03-01", &Zone::Local).unwrap())
        );
        assert_eq!(report.path, Some(path));
    }

    #[test]
    fn cant_build_option_chat_report_invalid_format() {
        let args = get_command().get_matches_from(["imessage-exporter", "--chat-report", "xml"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_chat_report_invalid_date() {
        let args = get_command().get_matches_from([
            "imessage-exporter",
            "--chat-report",
            "csv",
            "--last-message-before",
            "2023-13-01",
        ]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_chat_report_existing_path() {
        let dir = unique_test_dir("chat-report-existing");
        let path = dir.join("chats.csv");
        fs::File::create(&path).unwrap();
        let path_str = path.to_string_lossy().into_owned();

        let args = get_command().get_matches_from([
            "imessage-exporter",
            "--chat-report",
            "csv",
            "--report-path",
            &path_str,
        ]);
        let error = Options::from_args(&args).unwrap_err().to_string();

        assert!(error.contains("already exists"), "{error}");
    }

    #[test]
    fn cant_build_option_chat_report_with_export_type() {
        let args = get_command().get_matches_from([
            "imessage-exporter",
            "--chat-report",
            "csv",
            "-f",
            "txt",
        ]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_diagnostic_flag_with_chat_report() {
        let args =
            get_command().get_matches_from(["imessage-exporter", "-d", "--chat-report", "csv"]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_chat_report_with_export_option() {
        let args = get_command().get_matches_from([
            "imessage-exporter",
            "--chat-report",
            "csv",
            "-s",
            "2020-01-01",
        ]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_last_message_before_no_chat_report() {
        let args = get_command().get_matches_from([
            "imessage-exporter",
            "-f",
            "txt",
            "--last-message-before",
            "2023-03-01",
        ]);
        assert!(Options::from_args(&args).is_err());
    }

    #[test]
    fn cant_build_option_report_path_no_chat_report() {
        let args =
            get_command().get_matches_from(["imessage-exporter", "--report-path", "chats.csv"]);
        assert!(Options::from_args(&args).is_err());
    }
}

#[cfg(test)]
mod path_tests {
    use std::fs;

    use crate::app::{
        export_type::ExportType,
        options::{default_export_path, validate_path},
        test_dir::unique_test_dir,
    };

    #[test]
    fn can_validate_empty() {
        let dir = unique_test_dir("validate-empty");
        let dir_str = dir.to_string_lossy().into_owned();
        let export_path = Some(&dir_str);
        let export_type = Some(ExportType::Txt);

        let result = validate_path(export_path, export_type.as_ref());

        assert_eq!(result.unwrap(), dir);
    }

    #[test]
    fn can_validate_different_type() {
        let dir = unique_test_dir("validate-different-type");
        fs::File::create(dir.join("fake.html")).unwrap();
        let dir_str = dir.to_string_lossy().into_owned();
        let export_path = Some(&dir_str);
        let export_type = Some(ExportType::Txt);

        let result = validate_path(export_path, export_type.as_ref());

        assert_eq!(result.unwrap(), dir);
    }

    #[test]
    fn cant_validate_same_type() {
        let dir = unique_test_dir("validate-same-type");
        fs::File::create(dir.join("fake.txt")).unwrap();
        let dir_str = dir.to_string_lossy().into_owned();
        let export_path = Some(&dir_str);
        let export_type = Some(ExportType::Txt);

        let error = validate_path(export_path, export_type.as_ref()).unwrap_err();

        assert_eq!(
            error.to_string(),
            format!(
                "Invalid options!\nSpecified export path {} contains existing \"txt\" export data!",
                dir.display()
            )
        );
    }

    #[test]
    fn can_validate_none() {
        let export_path = None;
        let export_type = None;

        let result = validate_path(export_path, export_type);

        assert_eq!(result.unwrap(), default_export_path());
    }
}
