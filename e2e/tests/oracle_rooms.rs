//! Persistent Rooms (SPEC §27 P7.1): `ratchet room create/list/resume/close/
//! bind` own the Room lifecycle and its stable role seats, and `resume`
//! renders the canonical Room feed rebuilt from the ledger.

use ratchet_e2e::fake_openai::{FakeOpenAi, FakeResponse};
use ratchet_e2e::{Oracle, Slice};

const TEST_KEY: &str = "sk-oracle-test-key";

fn api_agent(name: &str, base_url: &str) -> String {
    format!(
        "  {name}:\n    backend: api\n    adapter: openai_compatible\n    model: oracle-model\n    base_url: {base_url}\n"
    )
}

/// Three API agents; `planner` and `implementer` seats bound.
fn seat_config() -> String {
    let base_url = "http://127.0.0.1:9/v1";
    format!(
        "agents:\n{}{}{}roles:\n  planner: pl\n  implementer: codex\n",
        api_agent("pl", base_url),
        api_agent("codex", base_url),
        api_agent("rev", base_url),
    )
}

fn room_id(o: &Oracle, name: &str) -> String {
    o.ledger()
        .rows("rooms")
        .into_iter()
        .find(|row| row["name"] == name)
        .and_then(|row| row["id"].as_str().map(str::to_owned))
        .unwrap_or_else(|| panic!("no room named {name}"))
}

fn active_room(o: &Oracle) -> serde_json::Value {
    o.ledger().rows("workspaces").remove(0)["active_room_id"].clone()
}

#[test]
fn room_lifecycle_and_seats() {
    let Some(mut o) = Oracle::start("room_lifecycle_and_seats", Slice::R6(1)) else {
        return;
    };
    let early = o.ratchet(&["room", "list"]);
    assert_eq!(early.exit_code, 1, "{early:?}");
    assert!(early.stdout.contains("not initialized"), "{early:?}");

    // The default configuration binds no roles.
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    let seatless = o.ratchet(&["room", "create", "Design"]);
    assert_eq!(seatless.exit_code, 1, "{seatless:?}");
    assert!(
        seatless.stdout.contains("no roles are configured"),
        "{seatless:?}"
    );

    o.write("ratchet.yaml", &seat_config());
    let created = o.ratchet(&["room", "create", "  Design  "]);
    assert_eq!(created.exit_code, 0, "{created:?}");
    assert!(
        created.stdout.contains("- Design [open current]"),
        "{created:?}"
    );
    assert!(
        created.stdout.contains("implementer -> codex"),
        "{created:?}"
    );
    let design = room_id(&o, "Design");

    for (name, expected) in [
        ("design", "already exists"),
        ("DESIGN", "already exists"),
        ("   ", "must not be empty"),
    ] {
        let refused = o.ratchet(&["room", "create", name]);
        assert_eq!(refused.exit_code, 1, "{refused:?}");
        assert!(refused.stdout.contains(expected), "{refused:?}");
    }

    assert_eq!(o.ratchet(&["room", "create", "Second"]).exit_code, 0);
    let second = room_id(&o, "Second");
    assert_eq!(active_room(&o), second.as_str());
    assert_eq!(o.ratchet(&["room", "list"]).exit_code, 0);
    assert_eq!(o.ratchet(&["status"]).exit_code, 0);

    // Seats: rebind, no-op rebind, a new seat, and refusals.
    let rebound = o.ratchet(&["room", "bind", "Design", "planner", "rev"]);
    assert_eq!(rebound.exit_code, 0, "{rebound:?}");
    assert!(rebound.stdout.contains("planner -> rev"), "{rebound:?}");
    assert_eq!(
        o.ratchet(&["room", "bind", &design, "planner", "rev"])
            .exit_code,
        0
    );
    let added = o.ratchet(&["room", "bind", &design[..8], "reviewer", "rev"]);
    assert_eq!(added.exit_code, 0, "{added:?}");
    assert!(added.stdout.contains("reviewer -> rev"), "{added:?}");
    for (args, expected) in [
        (
            ["room", "bind", "Design", "wizard", "rev"],
            "unknown role 'wizard'",
        ),
        (
            ["room", "bind", "Design", "reviewer", "ghost"],
            "unknown agent 'ghost'",
        ),
        (
            ["room", "bind", "Nowhere", "reviewer", "rev"],
            "does not exist",
        ),
        (
            ["room", "bind", "", "reviewer", "rev"],
            "is ambiguous - 2 rooms match",
        ),
    ] {
        let refused = o.ratchet(&args);
        assert_eq!(refused.exit_code, 1, "{refused:?}");
        assert!(refused.stdout.contains(expected), "{refused:?}");
    }

    // Resume selects the Room and renders its feed; resuming the open
    // current Room again records nothing.
    let resumed = o.ratchet(&["room", "resume", &design[..8]]);
    assert_eq!(resumed.exit_code, 0, "{resumed:?}");
    assert!(resumed.stdout.contains("[open current]"), "{resumed:?}");
    assert!(resumed.stdout.contains("Feed:"), "{resumed:?}");
    assert!(
        resumed
            .stdout
            .contains("room_seat_bound ratchet:rooms: seat planner rebound to rev"),
        "{resumed:?}"
    );
    assert_eq!(active_room(&o), design.as_str());
    let events = o.ledger().count("event_log");
    assert_eq!(o.ratchet(&["room", "resume", "design"]).exit_code, 0);
    assert_eq!(o.ledger().count("event_log"), events);

    // Close keeps history, clears the current Room, and is idempotent.
    let closed = o.ratchet(&["room", "close", "Design"]);
    assert_eq!(closed.exit_code, 0, "{closed:?}");
    assert!(closed.stdout.contains("[closed]"), "{closed:?}");
    assert!(active_room(&o).is_null());
    let events = o.ledger().count("event_log");
    assert_eq!(o.ratchet(&["room", "close", "Design"]).exit_code, 0);
    assert_eq!(o.ledger().count("event_log"), events);
    assert_eq!(o.ratchet(&["status"]).exit_code, 0);
    assert_eq!(o.ratchet(&["room", "list"]).exit_code, 0);

    // Seats of a closed Room can still be bound; resume reopens it.
    assert_eq!(
        o.ratchet(&["room", "bind", "Design", "reviewer", "codex"])
            .exit_code,
        0
    );
    let reopened = o.ratchet(&["room", "resume", "DESIGN"]);
    assert_eq!(reopened.exit_code, 0, "{reopened:?}");
    assert!(reopened.stdout.contains("room_resumed"), "{reopened:?}");

    // Closing a Room that is not current leaves the current Room alone.
    assert_eq!(o.ratchet(&["room", "close", &second]).exit_code, 0);
    assert_eq!(active_room(&o), design.as_str());
    assert_eq!(o.ratchet(&["room", "list"]).exit_code, 0);
    o.finish();
}

/// A discussion's Room feed interleaves its messages with protocol and
/// lifecycle events in event-sequence order.
#[test]
fn room_feed_of_a_discussion() {
    let Some(mut o) = Oracle::start("room_feed_of_a_discussion", Slice::R6(1)) else {
        return;
    };
    let server = FakeOpenAi::start(
        (1..=3)
            .map(|i| FakeResponse::completion(&format!("turn {i}: a short position."), 10, 5))
            .collect(),
    );
    o.placeholder(&server.port().to_string(), "<port>");
    o.set_env("OPENAI_API_KEY", TEST_KEY);
    let base_url = server.base_url();
    o.write(
        "ratchet.yaml",
        &format!(
            "agents:\n{}{}{}roles:\n  architect: arch\n  critic: crit\n  moderator: mod\n",
            api_agent("arch", &base_url),
            api_agent("crit", &base_url),
            api_agent("mod", &base_url),
        ),
    );
    o.write(
        "protocols/quick.yaml",
        "name: quick
version: \"2\"
participants:
  - role: architect
  - role: critic
  - role: moderator
stages:
  - id: opinions
    participants: [architect, critic]
    edges:
      - {sender: architect, recipient: critic, types: [opinion]}
    allowed_message_types: [note, opinion]
    budgets: {max_agent_turns: 2, max_blocking_messages: 0}
    expected_outputs:
      - {role: architect, type: opinion}
      - {role: critic, type: opinion}
  - id: wrap
    participants: [moderator]
    edges: []
    allowed_message_types: [note, synthesis]
    budgets: {max_agent_turns: 1, max_blocking_messages: 0}
    expected_outputs:
      - {role: moderator, type: synthesis}
    completion: {require_synthesis: true}
completion: {require_synthesis: true}
",
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    let discussed = o.ratchet(&[
        "discuss",
        "Cache or not?",
        "--protocol",
        "protocols/quick.yaml",
    ]);
    assert_eq!(discussed.exit_code, 0, "{discussed:?}");

    assert_eq!(o.ratchet(&["room", "list"]).exit_code, 0);
    let closed = o.ratchet(&["room", "close", "Cache or not?"]);
    assert_eq!(closed.exit_code, 0, "{closed:?}");
    let feed = o.ratchet(&["room", "resume", "cache or not?"]);
    assert_eq!(feed.exit_code, 0, "{feed:?}");
    for expected in [
        "room_created ratchet:rooms: room created",
        "opinion arch: turn 1: a short position.",
        "synthesis mod: turn 3: a short position.",
        "room_closed ratchet:rooms: room closed",
        "room_resumed ratchet:rooms: room resumed",
    ] {
        assert!(feed.stdout.contains(expected), "{expected}: {feed:?}");
    }
    o.attach("openai_requests", server.finish());
    o.finish();
}
