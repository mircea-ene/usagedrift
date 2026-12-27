//! One log line to one `Entry`.

use std::collections::BTreeSet;
use std::path::PathBuf;

use jiff::Timestamp;
use serde::Deserialize;
use serde_json::Value;

use crate::model::{ConversationId, Problem, Setup};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Response {
    pub message_id: String,
    pub id: ConversationId,
    pub time: Timestamp,
    pub cwd: PathBuf,
    pub setup: Setup,
    pub writes: u64,
    pub hour_writes: u64,
    pub reads: u64,
    pub output: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Prompt {
    pub entry_id: String,
    pub session: String,
    pub time: Timestamp,
}

/// A response that could not be read, with what is still known about it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BadResponse {
    pub id: Option<ConversationId>,
    pub message_id: Option<String>,
    pub time: Option<Timestamp>,
    pub version: Option<String>,
    pub field: String,
    pub problem: Problem,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Entry {
    Response(Response),
    Prompt(Prompt),
    Bad(BadResponse),
    Other,
    Plugins {
        session: String,
        time: Timestamp,
        names: Vec<String>,
    },
}

pub fn parse(line: &[u8]) -> Entry {
    // Most lines are of no interest, and this is far cheaper than parsing them.
    if !may_matter(line) {
        return Entry::Other;
    }
    let parsed = serde_json::from_slice::<Line>(line)
        .or_else(|_| serde_json::from_slice(&without_lone_surrogates(line)));
    let Ok(line) = parsed else {
        return broken(line);
    };
    match text(&line.r#type) {
        Some("assistant") => response(&line),
        Some("user") => prompt(&line).unwrap_or(Entry::Other),
        Some("attachment") => plugins(&line).unwrap_or(Entry::Other),
        _ => Entry::Other,
    }
}

/// The fields of a log line that are of interest. They are untyped, so that a
/// wrong type can be reported by name instead of failing the whole line.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Line {
    r#type: Option<Value>,
    session_id: Option<Value>,
    agent_id: Option<Value>,
    timestamp: Option<Value>,
    cwd: Option<Value>,
    version: Option<Value>,
    effort: Option<Value>,
    entrypoint: Option<Value>,
    uuid: Option<Value>,
    is_meta: Option<Value>,
    is_compact_summary: Option<Value>,
    is_sidechain: Option<Value>,
    is_api_error_message: Option<Value>,
    origin: Option<Value>,
    message: Option<Value>,
    attachment: Option<Value>,
}

fn may_matter(line: &[u8]) -> bool {
    const WANTED: [&[u8]; 3] = [br#""assistant""#, br#""user""#, br#""skill_listing""#];
    line.iter()
        .enumerate()
        .filter(|&(_, &byte)| byte == b'"')
        .any(|(start, _)| {
            WANTED
                .iter()
                .any(|wanted| line[start..].starts_with(wanted))
        })
}

/// Replaces escapes of half a UTF-16 pair with U+FFFD. JavaScript writes them
/// when it cuts a text inside an emoji, but `serde_json` rejects them.
fn without_lone_surrogates(line: &[u8]) -> Vec<u8> {
    let mut fixed = Vec::with_capacity(line.len());
    let mut rest = line;
    while let Some(&byte) = rest.first() {
        let length = match (
            surrogate(rest),
            surrogate(rest.get(6..).unwrap_or_default()),
        ) {
            (Some(0xD800..=0xDBFF), Some(0xDC00..=0xDFFF)) => 12,
            (Some(_), _) => {
                fixed.extend_from_slice(br"\ufffd");
                rest = &rest[6..];
                continue;
            }
            // Keeps `\\` together, so that its second half starts no escape.
            _ if byte == b'\\' => rest.len().min(2),
            _ => 1,
        };
        fixed.extend_from_slice(&rest[..length]);
        rest = &rest[length..];
    }
    fixed
}

/// The code of a surrogate escape such as `\ud83d` at the start of `text`.
fn surrogate(text: &[u8]) -> Option<u32> {
    let digits = std::str::from_utf8(text.strip_prefix(br"\u")?.get(..4)?).ok()?;
    let code = u32::from_str_radix(digits, 16).ok()?;
    (0xD800..=0xDFFF).contains(&code).then_some(code)
}

/// A line that is not valid JSON, for example because it is cut off.
fn broken(line: &[u8]) -> Entry {
    const ASSISTANT: &[u8] = br#""type":"assistant""#;
    if !line.windows(ASSISTANT.len()).any(|part| part == ASSISTANT) {
        return Entry::Other;
    }
    Entry::Bad(BadResponse {
        id: None,
        message_id: None,
        time: None,
        version: None,
        field: "line".into(),
        problem: Problem::InvalidJson,
    })
}

fn response(line: &Line) -> Entry {
    let message = line.message.as_ref();
    let model = message.and_then(|message| message.get("model"));
    let is_synthetic = model.and_then(Value::as_str) == Some("<synthetic>");
    if is_synthetic || is_true(&line.is_api_error_message) {
        return Entry::Other;
    }
    match read_response(line) {
        Ok(response) => Entry::Response(response),
        Err(unusable) => Entry::Bad(BadResponse {
            id: conversation(line).ok(),
            message_id: message
                .and_then(|message| message.get("id")?.as_str())
                .map(String::from),
            time: time(line),
            version: text(&line.version).map(String::from),
            field: unusable.field.into(),
            problem: unusable.problem,
        }),
    }
}

/// A field that a response needs but that cannot be used.
struct Unusable {
    field: &'static str,
    problem: Problem,
}

/// Fails with the first field that cannot be used.
fn read_response(line: &Line) -> Result<Response, Unusable> {
    let id = conversation(line)?;
    let time = required("timestamp", &line.timestamp, as_time)?;
    let cwd = required("cwd", &line.cwd, as_text)?;
    let version = required("version", &line.version, as_text)?;
    let message = line.message.as_ref().unwrap_or(&Value::Null);
    let model = required("model", &message["model"], as_text)?;
    let message_id = required("id", &message["id"], as_text)?;
    let usage = &message["usage"];
    let writes = required(
        "usage.cache_creation_input_tokens",
        &usage["cache_creation_input_tokens"],
        as_tokens,
    )?;
    let reads = required(
        "usage.cache_read_input_tokens",
        &usage["cache_read_input_tokens"],
        as_tokens,
    )?;
    let output = required("usage.output_tokens", &usage["output_tokens"], as_tokens)?;
    let hour_writes = required(
        "usage.cache_creation.ephemeral_1h_input_tokens",
        &usage["cache_creation"]["ephemeral_1h_input_tokens"],
        as_tokens,
    )?;
    Ok(Response {
        message_id: message_id.into(),
        id,
        time,
        cwd: cwd.into(),
        setup: Setup {
            version: version.into(),
            model: model.into(),
            effort: text(&line.effort).map(String::from),
            entry_point: text(&line.entrypoint).map(String::from),
        },
        writes,
        hour_writes,
        reads,
        output,
    })
}

/// The value of a field, read by `read` unless it is not there or `null`.
fn required<'a, T>(
    field: &'static str,
    value: impl Into<Option<&'a Value>>,
    read: impl FnOnce(&'a Value) -> Result<T, Problem>,
) -> Result<T, Unusable> {
    match value.into() {
        None | Some(Value::Null) => Err(Problem::Missing),
        Some(value) => read(value),
    }
    .map_err(|problem| Unusable { field, problem })
}

fn as_text(value: &Value) -> Result<&str, Problem> {
    value.as_str().ok_or(Problem::WrongType)
}

fn as_time(value: &Value) -> Result<Timestamp, Problem> {
    as_text(value)?.parse().map_err(|_| Problem::WrongType)
}

/// Fails also for a count that no response can have. Sums of larger ones could
/// overflow, or not fit into the store.
fn as_tokens(value: &Value) -> Result<u64, Problem> {
    // `as_u64` knows no number above `u64::MAX`, but `as_f64` does.
    if value.as_f64().is_some_and(|count| count > u32::MAX.into()) {
        return Err(Problem::TooLarge);
    }
    value.as_u64().ok_or(Problem::WrongType)
}

fn prompt(line: &Line) -> Option<Entry> {
    let origin = line.origin.as_ref().map(|origin| origin["kind"].as_str());
    let from_person = match origin {
        // Messages from other sessions are marked as meta, but count.
        Some(Some("peer")) => true,
        None | Some(Some("human")) => !is_true(&line.is_meta),
        Some(_) => false,
    };
    if !from_person
        || line.agent_id.is_some()
        || is_true(&line.is_compact_summary)
        || is_true(&line.is_sidechain)
    {
        return None;
    }
    let is_tool_result = match &line.message.as_ref()?["content"] {
        Value::String(_) => false,
        Value::Array(blocks) => blocks.iter().any(|block| block["type"] == "tool_result"),
        _ => return None,
    };
    if is_tool_result {
        return None;
    }
    Some(Entry::Prompt(Prompt {
        entry_id: text(&line.uuid)?.into(),
        session: text(&line.session_id)?.into(),
        time: time(line)?,
    }))
}

fn plugins(line: &Line) -> Option<Entry> {
    let attachment = line.attachment.as_ref()?;
    if attachment["type"] != "skill_listing" {
        return None;
    }
    let servers = attachment["listedServers"].as_array();
    // A skill is `plugin:skill`. The same form is used for the skills of a
    // server and of a folder such as `apps/web`, which are not plugins.
    let names: BTreeSet<&str> = attachment["names"]
        .as_array()?
        .iter()
        .filter_map(|name| Some(name.as_str()?.split_once(':')?.0))
        .filter(|prefix| !prefix.contains('/'))
        .filter(|prefix| !servers.is_some_and(|servers| servers.iter().any(|s| s == prefix)))
        .collect();
    Some(Entry::Plugins {
        session: text(&line.session_id)?.into(),
        time: time(line)?,
        names: names.into_iter().map(String::from).collect(),
    })
}

/// Fails with the field that hides which conversation it is.
fn conversation(line: &Line) -> Result<ConversationId, Unusable> {
    let session = required("sessionId", &line.session_id, as_text)?;
    let agent = match &line.agent_id {
        None => None,
        Some(agent) => Some(required("agentId", agent, as_text)?),
    };
    Ok(ConversationId {
        session: session.into(),
        agent: agent.map(String::from),
    })
}

fn time(line: &Line) -> Option<Timestamp> {
    as_time(line.timestamp.as_ref()?).ok()
}

fn text(value: &Option<Value>) -> Option<&str> {
    value.as_ref()?.as_str()
}

fn is_true(value: &Option<Value>) -> bool {
    value.as_ref() == Some(&Value::Bool(true))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn parse_json(line: &Value) -> Entry {
        parse(line.to_string().as_bytes())
    }

    fn assistant() -> Value {
        json!({
            "type": "assistant",
            "sessionId": "s1",
            "timestamp": "2026-03-04T05:06:07.890Z",
            "cwd": "/work/demo",
            "version": "2.0.1",
            "effort": "high",
            "entrypoint": "cli",
            "message": {
                "id": "msg_1",
                "model": "model-x",
                "content": [{"type": "text", "text": "made up"}],
                "usage": {
                    "cache_creation_input_tokens": 10,
                    "cache_read_input_tokens": 20,
                    "output_tokens": 30,
                    "cache_creation": {"ephemeral_1h_input_tokens": 4}
                }
            }
        })
    }

    fn user() -> Value {
        json!({
            "type": "user",
            "uuid": "u1",
            "sessionId": "s1",
            "timestamp": "2026-03-04T05:06:07.890Z",
            "message": {"content": "made up"}
        })
    }

    fn time() -> Timestamp {
        "2026-03-04T05:06:07.890Z".parse().unwrap()
    }

    fn main_id() -> ConversationId {
        ConversationId {
            session: "s1".into(),
            agent: None,
        }
    }

    fn bad(line: &Value) -> BadResponse {
        match parse_json(line) {
            Entry::Bad(bad) => bad,
            other => panic!("expected Bad, got {other:?}"),
        }
    }

    #[test]
    fn main_response_gives_every_field() {
        let expected = Response {
            message_id: "msg_1".into(),
            id: main_id(),
            time: time(),
            cwd: PathBuf::from("/work/demo"),
            setup: Setup {
                version: "2.0.1".into(),
                model: "model-x".into(),
                effort: Some("high".into()),
                entry_point: Some("cli".into()),
            },
            writes: 10,
            hour_writes: 4,
            reads: 20,
            output: 30,
        };
        assert_eq!(parse_json(&assistant()), Entry::Response(expected));
    }

    #[test]
    fn response_with_an_agent_belongs_to_the_subagent() {
        let mut line = assistant();
        line["agentId"] = json!("a1");
        let Entry::Response(response) = parse_json(&line) else {
            panic!("expected Response");
        };
        assert_eq!(response.id.agent.as_deref(), Some("a1"));
    }

    #[test]
    fn missing_effort_and_entry_point_are_unknown() {
        let mut line = assistant();
        line.as_object_mut().unwrap().remove("effort");
        line.as_object_mut().unwrap().remove("entrypoint");
        let Entry::Response(response) = parse_json(&line) else {
            panic!("expected Response");
        };
        assert_eq!(response.setup.effort, None);
        assert_eq!(response.setup.entry_point, None);
    }

    #[test]
    fn synthetic_and_api_error_messages_are_left_out() {
        let mut synthetic = assistant();
        synthetic["message"]["model"] = json!("<synthetic>");
        synthetic["message"]["usage"] = json!(null);
        assert_eq!(parse_json(&synthetic), Entry::Other);

        let mut error = assistant();
        error["isApiErrorMessage"] = json!(true);
        assert_eq!(parse_json(&error), Entry::Other);
    }

    #[test]
    fn required_field_that_cannot_be_used_is_named_with_its_problem() {
        let fields = [
            ("/sessionId", "sessionId"),
            ("/timestamp", "timestamp"),
            ("/cwd", "cwd"),
            ("/version", "version"),
            ("/message/model", "model"),
            ("/message/id", "id"),
            (
                "/message/usage/cache_creation_input_tokens",
                "usage.cache_creation_input_tokens",
            ),
            (
                "/message/usage/cache_read_input_tokens",
                "usage.cache_read_input_tokens",
            ),
            ("/message/usage/output_tokens", "usage.output_tokens"),
            (
                "/message/usage/cache_creation/ephemeral_1h_input_tokens",
                "usage.cache_creation.ephemeral_1h_input_tokens",
            ),
        ];
        for (pointer, field) in fields {
            let (parent, key) = pointer.rsplit_once('/').unwrap();

            let mut missing = assistant();
            let object = missing.pointer_mut(parent).unwrap();
            object.as_object_mut().unwrap().remove(key);

            let mut wrong = assistant();
            *wrong.pointer_mut(pointer).unwrap() = json!([1]);

            let mut null = assistant();
            *null.pointer_mut(pointer).unwrap() = json!(null);

            for (line, problem) in [
                (missing, Problem::Missing),
                (null, Problem::Missing),
                (wrong, Problem::WrongType),
            ] {
                let bad = bad(&line);
                assert_eq!((bad.field.as_str(), bad.problem), (field, problem));
                assert_eq!(bad.id, (field != "sessionId").then(main_id), "{field}");
                let message_id = (field != "id").then(|| "msg_1".to_string());
                assert_eq!(bad.message_id, message_id, "{field}");
                let version = (field != "version").then(|| "2.0.1".to_string());
                assert_eq!(bad.version, version, "{field}");
                let time = (field != "timestamp").then(time);
                assert_eq!(bad.time, time, "{field}");
            }
        }
    }

    #[test]
    fn a_token_count_above_the_limit_is_unreadable() {
        for (pointer, field) in [
            (
                "/message/usage/cache_creation_input_tokens",
                "usage.cache_creation_input_tokens",
            ),
            (
                "/message/usage/cache_read_input_tokens",
                "usage.cache_read_input_tokens",
            ),
            ("/message/usage/output_tokens", "usage.output_tokens"),
            (
                "/message/usage/cache_creation/ephemeral_1h_input_tokens",
                "usage.cache_creation.ephemeral_1h_input_tokens",
            ),
        ] {
            let with = |count: Value| {
                let mut line = assistant();
                *line.pointer_mut(pointer).unwrap() = count;
                line
            };
            let largest = with(json!(4_294_967_295_u64));
            assert!(matches!(parse_json(&largest), Entry::Response(_)));
            for (count, problem) in [
                (json!(4_294_967_296_u64), Problem::TooLarge),
                (json!(u64::MAX), Problem::TooLarge),
                (json!(1e20), Problem::TooLarge),
                (json!("10"), Problem::WrongType),
                (json!(-1), Problem::WrongType),
                (json!(-1e20), Problem::WrongType),
                (json!(1.5), Problem::WrongType),
            ] {
                let bad = bad(&with(count.clone()));
                assert_eq!(
                    (bad.field.as_str(), bad.problem),
                    (field, problem),
                    "{count}"
                );
            }
        }
    }

    #[test]
    fn text_or_time_that_cannot_be_used_has_the_wrong_type() {
        for (pointer, value) in [
            ("/sessionId", json!(7)),
            ("/cwd", json!(7)),
            ("/version", json!(2.1)),
            ("/message/model", json!(7)),
            ("/message/id", json!(7)),
            ("/timestamp", json!("yesterday")),
            // Above the limit for tokens, but not a number of tokens.
            ("/timestamp", json!(1_772_600_767_890_u64)),
        ] {
            let mut line = assistant();
            *line.pointer_mut(pointer).unwrap() = value;
            assert_eq!(bad(&line).problem, Problem::WrongType, "{pointer}");
        }
    }

    #[test]
    fn fields_without_their_parent_are_missing() {
        for (parent, field) in [
            ("/message", "model"),
            ("/message/usage", "usage.cache_creation_input_tokens"),
            (
                "/message/usage/cache_creation",
                "usage.cache_creation.ephemeral_1h_input_tokens",
            ),
        ] {
            let mut line = assistant();
            *line.pointer_mut(parent).unwrap() = json!(null);
            let bad = bad(&line);
            assert_eq!((bad.field.as_str(), bad.problem), (field, Problem::Missing));
        }
    }

    #[test]
    fn unreadable_agent_leaves_the_conversation_unknown() {
        let mut line = assistant();
        line["agentId"] = json!(7);
        let bad = bad(&line);
        assert_eq!(
            (bad.field.as_str(), bad.problem),
            ("agentId", Problem::WrongType)
        );
        assert_eq!(bad.id, None);
    }

    #[test]
    fn user_text_is_a_prompt() {
        let expected = Entry::Prompt(Prompt {
            entry_id: "u1".into(),
            session: "s1".into(),
            time: time(),
        });
        assert_eq!(parse_json(&user()), expected);

        let mut human = user();
        human["origin"] = json!({"kind": "human"});
        assert_eq!(parse_json(&human), expected);

        let mut peer = user();
        peer["origin"] = json!({"kind": "peer"});
        peer["isMeta"] = json!(true);
        assert_eq!(parse_json(&peer), expected);

        let mut blocks = user();
        blocks["message"]["content"] = json!([{"type": "text", "text": "made up"}]);
        assert_eq!(parse_json(&blocks), expected);
    }

    #[test]
    fn other_user_entries_are_not_prompts() {
        let changes = [
            (
                "message",
                json!({"content": [{"type": "tool_result", "content": "ok"}]}),
            ),
            ("isMeta", json!(true)),
            ("isCompactSummary", json!(true)),
            ("isSidechain", json!(true)),
            ("origin", json!({"kind": "task-notification"})),
            ("agentId", json!("a1")),
        ];
        for (key, value) in changes {
            let mut line = user();
            line[key] = value;
            assert_eq!(parse_json(&line), Entry::Other, "{key}");
        }
    }

    #[test]
    fn skill_listing_gives_plugin_names() {
        let line = json!({
            "type": "attachment",
            "sessionId": "s1",
            "timestamp": "2026-03-04T05:06:07.890Z",
            "attachment": {
                "type": "skill_listing",
                "names": ["a:x", "a:y", "plain", "apps/web:z", "srv:q"],
                "listedServers": ["srv"]
            }
        });
        let expected = Entry::Plugins {
            session: "s1".into(),
            time: time(),
            names: vec!["a".into()],
        };
        assert_eq!(parse_json(&line), expected);
    }

    #[test]
    fn broken_assistant_line_is_unreadable() {
        let expected = Entry::Bad(BadResponse {
            id: None,
            message_id: None,
            time: None,
            version: None,
            field: "line".into(),
            problem: Problem::InvalidJson,
        });
        assert_eq!(parse(br#"{"type":"assistant","message":{"#), expected);
    }

    /// The line with `escapes` at the end of a string that reads `made up`.
    fn with_escapes(line: &Value, escapes: &str) -> Vec<u8> {
        let text = format!("made up{escapes}");
        line.to_string().replace("made up", &text).into_bytes()
    }

    #[test]
    fn lone_surrogates_do_not_hide_a_line() {
        for escapes in [
            r"\ud83d",
            r"\udc00",
            r"\ud83d\ud83d\ude00",
            r"\ud83d\n",
            r"\\\ud83d",
        ] {
            let response = parse(&with_escapes(&assistant(), escapes));
            assert_eq!(response, parse_json(&assistant()), "{escapes}");
            let prompt = parse(&with_escapes(&user(), escapes));
            assert_eq!(prompt, parse_json(&user()), "{escapes}");
        }
    }

    #[test]
    fn only_lone_surrogate_escapes_are_replaced() {
        let line = br"\ud83d\ude00 \\ud83d \u00e9 \ud83d \udc00 \u12";
        let expected = br"\ud83d\ude00 \\ud83d \u00e9 \ufffd \ufffd \u12";
        assert_eq!(without_lone_surrogates(line), expected);
    }

    #[test]
    fn broken_line_with_a_lone_surrogate_is_unreadable() {
        let line = br#"{"type":"assistant","message":{"content":"cut \ud83d"#;
        let Entry::Bad(bad) = parse(line) else {
            panic!("expected Bad");
        };
        assert_eq!(
            (bad.field.as_str(), bad.problem),
            ("line", Problem::InvalidJson)
        );
    }

    #[test]
    fn other_lines_are_ignored() {
        for line in [
            &br#"{"type":"user","message":{"#[..],
            br#"{"type":"summary","summary":"made up"}"#,
            br#"{"type":"system","subtype":"user"}"#,
            b"not json",
            b"",
        ] {
            assert_eq!(parse(line), Entry::Other);
        }
    }
}
