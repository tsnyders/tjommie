//! An agent's question with answers to tap: whether it is answered, and with what. Nothing is stored about it, so the
//! messages alone say: the answer is the first later message from you in the same conversation, which in a room must
//! also mention the agent that asked.
//!
//! Mentions are read with the agents' names as they are now, so a rename would open an old question in a room again. An
//! agent can only ask when none of its questions is open there, so its next question says the one before was answered.

use protocol::mentions::{find_mentions, mention_ranges};
use protocol::model::{Bot, Message, MessageData, Question, TextData, message_data};

/// Where a question stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Open,
    /// One of its options, by its place.
    Option(usize),
    OwnWords,
}

/// The question `message` asks, if it is one.
pub fn question_of(message: &Message) -> Option<Question> {
    if message.author == "you" || message.data.is_none() {
        return None;
    }
    match message_data(message) {
        Ok(MessageData::Text(Some(TextData::Question(data)))) => Some(data.question),
        _ => None,
    }
}

/// How `question`, asked in `asked`, was answered in `messages`. `bots`: every agent, as mentions are read against all
/// their names, when it was asked in a room; none in a direct chat.
pub fn answer(
    messages: &[Message],
    asked: &Message,
    question: &Question,
    bots: Option<&[Bot]>,
) -> Answer {
    let names: Option<Vec<(&str, &str)>> = bots.map(|bots| {
        bots.iter()
            .map(|bot| (bot.id.as_str(), bot.name.as_str()))
            .collect()
    });
    let later = || {
        messages
            .iter()
            .skip_while(|message| message.id != asked.id)
            .skip(1)
    };
    let asks_again =
        |message: &Message| message.author == asked.author && question_of(message).is_some();
    // An answer to the agent's next question is that one's, never this one's.
    let reply = later()
        .take_while(|message| !asks_again(message))
        .filter(|message| message.author == "you")
        .find(|message| {
            names
                .as_ref()
                .is_none_or(|bots| find_mentions(&message.body, bots, bots).contains(&asked.author))
        });
    let Some(reply) = reply else {
        return if bots.is_some() && later().any(asks_again) {
            Answer::OwnWords
        } else {
            Answer::Open
        };
    };
    let said = match &names {
        Some(bots) => after_mention(&reply.body, bots),
        None => reply.body.trim(),
    };
    question
        .options
        .iter()
        .position(|option| option.trim() == said)
        .map_or(Answer::OwnWords, Answer::Option)
}

/// The question a direct chat is waiting on: the last one, while you haven't written since.
pub fn open_in_chat(messages: &[Message]) -> Option<&Message> {
    messages
        .iter()
        .rev()
        .take_while(|message| message.author != "you")
        .find(|message| question_of(message).is_some())
}

/// `text` without the mention it starts with, and the comma the card puts after it. The mention is counted in
/// characters: its range is in the lowercased text, where a character can be longer.
fn after_mention<'a>(text: &'a str, bots: &[(&str, &str)]) -> &'a str {
    let text = text.trim();
    let names: Vec<&str> = bots.iter().map(|(_, name)| *name).collect();
    let Some(first) = mention_ranges(text, &names)
        .into_iter()
        .next()
        .filter(|range| range.start == 0)
    else {
        return text;
    };
    let name = first.name.as_deref().unwrap_or("everyone").chars().count();
    let mut rest = text.chars();
    // The @ and the name.
    rest.nth(name);
    let rest = rest.as_str().trim_start();
    rest.strip_prefix(',').unwrap_or(rest).trim()
}

#[cfg(test)]
mod tests {
    use protocol::model::{BotState, MessageKind, MessageStatus};
    use serde_json::json;

    use super::*;
    use crate::ui::testing::bot;

    fn said(id: &str, author: &str, body: &str) -> Message {
        Message {
            id: id.into(),
            conversation_id: "c1".into(),
            author: author.into(),
            kind: MessageKind::Text,
            body: body.into(),
            data: None,
            status: MessageStatus::Done,
            created_at: "2026-11-15T08:00:00.000Z".into(),
        }
    }

    fn asks(id: &str, author: &str) -> Message {
        let mut message = said(
            id,
            author,
            "How long?\n\nA. 1 day\nB. 2 days\nC. A week\nD. No limit",
        );
        message.data = json!({ "question": {
            "text": "How long?", "options": ["1 day", "2 days", "A week", "No limit"]
        }})
        .as_object()
        .cloned();
        message
    }

    fn in_chat(messages: &[Message], id: &str) -> Answer {
        let asked = messages.iter().find(|message| message.id == id).unwrap();
        answer(messages, asked, &question_of(asked).unwrap(), None)
    }

    /// In a room, with agents whose names start alike.
    fn in_room(messages: &[Message], id: &str) -> Answer {
        let bots = [
            bot("b1", "Sales", BotState::Idle),
            bot("b2", "Bot", BotState::Idle),
            bot("b3", "Bot 2", BotState::Idle),
        ];
        let asked = messages.iter().find(|message| message.id == id).unwrap();
        let question = question_of(asked).unwrap();
        answer(messages, asked, &question, Some(&bots))
    }

    #[test]
    fn a_question_is_open_until_you_write() {
        let mut messages = vec![asks("q", "b1"), said("m1", "b1", "Take your time.")];
        assert_eq!(in_chat(&messages, "q"), Answer::Open);
        assert_eq!(open_in_chat(&messages).unwrap().id, "q");
        messages.push(said("m2", "you", "A week"));
        assert_eq!(in_chat(&messages, "q"), Answer::Option(2));
        assert!(open_in_chat(&messages).is_none());
        messages.push(said("m3", "you", "1 day"));
        assert_eq!(in_chat(&messages, "q"), Answer::Option(2), "the first one");
    }

    #[test]
    fn your_own_words_are_not_an_option_even_when_they_start_like_one() {
        for own in ["3 days", "3", "C", "a week", "A week or so"] {
            let messages = [asks("q", "b1"), said("m1", "you", own)];
            assert_eq!(in_chat(&messages, "q"), Answer::OwnWords, "{own}");
        }
    }

    #[test]
    fn an_answer_older_than_the_question_is_not_its_answer() {
        let messages = [said("m1", "you", "A week"), asks("q", "b1")];
        assert_eq!(in_chat(&messages, "q"), Answer::Open);
        assert_eq!(open_in_chat(&messages).unwrap().id, "q");
    }

    #[test]
    fn in_a_room_only_a_message_to_the_agent_that_asked_answers_it() {
        let mut messages = vec![asks("q1", "b1"), asks("q2", "b2")];
        messages.push(said("m1", "you", "A week"));
        assert_eq!(in_room(&messages, "q1"), Answer::Open, "to nobody");
        messages.push(said("m2", "you", "@sales A week"));
        assert_eq!(in_room(&messages, "q1"), Answer::Option(2));
        assert_eq!(in_room(&messages, "q2"), Answer::Open, "to the other agent");
        messages.push(said("m3", "you", "@Bot 2 No limit"));
        assert_eq!(in_room(&messages, "q2"), Answer::Open, "to Bot 2, not Bot");
        messages.push(said("m4", "you", "@Bot 2 days"));
        assert_eq!(in_room(&messages, "q2"), Answer::Open, "read as Bot 2 too");
        messages.push(said("m5", "you", "What do you think, @Bot?"));
        assert_eq!(in_room(&messages, "q2"), Answer::OwnWords);
    }

    #[test]
    fn a_comma_keeps_an_option_apart_from_the_name() {
        let mut messages = vec![asks("q2", "b2"), asks("q3", "b3")];
        messages.push(said("m1", "you", "@Bot, 2 days"));
        assert_eq!(in_room(&messages, "q2"), Answer::Option(1));
        assert_eq!(in_room(&messages, "q3"), Answer::Open, "not to Bot 2");
        messages.push(said("m2", "you", "@Bot 2 , A week"));
        assert_eq!(in_room(&messages, "q3"), Answer::Option(2));
    }

    #[test]
    fn after_a_rename_the_agents_next_question_shows_the_older_one_was_answered() {
        // Answered while Sales was still "Leads".
        let mut messages = vec![
            asks("q1", "b1"),
            said("m1", "you", "@Leads A week"),
            asks("q2", "b1"),
        ];
        assert_eq!(in_room(&messages, "q1"), Answer::OwnWords);
        assert_eq!(in_room(&messages, "q2"), Answer::Open);
        messages.push(said("m2", "you", "@Sales 1 day"));
        assert_eq!(
            in_room(&messages, "q1"),
            Answer::OwnWords,
            "not the newer one's answer"
        );
        assert_eq!(in_room(&messages, "q2"), Answer::Option(0));
    }

    #[test]
    fn everyone_answers_every_open_question() {
        let messages = [
            asks("q1", "b1"),
            asks("q2", "b2"),
            said("m1", "you", "@everyone 1 day"),
        ];
        assert_eq!(in_room(&messages, "q1"), Answer::Option(0));
        assert_eq!(in_room(&messages, "q2"), Answer::Option(0));
    }
}
