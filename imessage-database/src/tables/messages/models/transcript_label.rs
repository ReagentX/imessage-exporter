/*!
 Sender label of a message in a shared Emergency SOS transcript.
*/

/// Sender label stored under the `tsmt` key of `message_summary_info` in a
/// shared Emergency SOS transcript
/// ([`Chat::is_emergency_transcript`](crate::tables::chat::Chat::is_emergency_transcript)).
///
/// In Messages, the label replaces the sender's name to say who the message was
/// for. For a message from emergency services, every variant is displayed as
/// `Emergency Services`.
///
/// The codes come from `-[CKSenderChatItem loadTranscriptText]` in macOS 27.3.1
/// (26C91). We have not seen them in a real database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptLabel {
    /// Code `1`: sent to emergency services, displayed as the sender's name
    /// followed by `to: Emergency Services`.
    ToEmergencyServices,
    /// Code `2`: information for the dispatcher, displayed as
    /// `Information sent to dispatcher` without the sender's name.
    DispatcherInformation,
    /// Unrecognized raw code, displayed as the sender's name alone.
    Unknown(u64),
}

impl TranscriptLabel {
    /// Convert a raw `tsmt` code. Return `None` for a missing value or `0`,
    /// both displayed without a label.
    #[must_use]
    pub fn from_code(code: Option<u64>) -> Option<Self> {
        match code? {
            0 => None,
            1 => Some(Self::ToEmergencyServices),
            2 => Some(Self::DispatcherInformation),
            other => Some(Self::Unknown(other)),
        }
    }
}
