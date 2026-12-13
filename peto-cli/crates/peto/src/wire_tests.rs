//! Checks the generated types and the session fold against data recorded from a real engine with a scripted model.
//! Compiling is not enough: a union the generator misreads compiles and then rejects every real value.
use serde_json::Value;

use crate::{
    api,
    request::Request,
    session::{Content, Session, ToolState},
};

const RECORDED: &str = include_str!("../../../testdata/engine.ndjson");

fn recorded() -> impl Iterator<Item = (String, Value)> {
    RECORDED.lines().map(|line| {
        let mut row: Value = serde_json::from_str(line).unwrap();
        (row["method"].as_str().unwrap().to_string(), row["value"].take())
    })
}

#[test]
fn generated_types_read_recorded_data() {
    macro_rules! read {
        ($method:expr, $value:expr, $($name:literal => $type:ident),* $(,)?) => {
            match $method {
                $($name => serde_json::from_value::<api::$type>($value).map(drop),)*
                "$events" => Ok(()),
                other => panic!("no type listed for {other}"),
            }
        };
    }
    let mut count = 0;
    for (method, value) in recorded() {
        let shown: String = value.to_string().chars().take(200).collect();
        let read = read!(method.as_str(), value,
            "account/getBalance" => AccountGetBalanceResult,
            "account/getProfile" => AccountGetProfileResult,
            "account/getState" => AccountGetStateResult,
            "commands/list" => CommandsListResult,
            "fileReferences/list" => FileReferencesListResult,
            "permissionPresets/catalog" => PermissionPresetsCatalogResult,
            "session/control" => SessionControlResult,
            "session/create" => SessionCreateResult,
            "session/follow" => SessionFollowResult,
            "session/list" => SessionListResult,
            "session/modelCatalog" => SessionModelCatalogResult,
            "session/selectModel" => SessionSelectModelResult,
            "skills/list" => SkillsListResult,
        );
        if let Err(error) = read {
            panic!("{method}: {error}\n{shown}");
        }
        count += 1;
    }
    assert!(count > 200);
}

/// What a person reads, one line per entry.
fn outline(session: &Session) -> Vec<String> {
    let line = |content: &Content| match content {
        Content::User { text, .. } => format!("user: {text}"),
        Content::Say(text) => format!("peto: {}", text.chars().take(24).collect::<String>()),
        Content::Think(_) => "thinking".into(),
        Content::Tool(tool) => format!("{}: {:?}", tool.name, tool.state),
        Content::Notice { text, .. } => format!("notice: {text}"),
    };
    session.entries.iter().map(|entry| line(&entry.content)).collect()
}

#[test]
fn following_live_and_reopening_show_the_same_conversation() {
    let frames: Vec<Value> =
        recorded().filter(|(method, _)| method == "session/follow").map(|(_, value)| value).collect();
    let reopened_at = frames.iter().rposition(|frame| frame["type"] == "snapshot").unwrap();
    let mut live = Session::default();
    let mut streamed = false;
    for frame in &frames[..reopened_at] {
        live.follow(frame.clone()).unwrap();
        streamed |= live.live.as_ref().is_some_and(|live| !live.text.is_empty());
    }
    assert!(streamed, "text arrives before its durable message");
    assert!(!live.running && live.live.is_none());

    let shown = outline(&live);
    assert_eq!(shown[0], "user: Test checksum đang đỏ, sửa giúp mình");
    assert!(shown.contains(&format!("edit: {:?}", ToolState::Done)));
    assert!(shown.contains(&format!("pwsh: {:?}", ToolState::Failed)), "the refused command");

    let mut reopened = Session::default();
    reopened.follow(frames[reopened_at].clone()).unwrap();
    assert_eq!(outline(&reopened), shown);
    assert_eq!((reopened.provider.as_str(), reopened.model.as_str()), ("peto", "luna"));
    assert!(reopened.context.is_some());
}

#[test]
fn recorded_requests_are_understood() {
    let parsed: Vec<bool> = recorded()
        .filter(|(method, value)| method == "$events" && value["type"] == "waterfall")
        .map(|(_, value)| {
            Request::parse(value["event"].as_str().unwrap(), value["eventId"].as_str().unwrap(), &value["request"])
                .is_some()
        })
        .collect();
    assert_eq!(parsed, [true, true], "one approval and one question");
}
