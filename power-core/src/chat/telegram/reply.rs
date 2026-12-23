//! Reading the Bot API's replies: only the keys that matter are kept,
//! as they come off the socket.

use std::io::Read;

use serde_json::Value;

use crate::json::read::{Bad, Reader};

use super::Chat;

/// Keys kept from a reply: what `getMe`, `getUpdates`, `sendMessage` and an error need.
/// Everything else — message texts, entities, photos — is skipped as it
/// is read and never held in memory.
pub(super) const KEPT: [&str; 24] = [
    "ok",
    "description",
    "parameters",
    "migrate_to_chat_id",
    "result",
    "username",
    "message",
    "edited_message",
    "channel_post",
    "my_chat_member",
    "chat_member",
    "chat",
    "id",
    "title",
    "first_name",
    "last_name",
    "is_forum",
    "is_topic_message",
    "message_thread_id",
    "forum_topic_created",
    "forum_topic_edited",
    "name",
    "reply_to_message",
    "message_id",
];

/// The outcome of editing or deleting a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Gone,
}

/// Classifies the outcome of an `editMessageText` call.
pub fn edit_outcome(result: Result<Value, String>) -> Result<Outcome, String> {
    match result {
        Ok(_) => Ok(Outcome::Done),
        Err(err) if err.contains("message is not modified") => Ok(Outcome::Done),
        Err(err) if is_gone(&err) => Ok(Outcome::Gone),
        Err(err) => Err(err),
    }
}

/// Classifies the outcome of a `deleteMessage` call.
pub fn delete_outcome(result: Result<Value, String>) -> Result<Outcome, String> {
    match result {
        Ok(_) => Ok(Outcome::Done),
        Err(err) if is_gone(&err) => Ok(Outcome::Gone),
        Err(err) => Err(err),
    }
}

pub(super) fn is_gone(err: &str) -> bool {
    err.contains("message to edit not found")
        || err.contains("message to delete not found")
        || err.contains("message can't be edited")
        || err.contains("message can't be deleted")
}

/// Another program polls the same bot and takes its updates first, so the
/// device never sees the messages written to the bot.
pub const BOT_BUSY: &str =
    "Цього бота вже читає інша програма чи пристрій і забирає повідомлення першою. \
     Вимкніть її, поки налаштовуєте, або створіть для пристрою окремого бота";

/// Longer strings are dropped: no kept value is near it (names and titles
/// are at most 128 characters).
pub(super) const MAX_KEPT_STRING: usize = 1024;

/// Reads a Bot API reply from `reader` as it comes: its `result`, with only
/// the kept keys, or a message for the user.
pub fn read_reply(status: u16, reader: &mut dyn Read) -> Result<Value, String> {
    let mut value = Value::Null;
    read_with(status, reader, &mut |r| {
        r.value(&kept, MAX_KEPT_STRING).map(|result| value = result)
    })?;
    Ok(value)
}

/// Distinct chats from a `getUpdates` reply, newest first, read one update
/// at a time. Each topic of a forum group that wrote to the bot is a
/// destination of its own.
pub fn read_chats(status: u16, reader: &mut dyn Read) -> Result<Vec<Chat>, String> {
    let mut found = Found::default();
    read_with(status, reader, &mut |r| {
        r.array(&mut |r| {
            r.value(&kept, MAX_KEPT_STRING)
                .map(|update| found.add(&update))
        })
    })?;
    Ok(found.chats())
}

/// The bot's `@username` from a `getMe` result.
pub fn bot_username(me: &Value) -> Result<String, String> {
    me["username"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "Telegram не повернув ім'я бота".to_string())
}

/// The `message_id` from a `sendMessage` result.
pub fn message_id(result: &Value) -> Result<i64, String> {
    result
        .as_i64()
        .or_else(|| result["message_id"].as_i64())
        .ok_or_else(|| "Telegram не повернув id повідомлення".to_string())
}

pub(super) fn kept(key: &str) -> bool {
    KEPT.contains(&key)
}

/// `{"ok":…,"description":…,"result":…}`, `result` read by `read_result`.
pub(super) fn read_with(
    status: u16,
    input: &mut dyn Read,
    read_result: &mut dyn FnMut(&mut Reader) -> Result<(), Bad>,
) -> Result<(), String> {
    let unclear = || format!("Telegram: незрозуміла відповідь (код {status})");
    let (mut ok, mut description, mut has_result) = (false, String::new(), false);
    let mut moved = None;
    let mut reader = Reader::new(input);
    reader
        .object(&mut |r, key| match key {
            "ok" => r
                .value(&kept, 0)
                .map(|value| ok = value == Value::Bool(true)),
            "description" => r.value(&kept, MAX_KEPT_STRING).map(|value| {
                description = value.as_str().unwrap_or_default().to_string();
            }),
            "parameters" => r
                .value(&kept, 0)
                .map(|value| moved = value["migrate_to_chat_id"].as_i64()),
            "result" => {
                has_result = true;
                read_result(r)
            }
            _ => r.skip(),
        })
        .and_then(|()| reader.end())
        .map_err(|_| unclear())?;
    if ok {
        return if has_result { Ok(()) } else { Err(unclear()) };
    }
    Err(match moved {
        Some(chat) => format!("{CHAT_MOVED} {chat}"),
        None => refusal(status, &description),
    })
}

/// A group made a supergroup has a new id; Telegram names it in the refusal.
pub(super) const CHAT_MOVED: &str = "Група стала супергрупою, її новий Chat ID:";

/// The new chat named by a refusal: the group the bot writes to became a
/// supergroup, and messages go there now.
pub fn moved_chat(error: &str) -> Option<i64> {
    error.strip_prefix(CHAT_MOVED)?.trim().parse().ok()
}

/// Begins a refusal of the message itself: sent again, it is refused again.
const MESSAGE_REFUSED: &str = "Telegram відхилив повідомлення:";

/// Telegram's descriptions of a message it will never take, whatever the chat.
const BAD_MESSAGE: [&str; 4] = [
    "message text is empty",
    "text must be non-empty",
    "message is too long",
    "can't parse entities",
];

/// Whether `error` refused the message itself, not the chat or the bot:
/// waiting will not get it through, and it holds up those after it.
pub fn message_refused(error: &str) -> bool {
    error.starts_with(MESSAGE_REFUSED)
}

/// What Telegram's refusal means for the owner.
pub(super) fn refusal(status: u16, description: &str) -> String {
    match status {
        400 if BAD_MESSAGE.iter().any(|bad| description.contains(bad)) => {
            format!("{MESSAGE_REFUSED} {description}")
        }
        401 | 404 => "Telegram не приймає токен бота".to_string(),
        400 if description.contains("message thread not found") => {
            "Гілку форуму не знайдено — можливо, її видалено. Оберіть чат заново".to_string()
        }
        400 if description.contains("chat not found") => {
            "Чат не знайдено — напишіть боту /start і перевірте Chat ID".to_string()
        }
        403 => "Бот не може писати в цей чат: його заблоковано або видалено з групи".to_string(),
        409 if description.contains("other getUpdates request") => BOT_BUSY.to_string(),
        409 => "У бота ввімкнено webhook — вимкніть його (deleteWebhook)".to_string(),
        _ => format!("Telegram: {description}"),
    }
}

/// Chats and topic names seen so far, the latest of each last.
#[derive(Default)]
pub(super) struct Found {
    /// (chat id, thread id, chat title, is a forum)
    chats: Vec<(i64, Option<i64>, String, bool)>,
    topics: Vec<((i64, i64), String)>,
}

impl Found {
    fn add(&mut self, update: &Value) {
        const SOURCES: [&str; 5] = [
            "message",
            "edited_message",
            "channel_post",
            "my_chat_member",
            "chat_member",
        ];
        self.add_topic_names(&update["message"]);
        let Some(source) = SOURCES
            .iter()
            .map(|key| &update[*key])
            .find(|source| source["chat"].is_object())
        else {
            return;
        };
        let chat = &source["chat"];
        let Some(id) = chat["id"].as_i64() else {
            return;
        };
        let thread_id = topic(source);
        self.chats
            .retain(|(known, thread, _, _)| (*known, *thread) != (id, thread_id));
        self.chats.push((
            id,
            thread_id,
            chat_title(chat),
            chat["is_forum"].as_bool() == Some(true),
        ));
    }

    /// Topic names from creation and renaming service messages, also as the
    /// message a topic message replies to.
    fn add_topic_names(&mut self, message: &Value) {
        let Some(chat_id) = message["chat"]["id"].as_i64() else {
            return;
        };
        for service in [&message["reply_to_message"], message] {
            let name = ["forum_topic_created", "forum_topic_edited"]
                .iter()
                .find_map(|kind| service[*kind]["name"].as_str());
            if let (Some(thread), Some(name)) = (service["message_thread_id"].as_i64(), name) {
                let key = (chat_id, thread);
                self.topics.retain(|(known, _)| *known != key);
                self.topics.push((key, name.to_string()));
            }
        }
    }

    fn chats(self) -> Vec<Chat> {
        let topics = self.topics;
        let title = |id: i64, thread: Option<i64>, chat: String, forum: bool| match (thread, forum)
        {
            (Some(thread), _) => {
                let name = topics
                    .iter()
                    .find(|(key, _)| *key == (id, thread))
                    .map(|(_, name)| name.clone());
                format!(
                    "{chat} › {}",
                    name.unwrap_or_else(|| format!("гілка {thread}"))
                )
            }
            (None, true) => format!("{chat} › General"),
            (None, false) => chat,
        };
        let chats = self.chats.into_iter().rev();
        chats
            .map(|(id, thread_id, chat, forum)| Chat {
                id,
                thread_id,
                title: title(id, thread_id, chat, forum),
            })
            .collect()
    }
}

/// The forum topic a message was written in. Reply chains in ordinary groups
/// also carry a thread id, so only topic messages count.
pub(super) fn topic(message: &Value) -> Option<i64> {
    if message["is_topic_message"].as_bool() != Some(true) {
        return None;
    }
    message["message_thread_id"].as_i64()
}

/// Group title, person's name, or `@username`.
pub(super) fn chat_title(chat: &Value) -> String {
    if let Some(title) = chat["title"].as_str() {
        return title.to_string();
    }
    let name = [&chat["first_name"], &chat["last_name"]]
        .iter()
        .filter_map(|part| part.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    match (name.is_empty(), chat["username"].as_str()) {
        (false, _) => name,
        (true, Some(username)) => format!("@{username}"),
        (true, None) => chat["id"].to_string(),
    }
}
