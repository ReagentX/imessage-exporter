/*!
 Message classification helpers for rows from the `message` table.
*/

use std::fmt::Display;

use plist::Value;

use crate::{
    error::plist::PlistParseError,
    message_types::{
        app_store::AppStoreMessage, collaboration::CollaborationMessage, music::MusicMessage,
        placemark::PlacemarkMessage, url::URLMessage,
    },
    tables::messages::models::GroupAction,
};

/// # Tapbacks
///
/// Tapbacks look like normal messages in the database. Only the latest tapback
/// state is stored. For example:
///
/// - user receives message -> user likes message
///   - This creates a message and a like message.
/// - user receives message -> user likes message -> user unlikes message
///   - This creates a message and a like message.
///   - The like message is removed when the unlike message arrives.
///   - Removed rows leave gaps in `ROWID`; the row ID is not reused.
///   - The database keeps the latest tapback state, not the full tapback history.
///
/// ## Technical detail
///
/// The index specified by the prefix identifies a parsed message body part;
/// see [`Message::components`](crate::tables::messages::Message::components).
///
/// - `bp:` GUID prefix for bubble message tapbacks (url previews, apps, etc).
/// - `p:0/` GUID prefix for normal messages (body text, attachments).
///
/// If a message has 3 attachments followed by some text:
/// - 0 is the first image
/// - 1 is the second image
/// - 2 is the third image
/// - 3 is the text of the message
///
/// In this example, a Like on `p:2/` is a like on the third image.
#[derive(Debug, PartialEq, Eq)]
pub enum Tapback<'a> {
    /// Heart
    Loved,
    /// Thumbs up
    Liked,
    /// Thumbs down
    Disliked,
    /// Laughing face
    Laughed,
    /// Exclamation points
    Emphasized,
    /// Question marks
    Questioned,
    /// Custom emoji tapbacks
    Emoji(Option<&'a str>),
    /// Custom sticker tapbacks
    Sticker,
}

impl Display for Tapback<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Tapback::Emoji(emoji) => match emoji {
                Some(e) => write!(fmt, "{e}"),
                None => write!(fmt, "Unknown emoji!"),
            },
            _ => write!(fmt, "{self:?}"),
        }
    }
}

/// iMessage app balloon kind.
///
/// App integrations use custom balloons instead of the normal text bubble. This
/// enum identifies the supported balloon families.
#[derive(Debug, PartialEq, Eq)]
pub enum CustomBalloon<'a> {
    /// Generic third-party [application](crate::message_types::app).
    Application(&'a str),
    /// [URL](crate::message_types::url) preview.
    URL,
    /// Handwritten animated message.
    Handwriting,
    /// Digital Touch message.
    DigitalTouch,
    /// Apple Pay message (one of Sent, Requested, Received)
    ApplePay,
    /// Fitness.app message.
    Fitness,
    /// Photos.app slideshow message.
    Slideshow,
    /// [Check In](https://support.apple.com/guide/iphone/use-check-in-iphc143bb7e9/ios) message.
    CheckIn,
    /// Find My message.
    FindMy,
    /// Poll message.
    Polls,
    /// Apple [Business Chat](crate::message_types::business_chat) message.
    Business,
}

/// Specialized payload carried by a URL balloon.
///
/// Apple reuses `com.apple.messages.URLBalloonProvider` for link previews and a
/// few richer payloads. This enum stores the parsed result.
#[derive(Debug, PartialEq)]
pub enum URLOverride<'a> {
    /// Standard [`URL`](crate::message_types::url) preview.
    Normal(URLMessage<'a>),
    /// [`Apple Music`](crate::message_types::music) message.
    AppleMusic(MusicMessage<'a>),
    /// [`App Store`](crate::message_types::app_store) message.
    AppStore(AppStoreMessage<'a>),
    /// [`Collaboration`](crate::message_types::collaboration) message.
    Collaboration(CollaborationMessage<'a>),
    /// [`Placemark`](crate::message_types::placemark) message.
    SharedPlacemark(PlacemarkMessage<'a>),
}

/// Non-balloon announcement represented by a message row.
///
/// Announcements cover thread-level events such as group changes and fully
/// unsent messages.
#[derive(Debug, PartialEq, Eq)]
pub enum Announcement<'a> {
    /// Location sent to emergency services (`item_type` 8), without a payload.
    EmergencyLocationSent,
    /// All parts of the message were unsent, and no subject remains.
    FullyUnsent,
    /// Group action.
    GroupAction(GroupAction<'a>),
    /// User kept a message (`item_type` 5).
    MessageKept(KeptMessage),
    /// End of an Emergency SOS transcript sharing session (`item_type` 7),
    /// without a payload. The sender is the participant who was sharing.
    TranscriptSharingStopped,
    /// Event row with no text displayed in Messages and no content of its own:
    /// no subject and no body. A row with either is not an announcement,
    /// whatever its codes.
    UnknownEvent(UnknownEvent),
}

/// Raw codes of an event row with no text displayed in Messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnknownEvent {
    /// Group event (`item_type` 1 or 3) with no matching [`GroupAction`] for
    /// its `group_action_type` and `other_handle`.
    Group {
        /// `item_type` of the row.
        item_type: i32,
        /// `group_action_type` of the row.
        group_action_type: i32,
    },
    /// Shared-location row (`item_type` 4) with no matching
    /// [`SharedLocation`](crate::tables::messages::models::SharedLocation).
    Location {
        /// `share_status` of the row.
        share_status: i32,
        /// `share_direction` of the row; `None` for `NULL`.
        share_direction: Option<i32>,
    },
    /// Row whose `item_type` is outside 0–8.
    ItemType(i32),
}

/// Kind of message kept (`item_type` 5), from `message_action_type`.
///
/// Values `0` and `1` can also be stored for other kinds, as checked in
/// Messages on macOS 27.3.1 (26C91).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptMessage {
    /// Value `0`: an audio message, or a kind that was never recorded.
    /// Messages stores `0` for a kept message synced from iCloud whose record
    /// lacks the kind; the row does not distinguish the two.
    Audio,
    /// Value `1`: a video message, or an iMessage app message. Messages sends
    /// `1` to other devices for every kind except audio.
    Video,
    /// Value `2`: a message from the iMessage app identified by `balloon_bundle_id`.
    App,
    /// No recorded value:
    /// [`Message::message_action_type`](crate::tables::messages::Message::message_action_type)
    /// is `None`.
    Unspecified,
    /// Recorded raw code that we do not recognize.
    Unknown(i32),
}

impl KeptMessage {
    /// Convert a raw `message_action_type` code, mapping a missing value to
    /// [`Unspecified`](Self::Unspecified).
    #[must_use]
    pub fn from_code(code: Option<i32>) -> Self {
        match code {
            Some(0) => Self::Audio,
            Some(1) => Self::Video,
            Some(2) => Self::App,
            Some(other) => Self::Unknown(other),
            None => Self::Unspecified,
        }
    }
}

/// Whether a tapback was added or removed.
///
#[derive(Debug, PartialEq, Eq)]
pub enum TapbackAction {
    /// Tapback was added to the message.
    Added,
    /// Tapback was removed from the message.
    Removed,
}

/// High-level classification for a message row.
#[derive(Debug, PartialEq, Eq)]
pub enum Variant<'a> {
    /// Standard message body, possibly with attachments.
    Normal,
    /// Message with edited or unsent parts.
    Edited,
    /// A [tapback](https://support.apple.com/guide/messages/react-with-tapbacks-icht504f698a/mac)
    ///
    /// The `usize` is the body component index the tapback applies to.
    Tapback(usize, TapbackAction, Tapback<'a>),
    /// Message generated by an iMessage app integration.
    App(CustomBalloon<'a>),
    /// FaceTime call or SharePlay session (`item_type` 6). See
    /// [`Message::conversation_av_mode`](crate::tables::messages::Message::conversation_av_mode)
    /// for its audio and video mode.
    SharePlay,
    /// Vote cast on a poll.
    Vote,
    /// New option sent to a poll.
    PollUpdate,
    /// Unmapped `item_type`.
    Unknown(i32),
}

/// Parser for custom balloon payloads stored in message plist data.
pub trait BalloonProvider<'a> {
    /// Parse the type from a plist payload.
    fn from_map(payload: &'a Value) -> Result<Self, PlistParseError>
    where
        Self: Sized;
}

/// URL fields shared by payloads that store both final and original URLs.
pub trait HasUrl {
    /// The URL that ended up serving content, after redirects.
    fn url(&self) -> Option<&str>;

    /// The original URL before redirects.
    fn original_url(&self) -> Option<&str>;

    /// Return the final URL, falling back to the original URL.
    #[must_use]
    fn get_url(&self) -> Option<&str> {
        self.url().or(self.original_url())
    }
}
