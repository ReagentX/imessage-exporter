use imessage_database::{
    error::plist::PlistParseError,
    message_types::{
        app::{AppMessage, CheckInKind},
        business_chat::BusinessMessage,
        digital_touch::DigitalTouchMessage,
        handwriting::HandwrittenMessage,
        url::URLMessage,
        variants::{BalloonProvider, CustomBalloon, URLOverride},
    },
    tables::{attachment::Attachment, messages::Message, table::FITNESS_RECEIVER},
    util::{bundle_id::parse_balloon_bundle_id, dates::format, plist::parse_ns_keyed_archiver},
};

use crate::{
    app::{error::RuntimeError, runtime::Config, zone::Zone},
    exporters::{formatter::BalloonFormatter, shared::announcement::YOU},
};

// MARK: Dispatch

/// Drive the App-balloon decision tree: pick the right payload source
/// (raw vs keyed-archiver), parse it, and dispatch to the matching
/// [`BalloonFormatter`] method.
pub fn dispatch_app_balloon<F: BalloonFormatter>(
    formatter: &F,
    message: &Message,
    attachments: &[Attachment],
    config: &Config,
) -> Result<String, RuntimeError> {
    // First, determine if is a balloon message; if it is not, bail out early
    let Some(balloon) = message.custom_balloon() else {
        return Err(PlistParseError::WrongMessageType.into());
    };

    // Handwritten messages use a different payload type
    if message.is_handwriting()
        && let Some(payload) = message.raw_payload_data(config.data_source.db())
    {
        return match HandwrittenMessage::from_payload(&payload) {
            Ok(bubble) => Ok(formatter.format_handwriting(message, &bubble)),
            Err(why) => Err(PlistParseError::HandwritingError(why).into()),
        };
    }

    // Digital touch messages use a different payload type
    if message.is_digital_touch()
        && let Some(payload) = message.raw_payload_data(config.data_source.db())
    {
        return match DigitalTouchMessage::from_payload(&payload) {
            Ok(bubble) => Ok(formatter.format_digital_touch(message, &bubble)),
            Err(why) => Err(PlistParseError::DigitalTouchError(why).into()),
        };
    }

    // Poll messages use a different payload type
    if message.is_poll() {
        let poll = message.as_poll(config.data_source.db(), &config.data_source.capabilities)?;
        return match poll {
            Some(poll) => Ok(formatter.format_poll(&poll)),
            None => Err(PlistParseError::PollError.into()),
        };
    }

    // Otherwise, we expect an NSKeyedArchiver payload
    let parsed = match message
        .payload_data(config.data_source.db())
        .ok_or(PlistParseError::NoPayload)
        .and_then(|payload| parse_ns_keyed_archiver(&payload))
    {
        Ok(parsed) => parsed,
        Err(why) if message.is_url() => return url_text_fallback(formatter, message, why),
        Err(why) => return Err(why.into()),
    };

    if message.is_url() {
        return format_url_balloon(
            formatter,
            message,
            URLMessage::get_url_message_override(&parsed),
        );
    }

    let bubble = AppMessage::from_map(&parsed)?;
    let rendered = match balloon {
        CustomBalloon::Application(bundle_id) => {
            formatter.format_generic_app(&bubble, bundle_id, attachments, message)
        }
        CustomBalloon::ApplePay => formatter.format_apple_pay(&bubble),
        CustomBalloon::Fitness => formatter.format_fitness(&bubble),
        CustomBalloon::Slideshow => formatter.format_slideshow(&bubble),
        CustomBalloon::CheckIn => formatter.format_check_in(&bubble),
        CustomBalloon::FindMy => formatter.format_find_my(&bubble),
        CustomBalloon::Business => match BusinessMessage::from_map(&parsed) {
            Ok(business) => formatter.format_business(&business),
            // Older business payloads use the same bundle ID but do
            // not carry a supported interactive schema. Preserve the
            // generic app-card fallback for those rows.
            Err(_) => {
                let bundle_id = parse_balloon_bundle_id(message.balloon_bundle_id.as_deref())
                    .unwrap_or_default();
                formatter.format_generic_app(&bubble, bundle_id, attachments, message)
            }
        },
        CustomBalloon::Polls
        | CustomBalloon::Handwriting
        | CustomBalloon::DigitalTouch
        | CustomBalloon::URL => {
            return Err(PlistParseError::WrongMessageType.into());
        }
    };

    Ok(rendered)
}

/// Format a URL balloon from its resolved subtype.
///
/// `NoPayload` reaches the fallback from three sources: `payload_data` is
/// absent, the archive's root is null, or no URL subtype matched the parsed
/// metadata. Each means "no preview," not "corrupt": when the message carries
/// text (the URL itself) render that instead of an error stub. Every other
/// parse error surfaces unchanged.
fn format_url_balloon<F: BalloonFormatter>(
    formatter: &F,
    message: &Message,
    bubble: Result<URLOverride<'_>, PlistParseError>,
) -> Result<String, RuntimeError> {
    Ok(match bubble {
        Ok(URLOverride::Normal(b)) => formatter.format_url(message, &b),
        Ok(URLOverride::AppleMusic(b)) => formatter.format_music(&b),
        Ok(URLOverride::Collaboration(b)) => formatter.format_collaboration(&b),
        Ok(URLOverride::AppStore(b)) => formatter.format_app_store(&b),
        Ok(URLOverride::SharedPlacemark(b)) => formatter.format_placemark(&b),
        Err(why) => return url_text_fallback(formatter, message, why),
    })
}

/// Render a URL balloon with no preview metadata as its bare text.
fn url_text_fallback<F: BalloonFormatter>(
    formatter: &F,
    message: &Message,
    why: PlistParseError,
) -> Result<String, RuntimeError> {
    match why {
        PlistParseError::NoPayload if message.text.is_some() => {
            Ok(formatter.format_url(message, &URLMessage::default()))
        }
        why => Err(why.into()),
    }
}

// MARK: Check In

/// Build the footer line for a Check In balloon.
///
/// Format the first [`CheckInKind`] entry as `"<verb> at <time in zone>"`.
/// Return `None` without decodable Check In metadata; omit the footer in that case.
pub fn resolve_check_in_footer(balloon: &AppMessage, zone: &Zone) -> Option<String> {
    balloon.check_in_kind().map(|(kind, at)| {
        let at = format(&at.with_timezone(zone));
        match kind {
            CheckInKind::Expected => format!("Expected at {at}"),
            CheckInKind::WasExpected => format!("Was expected at {at}"),
            CheckInKind::CheckedIn => format!("Checked in at {at}"),
        }
    })
}

// MARK: Fitness

/// Replace the leading [`FITNESS_RECEIVER`] sentinel emitted by Fitness app
/// messages with [`YOU`] so the rendered string reads in first person.
/// Returns the input unchanged if the sentinel isn't present.
pub fn rewrite_fitness_receiver(text: String) -> String {
    if let Some(rest) = text.strip_prefix(FITNESS_RECEIVER) {
        format!("{YOU}{rest}")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::{format_url_balloon, rewrite_fitness_receiver};
    use crate::{Config, Options, app::export_type::ExportType, exporters::html::HTML};
    use imessage_database::error::plist::PlistParseError;

    #[test]
    fn rewrite_fitness_receiver_replaces_sentinel_prefix() {
        let input = "$(kIMTranscriptPluginBreadcrumbTextReceiverIdentifier) closed all three rings"
            .to_string();
        assert_eq!(
            rewrite_fitness_receiver(input),
            "You closed all three rings".to_string(),
        );
    }

    #[test]
    fn rewrite_fitness_receiver_passes_non_sentinel_text_through() {
        let input = "Alice closed all three rings".to_string();
        assert_eq!(rewrite_fitness_receiver(input.clone()), input);
    }

    #[test]
    fn url_payload_without_metadata_uses_message_text_fallback() {
        let config = Config::fake_app(Options::fake_options(ExportType::Html));
        let formatter = HTML::new(&config).unwrap();
        let mut message = Config::fake_message();
        message.text = Some("https://example.com".to_string());

        let actual =
            format_url_balloon(&formatter, &message, Err(PlistParseError::NoPayload)).unwrap();

        assert!(actual.contains("https://example.com"));
    }

    #[test]
    fn url_payload_without_metadata_still_errors_without_message_text() {
        let config = Config::fake_app(Options::fake_options(ExportType::Html));
        let formatter = HTML::new(&config).unwrap();
        let mut message = Config::fake_message();
        message.text = None;

        assert!(format_url_balloon(&formatter, &message, Err(PlistParseError::NoPayload)).is_err());
    }
}

#[cfg(test)]
mod row_tests {
    use std::fs;

    use imessage_database::{rusqlite::params, tables::messages::Message};

    use crate::{
        HTML, TXT,
        app::export_type::ExportType,
        exporters::shared::test_support::{
            ORDINARY, PERSON, SAMPLE_DATE, SAMPLE_DATE_LATER, insert_message, render,
            transcript_config, unsent_summary,
        },
    };

    /// Bundle ID, `payload_data` fixture, and some text of the TXT export for
    /// each kind of balloon. A URL with no payload is displayed as its text.
    const BALLOONS: [(&str, Option<&str>, &str); 12] = [
        (
            "com.apple.messages.URLBalloonProvider",
            Some("url_message/URL.plist"),
            "https://chrissardegna.com/\nChristopher Sardegna\n\n",
        ),
        (
            "com.apple.messages.URLBalloonProvider",
            None,
            "https://twitter.com/xxxxxxxxx/status/0000223300009216128\n\n",
        ),
        (
            "com.apple.Handwriting.HandwritingProvider",
            Some("handwritten_message/hello.bin"),
            "  **  ",
        ),
        (
            "com.apple.DigitalTouchBalloonProvider",
            Some("digital_touch_message/kiss.bin"),
            "Digital Touch Kiss (1 kiss)\n\n",
        ),
        (
            "com.apple.PassbookUIService.PeerPaymentMessagesExtension",
            Some("app_message/ApplePayRecurring.plist"),
            "Sending you $1 weekly starting Nov 18, 2023\n\n",
        ),
        (
            "com.apple.ActivityMessagesApp.MessagesExtension",
            Some("app_message/Game.plist"),
            "GamePigeon message: Dots & Boxes\n\n",
        ),
        (
            "com.apple.mobileslideshow.PhotosMessagesApp",
            Some("app_message/Slideshow.plist"),
            "Photo album: Home - 37 Photos",
        ),
        (
            "com.apple.SafetyMonitorApp.SafetyMonitorMessages",
            Some("app_message/CheckinTimer.plist"),
            "Check\u{a0}In: Timer Started\n",
        ),
        (
            "com.apple.findmy.FindMyMessagesApp",
            Some("app_message/FindMy.plist"),
            "Find My: Started Sharing Location\n\n",
        ),
        (
            "com.apple.messages.Polls",
            Some("app_message/PollCreate.plist"),
            "- Option 1 (0)\n- Option 2 (0)\n- Option 3 (0)\n- Option 4 (0)\n\n",
        ),
        (
            "com.apple.icloud.apps.messages.business.extension",
            Some("app_message/BusinessQuickReply.plist"),
            "Choose an option\n- Yes\n- No\n\n",
        ),
        (
            "com.contextoptional.OpenTable.Messages",
            Some("app_message/OpenTableInvited.plist"),
            "OpenTable message:\nRusty Grill - Boise\n",
        ),
    ];

    fn fixture(path: &str) -> Vec<u8> {
        fs::read(format!("../imessage-database/test_data/{path}")).unwrap()
    }

    #[test]
    fn edited_app_messages_render_like_unedited_ones() {
        let one_of_two_unsent = Some(unsent_summary(2, &[0]));
        // The first state is an unedited message.
        let edits = [
            (0, None),
            (SAMPLE_DATE_LATER, None),
            (
                SAMPLE_DATE_LATER,
                Some(fixture("edited_message/Edited.plist")),
            ),
            (0, one_of_two_unsent.clone()),
            (SAMPLE_DATE_LATER, one_of_two_unsent),
        ];
        let body = fixture("typedstream/URLMessage");

        for (bundle_id, payload, expected) in BALLOONS {
            let payload = payload.map(fixture);
            let config = transcript_config(ExportType::Txt, "Jane Doe", |db| {
                for (rowid, (date_edited, summary)) in (1..).zip(&edits) {
                    insert_message(db, rowid, ORDINARY, PERSON, "", None);
                    db.execute(
                        "UPDATE message SET text = NULL, date = ?2, date_edited = ?3,
                             message_summary_info = ?4, balloon_bundle_id = ?5,
                             payload_data = ?6, attributedBody = ?7
                         WHERE ROWID = ?1",
                        params![
                            rowid,
                            SAMPLE_DATE,
                            date_edited,
                            summary,
                            bundle_id,
                            payload,
                            body
                        ],
                    )
                    .unwrap();
                }
            });
            let txt = TXT::new(&config).unwrap();
            let html = HTML::new(&config).unwrap();

            let mut unedited = None;
            for (rowid, (date_edited, _)) in (1..).zip(&edits) {
                let guid = format!("guid-{rowid}");
                let source = &config.data_source;
                let message = Message::from_guid(&guid, source.db(), &source.capabilities).unwrap();
                assert_eq!(message.is_edited(), rowid > 1);

                let actual = [render(&txt, &message), render(&html, &message)]
                    .map(|rendered| rendered.replace(&guid, "guid"));
                assert!(actual[0].contains(expected), "{}", actual[0]);
                assert!(actual[1].contains("<div class=\"app\">"), "{}", actual[1]);
                assert_eq!(
                    &actual,
                    unedited.get_or_insert_with(|| actual.clone()),
                    "{bundle_id}, row {rowid}, edited {date_edited}"
                );
            }
        }
    }
}
