//! Telegram Bot API: request shapes and response parsing.

use std::fmt;

use serde::Serialize;

use crate::settings::{BotToken, Destination};

mod reply;

pub use reply::{
    bot_username, delete_outcome, edit_outcome, message_id, message_refused, moved_chat,
    read_chats, read_reply, Outcome, BOT_BUSY,
};

/// The longest text Telegram takes, counted in UTF-16 units as it counts.
pub const MAX_TEXT_CHARS: usize = 4096;

/// `text` as Telegram takes it: `None` when there is nothing to say (it
/// refuses an empty text), else cut to `MAX_TEXT_CHARS`.
pub fn fit_text(text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    let mut out = String::new();
    fmt::Write::write_str(&mut Fitting::new(&mut out), text).ok()?;
    Some(out)
}

/// Passes text on up to `MAX_TEXT_CHARS`, then drops the rest: a render
/// written through it holds no more than Telegram takes, however much its
/// template gives.
pub struct Fitting<'a> {
    out: &'a mut dyn fmt::Write,
    units: usize,
}

impl<'a> Fitting<'a> {
    pub fn new(out: &'a mut dyn fmt::Write) -> Self {
        Fitting { out, units: 0 }
    }
}

impl fmt::Write for Fitting<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let mut end = 0;
        for (at, c) in text.char_indices() {
            if self.units + c.len_utf16() > MAX_TEXT_CHARS {
                // Full: nothing after this fits, a shorter char neither.
                self.units = MAX_TEXT_CHARS;
                break;
            }
            self.units += c.len_utf16();
            end = at + c.len_utf8();
        }
        self.out.write_str(&text[..end])
    }
}

/// A chat (or a topic of a forum group) that wrote to the bot, offered as
/// the report destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Chat {
    pub id: i64,
    pub thread_id: Option<i64>,
    pub title: String,
}

/// The URL for `sendMessage`.
pub fn send_message_url(token: &BotToken) -> String {
    method_url(token, "sendMessage")
}

/// The URL for `editMessageText`.
pub fn edit_message_url(token: &BotToken) -> String {
    method_url(token, "editMessageText")
}

/// The URL for `deleteMessage`.
pub fn delete_message_url(token: &BotToken) -> String {
    method_url(token, "deleteMessage")
}

/// The `sendMessage` body as JSON: `{"chat_id":…,"message_thread_id":…,"text":"…"}`.
pub fn write_send_message(to: Destination, text: &str, out: &mut impl fmt::Write) -> fmt::Result {
    write_send_message_with(to, |w| w.write_str(text), out)
}

/// Streams a `sendMessage` body into `out`, writing the text via `write_text` through JSON escaping.
pub fn write_send_message_with(
    to: Destination,
    write_text: impl FnOnce(&mut dyn fmt::Write) -> fmt::Result,
    out: &mut impl fmt::Write,
) -> fmt::Result {
    out.write_str("{\"chat_id\":")?;
    write!(out, "{}", to.chat_id)?;
    if let Some(thread_id) = to.thread_id {
        out.write_str(",\"message_thread_id\":")?;
        write!(out, "{thread_id}")?;
    }
    out.write_str(",\"text\":\"")?;
    write_text(&mut crate::json::Escaped(out))?;
    out.write_str("\"}")
}

/// The `editMessageText` body as JSON: `{"chat_id":…,"message_id":…,"text":"…"}`.
pub fn write_edit_message(
    to: Destination,
    message_id: i64,
    text: &str,
    out: &mut impl fmt::Write,
) -> fmt::Result {
    write_edit_message_with(to, message_id, |w| w.write_str(text), out)
}

/// Streams an `editMessageText` body into `out`, writing the text via `write_text` through JSON escaping.
pub fn write_edit_message_with(
    to: Destination,
    message_id: i64,
    write_text: impl FnOnce(&mut dyn fmt::Write) -> fmt::Result,
    out: &mut impl fmt::Write,
) -> fmt::Result {
    out.write_str("{\"chat_id\":")?;
    write!(out, "{}", to.chat_id)?;
    out.write_str(",\"message_id\":")?;
    write!(out, "{message_id}")?;
    out.write_str(",\"text\":\"")?;
    write_text(&mut crate::json::Escaped(out))?;
    out.write_str("\"}")
}

/// The `deleteMessage` body as JSON: `{"chat_id":…,"message_id":…}`.
pub fn write_delete_message(
    to: Destination,
    message_id: i64,
    out: &mut impl fmt::Write,
) -> fmt::Result {
    out.write_str("{\"chat_id\":")?;
    write!(out, "{}", to.chat_id)?;
    out.write_str(",\"message_id\":")?;
    write!(out, "{message_id}")?;
    out.write_str("}")
}

/// The URL for `sendChatAction`.
pub fn chat_action_url(token: &BotToken) -> String {
    method_url(token, "sendChatAction")
}

/// The `sendChatAction` body: "typing" in the destination, which fails as
/// sending would (unknown chat, bot not in it, no such topic) yet leaves no
/// message behind.
pub fn write_chat_action(to: Destination, out: &mut impl fmt::Write) -> fmt::Result {
    write!(out, "{{\"chat_id\":{}", to.chat_id)?;
    if let Some(thread_id) = to.thread_id {
        write!(out, ",\"message_thread_id\":{thread_id}")?;
    }
    out.write_str(",\"action\":\"typing\"}")
}

/// Checks the token and gives the bot's username.
pub fn get_me(token: &BotToken) -> String {
    method_url(token, "getMe")
}

/// Recent messages to the bot; the chats they came from.
pub fn get_updates(token: &BotToken) -> String {
    method_url(token, "getUpdates")
}

fn method_url(token: &BotToken, method: &str) -> String {
    format!("https://api.telegram.org/bot{}/{method}", token.as_str())
}

#[cfg(test)]
mod tests {
    use super::reply::*;
    use super::*;
    use serde_json::Value;

    #[test]
    fn a_group_made_a_supergroup_names_its_new_chat() {
        let reply = br#"{"ok":false,"error_code":400,"description":"Bad Request: group chat was upgraded to a supergroup chat","parameters":{"migrate_to_chat_id":-1005831411747}}"#;
        let error = read_reply(400, &mut reply.as_slice()).unwrap_err();
        assert!(error.contains("-1005831411747"), "{error}");
        assert_eq!(moved_chat(&error), Some(-1005831411747));
    }

    #[test]
    fn other_refusals_name_no_new_chat() {
        let reply = br#"{"ok":false,"error_code":400,"description":"Bad Request: chat not found"}"#;
        let error = read_reply(400, &mut reply.as_slice()).unwrap_err();
        assert_eq!(moved_chat(&error), None);
        let reply = br#"{"ok":false,"error_code":429,"description":"Too Many Requests: retry after 5","parameters":{"retry_after":5}}"#;
        let error = read_reply(429, &mut reply.as_slice()).unwrap_err();
        assert_eq!(moved_chat(&error), None);
        assert_eq!(moved_chat("Telegram: Bad Request"), None);
    }

    fn refused(status: u16, description: &str) -> String {
        let reply =
            format!(r#"{{"ok":false,"error_code":{status},"description":"{description}"}}"#);
        read_reply(status, &mut reply.as_bytes()).unwrap_err()
    }

    #[test]
    fn a_message_telegram_will_never_take_is_told_from_a_chat_problem() {
        let empty = refused(400, "Bad Request: message text is empty");
        assert!(message_refused(&empty), "{empty}");
        assert!(message_refused(&refused(
            400,
            "Bad Request: message is too long"
        )));
        // These hold for every message: the owner fixes the chat, and they go.
        assert!(!message_refused(&refused(
            400,
            "Bad Request: chat not found"
        )));
        assert!(!message_refused(&refused(
            403,
            "Forbidden: bot was blocked by the user"
        )));
        assert!(!message_refused(&refused(
            429,
            "Too Many Requests: retry after 5"
        )));
        assert!(!message_refused(&refused(401, "Unauthorized")));
        assert!(!message_refused("немає зв'язку з Telegram (timeout)"));
    }

    #[test]
    fn a_text_is_sent_as_telegram_takes_it() {
        assert_eq!(fit_text(" \n\t "), None, "nothing to say");
        assert_eq!(fit_text("Світло є").as_deref(), Some("Світло є"));
        let long = "ї".repeat(MAX_TEXT_CHARS + 10);
        let cut = fit_text(&long).unwrap();
        assert_eq!(cut.chars().count(), MAX_TEXT_CHARS);
        assert!(long.starts_with(&cut));
    }

    #[test]
    fn a_text_written_in_pieces_stops_growing_at_telegrams_limit() {
        // A render writes piece by piece: what it holds stays bounded
        // however much the template would give.
        use std::fmt::Write;
        let mut out = String::new();
        let mut fitting = Fitting::new(&mut out);
        for _ in 0..10_000 {
            fitting.write_str("😀ї").unwrap();
        }
        let units: usize = out.chars().map(char::len_utf16).sum();
        assert!(
            units <= MAX_TEXT_CHARS && units > MAX_TEXT_CHARS - 3,
            "{units}"
        );
        assert!(out.starts_with("😀ї😀ї"));
    }

    const TOKEN: &str = "123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw";

    fn token() -> BotToken {
        BotToken::parse(TOKEN).unwrap()
    }

    #[test]
    fn builds_requests() {
        assert_eq!(
            send_message_url(&token()),
            format!("https://api.telegram.org/bot{TOKEN}/sendMessage")
        );
        assert_eq!(
            edit_message_url(&token()),
            format!("https://api.telegram.org/bot{TOKEN}/editMessageText")
        );
        assert_eq!(
            delete_message_url(&token()),
            format!("https://api.telegram.org/bot{TOKEN}/deleteMessage")
        );
        assert_eq!(
            get_me(&token()),
            format!("https://api.telegram.org/bot{TOKEN}/getMe")
        );
        assert_eq!(
            get_updates(&token()),
            format!("https://api.telegram.org/bot{TOKEN}/getUpdates")
        );

        let to = Destination {
            chat_id: -100,
            thread_id: None,
        };
        let mut out = String::new();
        let mut count = crate::json::Count(0);
        let text = "Світло є & ok \"quoted\" \\ \n newline";
        write_send_message(to, text, &mut out).unwrap();
        write_send_message(to, text, &mut count).unwrap();
        assert_eq!(count.0, out.len());

        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["chat_id"], -100);
        assert_eq!(parsed.get("message_thread_id"), None);
        assert_eq!(parsed["text"], text);
    }

    #[test]
    fn checks_a_destination_without_a_message() {
        assert_eq!(
            chat_action_url(&token()),
            format!("https://api.telegram.org/bot{TOKEN}/sendChatAction")
        );
        let mut out = String::new();
        write_chat_action(
            Destination {
                chat_id: -100,
                thread_id: Some(77),
            },
            &mut out,
        )
        .unwrap();
        assert_eq!(
            out,
            r#"{"chat_id":-100,"message_thread_id":77,"action":"typing"}"#
        );
        out.clear();
        write_chat_action(
            Destination {
                chat_id: 5,
                thread_id: None,
            },
            &mut out,
        )
        .unwrap();
        assert_eq!(out, r#"{"chat_id":5,"action":"typing"}"#);
    }

    #[test]
    fn builds_edit_and_delete_requests() {
        let to = Destination {
            chat_id: -100,
            thread_id: Some(77),
        };
        let mut out = String::new();
        let mut count = crate::json::Count(0);
        let text = "hi \"quoted\" \\ \n 🇺🇦";
        write_edit_message(to, 42, text, &mut out).unwrap();
        write_edit_message(to, 42, text, &mut count).unwrap();
        assert_eq!(count.0, out.len());

        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["chat_id"], -100);
        assert_eq!(parsed["message_id"], 42);
        assert_eq!(parsed["text"], text);
        assert_eq!(parsed.get("message_thread_id"), None);
        assert_eq!(
            out,
            "{\"chat_id\":-100,\"message_id\":42,\"text\":\"hi \\\"quoted\\\" \\\\ \\n 🇺🇦\"}"
        );

        let mut del_out = String::new();
        let mut del_count = crate::json::Count(0);
        write_delete_message(to, 42, &mut del_out).unwrap();
        write_delete_message(to, 42, &mut del_count).unwrap();
        assert_eq!(del_count.0, del_out.len());

        let del_parsed: Value = serde_json::from_str(&del_out).unwrap();
        assert_eq!(del_parsed["chat_id"], -100);
        assert_eq!(del_parsed["message_id"], 42);
        assert_eq!(del_parsed.get("message_thread_id"), None);
        assert_eq!(del_out, "{\"chat_id\":-100,\"message_id\":42}");
    }

    #[test]
    fn sends_into_a_forum_topic() {
        let to = Destination {
            chat_id: -100,
            thread_id: Some(77),
        };
        let mut out = String::new();
        let mut count = crate::json::Count(0);
        let text = "hi \t \\ \" \n 🇺🇦";
        write_send_message(to, text, &mut out).unwrap();
        write_send_message(to, text, &mut count).unwrap();
        assert_eq!(count.0, out.len());

        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["chat_id"], -100);
        assert_eq!(parsed["message_thread_id"], 77);
        assert_eq!(parsed["text"], text);
    }

    #[test]
    fn successful_call_gives_its_result() {
        let reply = br#"{"ok":true,"result":{"id":1}}"#;
        let val: Value = read_reply(200, &mut reply.as_slice()).unwrap();
        assert_eq!(val["id"], 1);

        // What is not kept is skipped, not read into memory.
        let sent = read_reply(
            200,
            &mut br#"{"ok":true,"result":{"message_id":42,"text":"ignored"}}"#.as_slice(),
        )
        .unwrap();
        assert_eq!(sent, serde_json::json!({"message_id": 42}));

        let ignored = read_reply(
            200,
            &mut br#"{"ok":true,"result":{"other":42,"text":"ignored"}}"#.as_slice(),
        )
        .unwrap();
        assert_eq!(ignored, serde_json::json!({}));
    }

    #[test]
    fn reads_message_id_from_send_message_reply() {
        let json = r#"{"ok":true,"result":{"message_id":123456,"from":{"id":99,"is_bot":true,"first_name":"Bot"},"chat":{"id":-100,"title":"Group","type":"supergroup"},"date":1700000000,"text":"Power on"}}"#;
        let result = read_reply(200, &mut json.as_bytes()).unwrap();
        assert_eq!(message_id(&result), Ok(123456));

        let missing = serde_json::json!({"id": 1});
        assert_eq!(
            message_id(&missing),
            Err("Telegram не повернув id повідомлення".to_string())
        );
    }

    #[test]
    fn classifies_edit_and_delete_outcomes() {
        // Edit success
        let ok_edit = read_reply(
            200,
            &mut br#"{"ok":true,"result":{"message_id":42}}"#.as_slice(),
        );
        assert_eq!(edit_outcome(ok_edit), Ok(Outcome::Done));

        // Edit not modified is success
        let not_modified = read_reply(400, &mut br#"{"ok":false,"error_code":400,"description":"Bad Request: message is not modified: specified new message content and reply markup are exactly the same as a current content and reply markup of the message"}"#.as_slice());
        assert_eq!(edit_outcome(not_modified), Ok(Outcome::Done));

        // Edit message to edit not found -> Gone
        let edit_not_found = read_reply(
            400,
            &mut br#"{"ok":false,"error_code":400,"description":"Bad Request: message to edit not found"}"#.as_slice(),
        );
        assert_eq!(edit_outcome(edit_not_found), Ok(Outcome::Gone));

        // Edit can't be edited -> Gone
        let cant_edit = read_reply(
            400,
            &mut br#"{"ok":false,"error_code":400,"description":"Bad Request: message can't be edited"}"#.as_slice(),
        );
        assert_eq!(edit_outcome(cant_edit), Ok(Outcome::Gone));

        // Edit other error -> Err
        let edit_blocked = read_reply(
            403,
            &mut br#"{"ok":false,"error_code":403,"description":"Forbidden: bot was blocked by the user"}"#.as_slice(),
        );
        assert_eq!(
            edit_outcome(edit_blocked),
            Err("Бот не може писати в цей чат: його заблоковано або видалено з групи".to_string())
        );

        // Delete success
        let ok_del = read_reply(200, &mut br#"{"ok":true,"result":true}"#.as_slice());
        assert_eq!(delete_outcome(ok_del), Ok(Outcome::Done));

        // Delete message to delete not found -> Gone
        let del_not_found = read_reply(
            400,
            &mut br#"{"ok":false,"error_code":400,"description":"Bad Request: message to delete not found"}"#
                .as_slice(),
        );
        assert_eq!(delete_outcome(del_not_found), Ok(Outcome::Gone));

        // Delete can't be deleted -> Gone
        let cant_delete = read_reply(
            400,
            &mut br#"{"ok":false,"error_code":400,"description":"Bad Request: message can't be deleted"}"#.as_slice(),
        );
        assert_eq!(delete_outcome(cant_delete), Ok(Outcome::Gone));

        // Delete other error -> Err
        let del_unauthorized = read_reply(
            401,
            &mut br#"{"ok":false,"error_code":401,"description":"Unauthorized"}"#.as_slice(),
        );
        assert_eq!(
            delete_outcome(del_unauthorized),
            Err("Telegram не приймає токен бота".to_string())
        );
    }

    #[test]
    fn errors_are_explained_to_the_user() {
        let cases = [
            (
                401,
                r#"{"ok":false,"error_code":401,"description":"Unauthorized"}"#,
                "Telegram не приймає токен бота",
            ),
            (
                404,
                r#"{"ok":false,"error_code":404,"description":"Not Found"}"#,
                "Telegram не приймає токен бота",
            ),
            (
                400,
                r#"{"ok":false,"description":"Bad Request: chat not found"}"#,
                "Чат не знайдено — напишіть боту /start і перевірте Chat ID",
            ),
            (
                403,
                r#"{"ok":false,"description":"Forbidden: bot was blocked by the user"}"#,
                "Бот не може писати в цей чат: його заблоковано або видалено з групи",
            ),
            (
                409,
                r#"{"ok":false,"description":"Conflict: can't use getUpdates method while webhook is active"}"#,
                "У бота ввімкнено webhook — вимкніть його (deleteWebhook)",
            ),
            (
                409,
                r#"{"ok":false,"error_code":409,"description":"Conflict: terminated by other getUpdates request; make sure that only one bot instance is running"}"#,
                BOT_BUSY,
            ),
            (
                429,
                r#"{"ok":false,"description":"Too Many Requests: retry after 5"}"#,
                "Telegram: Too Many Requests: retry after 5",
            ),
        ];
        for (status, body, expected) in cases {
            assert_eq!(
                read_reply(status, &mut body.as_bytes()),
                Err(expected.to_string()),
                "{status}"
            );
        }
    }

    #[test]
    fn unreadable_response_is_reported_with_its_code() {
        assert_eq!(
            read_reply(502, &mut b"<html>".as_slice()),
            Err("Telegram: незрозуміла відповідь (код 502)".to_string())
        );
    }

    #[test]
    fn ok_with_missing_result_is_unreadable() {
        assert_eq!(
            read_reply(200, &mut br#"{"ok":true}"#.as_slice()),
            Err("Telegram: незрозуміла відповідь (код 200)".to_string())
        );
    }

    #[test]
    fn reads_bot_username() {
        let ok = r#"{"ok":true,"result":{"id": 1, "is_bot": true, "first_name": "Світло", "username": "svitlo_bot"}}"#;
        assert_eq!(
            read_reply(200, &mut ok.as_bytes()).and_then(|me| bot_username(&me)),
            Ok("svitlo_bot".to_string())
        );

        let missing = br#"{"ok":true,"result":{"id": 1, "is_bot": true}}"#;
        assert_eq!(
            read_reply(200, &mut missing.as_slice()).and_then(|me| bot_username(&me)),
            Err("Telegram не повернув ім'я бота".to_string())
        );

        let err = br#"{"ok":false,"error_code":401,"description":"Unauthorized"}"#;
        assert_eq!(
            read_reply(401, &mut err.as_slice()).and_then(|me| bot_username(&me)),
            Err("Telegram не приймає токен бота".to_string())
        );
    }

    #[test]
    fn lists_distinct_chats_newest_first() {
        let json = r#"{"ok":true,"result":[
            {"update_id": 1, "message": {"chat": {"id": 42, "type": "private", "first_name": "Олена", "last_name": "К"}}},
            {"update_id": 2, "message": {"chat": {"id": -100, "type": "group", "title": "Сім'я"}}},
            {"update_id": 3, "my_chat_member": {"chat": {"id": -200, "type": "supergroup", "title": "Будинок"}}},
            {"update_id": 4, "channel_post": {"chat": {"id": -300, "type": "channel", "title": "Канал"}}},
            {"update_id": 5, "message": {"chat": {"id": 42, "type": "private", "first_name": "Олена", "last_name": "К"}}},
            {"update_id": 6, "message": {"chat": {"id": 7, "type": "private", "username": "petro"}}},
            {"update_id": 7, "edited_message": {"chat": {"id": 8, "type": "private", "first_name": "Іван"}}}
        ]}"#;
        assert_eq!(
            read_chats(200, &mut json.as_bytes()),
            Ok(vec![
                Chat {
                    id: 8,
                    thread_id: None,
                    title: "Іван".to_string()
                },
                Chat {
                    id: 7,
                    thread_id: None,
                    title: "@petro".to_string()
                },
                Chat {
                    id: 42,
                    thread_id: None,
                    title: "Олена К".to_string()
                },
                Chat {
                    id: -300,
                    thread_id: None,
                    title: "Канал".to_string()
                },
                Chat {
                    id: -200,
                    thread_id: None,
                    title: "Будинок".to_string()
                },
                Chat {
                    id: -100,
                    thread_id: None,
                    title: "Сім'я".to_string()
                },
            ])
        );
    }

    #[test]
    fn forum_topics_are_separate_destinations() {
        let json = r#"{"ok":true,"result":[
            {"update_id": 1, "message": {"chat": {"id": -500, "type": "supergroup", "title": "Будинок", "is_forum": true}, "message_thread_id": 7, "is_topic_message": true,
                "reply_to_message": {"message_thread_id": 7, "forum_topic_created": {"name": "Світло"}}}},
            {"update_id": 2, "message": {"chat": {"id": -500, "type": "supergroup", "title": "Будинок", "is_forum": true}}},
            {"update_id": 3, "message": {"chat": {"id": -500, "type": "supergroup", "title": "Будинок", "is_forum": true}, "message_thread_id": 9, "is_topic_message": true}},
            {"update_id": 4, "message": {"chat": {"id": -100, "type": "supergroup", "title": "Сім'я"},
                "message_thread_id": 3, "reply_to_message": {"message_id": 3}}},
            {"update_id": 5, "message": {"chat": {"id": -500, "type": "supergroup", "title": "Будинок", "is_forum": true}, "message_thread_id": 7, "is_topic_message": true}}
        ]}"#;
        assert_eq!(
            read_chats(200, &mut json.as_bytes()),
            Ok(vec![
                Chat {
                    id: -500,
                    thread_id: Some(7),
                    title: "Будинок › Світло".to_string()
                },
                Chat {
                    id: -100,
                    thread_id: None,
                    title: "Сім'я".to_string()
                },
                Chat {
                    id: -500,
                    thread_id: Some(9),
                    title: "Будинок › гілка 9".to_string()
                },
                Chat {
                    id: -500,
                    thread_id: None,
                    title: "Будинок › General".to_string()
                },
            ])
        );
    }

    #[test]
    fn topic_names_belong_to_their_forum() {
        let json = r#"{"ok":true,"result":[
            {"update_id": 1, "message": {"chat": {"id": -500, "type": "supergroup", "title": "Будинок", "is_forum": true}, "message_thread_id": 7, "is_topic_message": true,
                "reply_to_message": {"message_thread_id": 7, "forum_topic_created": {"name": "Світло"}}}},
            {"update_id": 2, "message": {"chat": {"id": -600, "type": "supergroup", "title": "Робота", "is_forum": true}, "message_thread_id": 7, "is_topic_message": true}}
        ]}"#;
        let chats = read_chats(200, &mut json.as_bytes()).unwrap();
        assert_eq!(chats[0].title, "Робота › гілка 7");
    }

    #[test]
    fn each_topic_keeps_its_latest_name() {
        let json = r#"{"ok":true,"result":[
            {"update_id": 1, "message": {"chat": {"id": -500, "title": "Будинок", "is_forum": true}, "message_thread_id": 7, "is_topic_message": true,
                "forum_topic_created": {"name": "Світло"}}},
            {"update_id": 2, "message": {"chat": {"id": -500, "title": "Будинок", "is_forum": true}, "message_thread_id": 9, "is_topic_message": true,
                "forum_topic_created": {"name": "Вода"}}},
            {"update_id": 3, "message": {"chat": {"id": -500, "title": "Будинок", "is_forum": true}, "message_thread_id": 7, "is_topic_message": true,
                "forum_topic_edited": {"name": "Електрика"}}}
        ]}"#;
        let chats = read_chats(200, &mut json.as_bytes()).unwrap();
        let titles: Vec<&str> = chats.iter().map(|chat| chat.title.as_str()).collect();
        assert_eq!(titles, ["Будинок › Електрика", "Будинок › Вода"]);
    }

    #[test]
    fn deleted_topic_is_explained() {
        assert_eq!(
            read_reply(
                400,
                &mut br#"{"ok":false,"description":"Bad Request: message thread not found"}"#
                    .as_slice()
            ),
            Err("Гілку форуму не знайдено — можливо, її видалено. Оберіть чат заново".to_string())
        );
    }

    #[test]
    fn updates_without_chats_are_skipped() {
        assert_eq!(
            read_chats(
                200,
                &mut br#"{"ok":true,"result":[{"update_id": 1, "poll": {}}]}"#.as_slice()
            ),
            Ok(vec![])
        );
        assert_eq!(
            read_chats(200, &mut br#"{"ok":true,"result":[]}"#.as_slice()),
            Ok(vec![])
        );
    }

    #[test]
    fn a_topic_edit_without_a_name_does_not_spoil_the_list() {
        // Changing only a topic's icon sends `forum_topic_edited` without `name`.
        let json = r#"{"ok":true,"result":[{"update_id":1,"message":{"chat":{"id":-5,"title":"Дім","is_forum":true},
            "is_topic_message":true,"message_thread_id":3,"forum_topic_edited":{"icon_custom_emoji_id":"1"}}}]}"#;
        let chats = read_chats(200, &mut json.as_bytes()).unwrap();
        assert_eq!(
            chats,
            vec![Chat {
                id: -5,
                thread_id: Some(3),
                title: "Дім › гілка 3".to_string()
            }]
        );
    }
}
