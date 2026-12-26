//! Checks that the interactions the fake Discord builds are ones the real
//! client library accepts, so the other tests fail for the right reason.

#[allow(dead_code)]
mod common;

use common::fake_discord::*;
use serde_json::json;
use serenity::model::application::Interaction;

fn parses(name: &str, interaction: serde_json::Value) {
    if let Err(err) = serde_json::from_value::<Interaction>(interaction.clone()) {
        panic!("{name} is not an interaction the client understands: {err}\n{interaction}");
    }
}

#[test]
fn the_fake_interactions_are_valid() {
    parses("command", command(1, "watch", subcommand("add", json!([]))));
    parses(
        "command with a string option",
        command(
            2,
            "config",
            subcommand(
                "message",
                json!([{ "name": "message", "type": 3, "value": "hello" }]),
            ),
        ),
    );
    parses(
        "command with a channel",
        command_with_resolved(
            2,
            "config",
            subcommand(
                "channel",
                json!([{ "name": "channel", "type": 7, "value": CHANNEL_ID.to_string() }]),
            ),
            json!({ "channels": { CHANNEL_ID.to_string(): resolved_channel() } }),
        ),
    );
    parses(
        "command with a role",
        command_with_resolved(
            2,
            "config",
            subcommand(
                "role",
                json!([{ "name": "role", "type": 8, "value": ROLE_ID.to_string() }]),
            ),
            json!({ "roles": { ROLE_ID.to_string(): resolved_role() } }),
        ),
    );
    parses("select", select(3, "watch:make:0", "pick:toyota"));
    parses("press", press(4, "watch:create:toyota:supra"));
}
