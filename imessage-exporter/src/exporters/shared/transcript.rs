/*!
 Sender lines and introductions for shared Emergency SOS transcripts.

 A transcript holds messages from the person in the emergency and from emergency
 services. The wording and the rules here match Messages in macOS 27.3.1 (26C91).
*/

use std::borrow::Cow;

use imessage_database::tables::{
    chat::Chat,
    messages::{Message, models::TranscriptLabel},
};

use crate::{app::runtime::Config, exporters::shared::announcement::sole_participant};

/// Sender line for a labelled message from emergency services.
const EMERGENCY_SERVICES: &str = "Emergency Services";
/// Sender line for information shared with the dispatcher.
const DISPATCHER_INFORMATION: &str = "Information sent to dispatcher";
/// Suffix of the `handle.id` of emergency services.
const EMERGENCY_SERVICES_SUFFIX: &str = "eServices";
/// Name in the introduction when we cannot identify the person in the emergency.
const SOMEONE: &str = "Someone";

/// Return the sender line of `message`: the sender's display name, or the label
/// displayed in its place in a shared emergency transcript.
///
/// Read the label only for a received message in a transcript. For any other
/// message, the cost is at most a chat lookup and a prefix comparison. Look the
/// chat up directly: [`Config::conversation`] would print its missing-chat
/// warning here and again when we resolve the output file.
///
/// Keep the display name if we cannot tell whether the sender is emergency
/// services: any label could then name the wrong party.
pub(crate) fn sender_line<'a>(message: &'a Message, config: &'a Config) -> Cow<'a, str> {
    let name = config.who(
        message.handle_id,
        message.is_from_me(),
        &message.destination_caller_id,
    );

    if message.is_from_me()
        || !message
            .chat_rowid()
            .and_then(|chat_id| config.chatrooms.get(&chat_id))
            .is_some_and(Chat::is_emergency_transcript)
    {
        return Cow::Borrowed(name);
    }

    let Some(from_emergency_services) = message
        .handle_id
        .and_then(|handle_id| is_emergency_services(handle_id, config))
    else {
        return Cow::Borrowed(name);
    };

    match message.get_transcript_label(config.data_source.db()) {
        Some(_) if from_emergency_services => Cow::Borrowed(EMERGENCY_SERVICES),
        Some(TranscriptLabel::ToEmergencyServices) => {
            Cow::Owned(format!("{name} to: {EMERGENCY_SERVICES}"))
        }
        Some(TranscriptLabel::DispatcherInformation) => Cow::Borrowed(DISPATCHER_INFORMATION),
        Some(TranscriptLabel::Unknown(_)) | None => Cow::Borrowed(name),
    }
}

/// Return the name of the person in the emergency for a transcript's
/// introduction: the chat's sole participant other than emergency services, or
/// [`SOMEONE`] if there is not exactly one.
pub(crate) fn introduction_name<'a>(chat: &Chat, config: &'a Config) -> &'a str {
    person_in_emergency(chat, config).unwrap_or(SOMEONE)
}

/// Return `None` if any participant might be emergency services: the name could
/// then belong to the wrong party.
fn person_in_emergency<'a>(chat: &Chat, config: &'a Config) -> Option<&'a str> {
    let mut people = Vec::new();
    for handle_id in config.chatroom_participants.get(&chat.rowid)? {
        if !is_emergency_services(*handle_id, config)? {
            people.push(*handle_id);
        }
    }
    sole_participant(&people, config)
}

/// Whether a handle belongs to emergency services: its `handle.id` ends with
/// [`EMERGENCY_SERVICES_SUFFIX`].
///
/// In [`Config`], we store addresses per group. Return `None` when they do not
/// settle it: the handle is unmapped, its group mixes both kinds of address, or
/// it is handle `0`, the database owner, also stored for an unknown sender.
fn is_emergency_services(handle_id: i32, config: &Config) -> Option<bool> {
    if handle_id == 0 {
        return None;
    }
    let mut matches = config
        .resolve_participant(handle_id)?
        .addresses
        .iter()
        .map(|id| id.ends_with(EMERGENCY_SERVICES_SUFFIX));
    let first = matches.next()?;
    matches.all(|is_match| is_match == first).then_some(first)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use imessage_database::{rusqlite::Connection, tables::messages::Message};

    use super::{introduction_name, sender_line};
    use crate::{
        Config, HTML, TXT,
        app::{export_type::ExportType, sanitizers::sanitize_html},
        exporters::shared::test_support::{
            ORDINARY, PERSON, SERVICES, TRANSCRIPT, insert_message, render, transcript_config,
        },
    };

    const NAME: &str = "Jane <Doe>";

    /// Read the messages in `chat` through the row reader, in date order.
    fn messages(config: &Config, chat: i32) -> Vec<Message> {
        let source = &config.data_source;
        let mut statement = Message::stream_rows(
            source.db(),
            &source.capabilities,
            &config.options.query_context,
        )
        .unwrap();
        Message::rows(&mut statement, [])
            .unwrap()
            .map(Result::unwrap)
            .filter(|message| message.chat_id == Some(chat))
            .collect()
    }

    /// Render one message in `chat` per `(handle, code, expected)` case in both
    /// formats and compare its sender line. Run `update` after inserting them.
    fn assert_sender_lines(chat: i32, update: &str, cases: &[(i32, Option<i64>, &str)]) {
        let insert = |db: &Connection| {
            for (rowid, (handle, code, _)) in (1..).zip(cases) {
                insert_message(db, rowid, chat, *handle, "Text", *code);
            }
            db.execute_batch(update).unwrap();
        };

        let config = transcript_config(ExportType::Txt, NAME, insert);
        let exporter = TXT::new(&config).unwrap();
        let rows = messages(&config, chat);
        assert_eq!(rows.len(), cases.len());
        for (message, case) in rows.iter().zip(cases) {
            let actual = render(&exporter, message);
            assert_eq!(actual.lines().nth(1), Some(case.2), "{case:?}");
        }

        let config = transcript_config(ExportType::Html, NAME, insert);
        let exporter = HTML::new(&config).unwrap();
        let rows = messages(&config, chat);
        assert_eq!(rows.len(), cases.len());
        for (message, case) in rows.iter().zip(cases) {
            let actual = render(&exporter, message);
            let expected = format!("<span class=\"sender\">{}</span>", sanitize_html(case.2));
            assert!(actual.contains(&expected), "{case:?}: {actual}");
        }
    }

    #[test]
    fn labels_the_person_in_the_emergency() {
        assert_sender_lines(
            TRANSCRIPT,
            "",
            &[
                (PERSON, Some(1), "Jane <Doe> to: Emergency Services"),
                (PERSON, Some(2), "Information sent to dispatcher"),
                (PERSON, Some(3), NAME),
                (PERSON, Some(0), NAME),
                (PERSON, Some(-1), NAME),
                (PERSON, None, NAME),
            ],
        );
    }

    #[test]
    fn labels_emergency_services_for_any_code() {
        assert_sender_lines(
            TRANSCRIPT,
            "",
            &[
                (SERVICES, Some(1), "Emergency Services"),
                (SERVICES, Some(2), "Emergency Services"),
                (SERVICES, Some(3), "Emergency Services"),
                (SERVICES, Some(0), "stewie:eServices"),
                (SERVICES, Some(-1), "stewie:eServices"),
                (SERVICES, None, "stewie:eServices"),
            ],
        );
    }

    /// A sent message can store its recipient's handle.
    #[test]
    fn never_labels_the_local_user() {
        assert_sender_lines(
            TRANSCRIPT,
            "UPDATE message SET is_from_me = 1;",
            &[
                (0, Some(1), "Me"),
                (0, Some(2), "Me"),
                (PERSON, Some(1), "Me"),
                (PERSON, Some(2), "Me"),
                (SERVICES, Some(1), "Me"),
            ],
        );
    }

    #[test]
    fn never_labels_an_ordinary_chat() {
        assert_sender_lines(
            ORDINARY,
            "",
            &[
                (PERSON, Some(1), NAME),
                (PERSON, Some(2), NAME),
                (SERVICES, Some(1), "stewie:eServices"),
            ],
        );
    }

    /// Any label could be wrong if the sender might be either party.
    #[test]
    fn unidentified_sender_keeps_the_usual_name() {
        let mut config = transcript_config(ExportType::Txt, NAME, |db| {
            for rowid in 1..=4 {
                insert_message(db, rowid, TRANSCRIPT, PERSON, "Text", Some(1));
            }
            db.execute_batch(
                "UPDATE message SET handle_id = NULL WHERE ROWID = 1;
                 UPDATE message SET handle_id = 0 WHERE ROWID = 2;
                 UPDATE message SET handle_id = 99 WHERE ROWID = 3;",
            )
            .unwrap();
        });
        let person = config.real_participants[&PERSON];
        config
            .participants
            .get_mut(&person)
            .unwrap()
            .addresses
            .insert("stewie:eServices".to_string());

        let lines: Vec<String> = messages(&config, TRANSCRIPT)
            .iter()
            .map(|message| sender_line(message, &config).into_owned())
            .collect();
        assert_eq!(lines, ["Unknown", "Me", "Unknown", NAME]);
    }

    /// Introduction name of a transcript with `participants`. Handle 3 is
    /// another handle of [`PERSON`], handle 4 is a second person, and handle 99
    /// is not in the `handle` table.
    fn introduced(participants: &[i32]) -> String {
        let mut config = transcript_config(ExportType::Txt, NAME, |db| {
            db.execute_batch(
                "INSERT INTO handle (ROWID, id, service) VALUES
                     (3, '+15555550100', 'SMS'), (4, '+15555550101', 'iMessage');",
            )
            .unwrap();
        });
        config.chatroom_participants.insert(
            TRANSCRIPT,
            participants.iter().copied().collect::<BTreeSet<i32>>(),
        );
        introduction_name(&config.chatrooms[&TRANSCRIPT], &config).to_string()
    }

    #[test]
    fn introduces_the_only_person_in_the_chat() {
        assert_eq!(introduced(&[SERVICES, PERSON]), NAME);
        assert_eq!(introduced(&[PERSON]), NAME);
        assert_eq!(introduced(&[SERVICES, PERSON, 3]), NAME);
        // Without a contact, the usual display name is the address.
        assert_eq!(introduced(&[SERVICES, 4]), "+15555550101");
    }

    #[test]
    fn introduces_someone_without_exactly_one_person() {
        for participants in [
            &[][..],
            &[SERVICES],
            &[SERVICES, PERSON, 4],
            &[SERVICES, 99],
            &[SERVICES, PERSON, 99],
        ] {
            assert_eq!(introduced(participants), "Someone", "{participants:?}");
        }
    }

    #[test]
    fn introduces_someone_for_a_chat_without_participants() {
        let mut config = transcript_config(ExportType::Txt, NAME, |_| {});
        config.chatroom_participants.remove(&TRANSCRIPT);
        let chat = &config.chatrooms[&TRANSCRIPT];
        assert_eq!(introduction_name(chat, &config), "Someone");
    }

    #[test]
    fn introduces_someone_if_the_person_shares_a_group_with_emergency_services() {
        let mut config = transcript_config(ExportType::Txt, NAME, |_| {});
        let person = config.real_participants[&PERSON];
        config.real_participants.insert(SERVICES, person);
        config
            .participants
            .get_mut(&person)
            .unwrap()
            .addresses
            .insert("stewie:eServices".to_string());
        let chat = &config.chatrooms[&TRANSCRIPT];
        assert_eq!(introduction_name(chat, &config), "Someone");
    }
}
