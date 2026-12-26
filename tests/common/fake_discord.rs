//! A fake Discord for tests: a REST API that records what the bot sends, and
//! a gateway that speaks the few messages the bot needs to come online.
//!
//! It is deliberately small. The tests look at the recorded requests to
//! check what the bot did.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, mpsc};
use tokio_tungstenite::tungstenite::Message;
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

/// How long tests wait for the bot to do something.
pub const WAIT: Duration = Duration::from_secs(10);

/// Numbers Discord gives things in the fake.
pub const APP_ID: u64 = 1_000_000_000_000_000_001;
pub const GUILD_ID: u64 = 1_000_000_000_000_000_002;
pub const CHANNEL_ID: u64 = 1_000_000_000_000_000_003;
pub const OWNER_ID: u64 = 1_000_000_000_000_000_004;
pub const ROLE_ID: u64 = 1_000_000_000_000_000_005;

/// The fake.
pub struct FakeDiscord {
    /// The REST API. Its address stands in for Discord's inside the bot.
    pub rest: MockServer,
    /// Sends messages to the bot's gateway connection.
    gateway: Mutex<mpsc::UnboundedSender<Message>>,
    /// What the bot sent to the gateway.
    from_bot: Arc<Mutex<Vec<Value>>>,
    /// The number of the last event sent to the bot (Discord's s).
    sequence: Arc<std::sync::atomic::AtomicU64>,
}

/// What the fake answers when the bot registers its slash commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandRegistration {
    /// The commands are accepted.
    Accepted,
    /// Discord refuses them, as it does over an invalid command name.
    Rejected,
}

impl FakeDiscord {
    /// Starts the REST API and the gateway, which accept the bot's commands.
    pub async fn start() -> Arc<Self> {
        Self::start_with(CommandRegistration::Accepted).await
    }

    /// Starts the REST API and the gateway with a choice about command
    /// registration.
    pub async fn start_with(registration: CommandRegistration) -> Arc<Self> {
        let rest = MockServer::start().await;
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a local port for the gateway");
        let gateway_url = format!("ws://{}", listener.local_addr().expect("address"));
        let (to_bot, mut from_test) = mpsc::unbounded_channel::<Message>();
        let from_bot = Arc::new(Mutex::new(Vec::new()));
        let seen_by_gateway = from_bot.clone();
        let sequence = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let ready_sequence = sequence.clone();

        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("the bot connects");
            let mut ws = tokio_tungstenite::accept_async(stream)
                .await
                .expect("the WebSocket handshake");
            let send = |value: Value| Message::Text(value.to_string().into());
            ws.send(send(json!({ "t": null, "s": null, "op": 10, "d": { "heartbeat_interval": 45_000, "_trace_args": [] } })))
                .await
                .expect("HELLO goes out");

            loop {
                tokio::select! {
                    incoming = ws.next() => match incoming {
                        Some(Ok(Message::Text(text))) => {
                            let Ok(value) = serde_json::from_str::<Value>(&text) else { continue };
                            seen_by_gateway.lock().await.push(value.clone());
                            match value["op"].as_u64() {
                                // Heartbeat: acknowledge it.
                                Some(1) => {
                                    let ack = send(json!({ "t": null, "s": null, "op": 11, "d": null }));
                                    if ws.send(ack).await.is_err() { return; }
                                }
                                // Identify: Discord answers with READY and the session is open.
                                Some(2) => {
                                    let number = ready_sequence.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                                    let listed = ready_sequence.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                                    let ready = send(json!({ "t": "READY", "s": number, "op": 0, "d": ready() }));
                                    // Right after sign-in, Discord names each server the bot is in.
                                    let server = send(json!({ "t": "GUILD_CREATE", "s": listed, "op": 0, "d": guild(GUILD_ID, "Test Server") }));
                                    if ws.send(ready).await.is_err() || ws.send(server).await.is_err() {
                                        return;
                                    }
                                }
                                _ => {}
                            }
                        }
                        Some(Ok(_)) => {}
                        _ => return,
                    },
                    message = from_test.recv() => {
                        let Some(message) = message else { return };
                        if ws.send(message).await.is_err() { return; }
                    }
                }
            }
        });

        let fake = Arc::new(Self {
            rest,
            gateway: Mutex::new(to_bot),
            from_bot,
            sequence,
        });
        fake.serve_api(&gateway_url, registration).await;
        fake
    }

    /// Answers the REST calls the bot makes when it comes online and runs
    /// commands. Anything else gets a 404, which the bot reports as an error
    /// and the test notices as a missing request.
    async fn serve_api(&self, gateway_url: &str, registration: CommandRegistration) {
        let (commands_status, commands) = match registration {
            CommandRegistration::Accepted => (200, json!([])),
            // The body has the shape Discord sends for an invalid command name.
            CommandRegistration::Rejected => (
                400,
                json!({
                    "code": 50035,
                    "message": "Invalid Form Body (5.name: String value did not match validation regex.)",
                    "errors": {}
                }),
            ),
        };
        let routes: [(&str, &str, u16, Value); 9] = [
            (
                "GET",
                r"^/api/v\d+/gateway$",
                200,
                json!({ "url": gateway_url }),
            ),
            (
                "GET",
                r"^/api/v\d+/oauth2/applications/@me$",
                200,
                application(),
            ),
            (
                "PUT",
                r"^/api/v\d+/applications/(@me|\d+)/commands$",
                commands_status,
                commands,
            ),
            // A server's own commands, which the bot registers in each server
            // Discord says it is in.
            (
                "PUT",
                r"^/api/v\d+/applications/(@me|\d+)/guilds/\d+/commands$",
                200,
                json!([]),
            ),
            (
                "POST",
                r"^/api/v\d+/interactions/[\w-]+/[\w-]+/callback$",
                204,
                Value::Null,
            ),
            (
                "POST",
                r"^/api/v\d+/webhooks/\d+/[\w-]+(\?.*)?$",
                200,
                message(),
            ),
            (
                "PATCH",
                r"^/api/v\d+/webhooks/\d+/[\w-]+/messages/@original$",
                200,
                message(),
            ),
            (
                "GET",
                r"^/api/v\d+/webhooks/\d+/[\w-]+/messages/@original$",
                200,
                message(),
            ),
            ("POST", r"^/api/v\d+/channels/\d+/messages$", 200, message()),
        ];
        for (verb, path, status, body) in routes {
            Mock::given(method(verb))
                .and(path_regex(path))
                .respond_with(ResponseTemplate::new(status).set_body_json(body))
                .mount(&self.rest)
                .await;
        }
    }

    /// Sends a gateway event to the bot, as Discord would.
    pub async fn event(&self, name: &str, data: Value) {
        let sequence = self
            .sequence
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        let message = Message::Text(
            json!({ "t": name, "s": sequence, "op": 0, "d": data })
                .to_string()
                .into(),
        );
        self.gateway
            .lock()
            .await
            .send(message)
            .expect("the gateway connection is open");
    }

    /// Waits until the bot has identified itself with the gateway.
    pub async fn wait_until_online(&self) {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let identified = self
                .from_bot
                .lock()
                .await
                .iter()
                .any(|message| message["op"] == 2 && message["d"]["token"] == "Bot test-token");
            if identified {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the bot did not identify with the gateway in time"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits until the REST API has received a request that `accept` likes,
    /// and returns that request.
    pub async fn request(&self, accept: impl Fn(&Request) -> bool) -> Request {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let found = self
                .rest
                .received_requests()
                .await
                .unwrap_or_default()
                .into_iter()
                .find(|request| accept(request));
            if let Some(request) = found {
                return request;
            }
            let deadline_passed = tokio::time::Instant::now() >= deadline;
            assert!(
                !deadline_passed,
                "the bot did not send the expected request in time; requests so far: {:?}",
                self.rest
                    .received_requests()
                    .await
                    .unwrap_or_default()
                    .iter()
                    .map(|request| format!("{} {}", request.method, request.url.path()))
                    .collect::<Vec<_>>()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// A server as Discord describes one when it says the bot is a member.
pub fn guild(id: u64, name: &str) -> Value {
    json!({
        "id": id.to_string(),
        "name": name,
        "icon": null,
        "splash": null,
        "discovery_splash": null,
        "owner_id": OWNER_ID.to_string(),
        "afk_channel_id": null,
        "afk_timeout": 60,
        "widget_enabled": false,
        "verification_level": 0,
        "default_message_notifications": 0,
        "explicit_content_filter": 0,
        "roles": [],
        "emojis": [],
        "features": [],
        "mfa_level": 0,
        "application_id": null,
        "system_channel_id": null,
        "system_channel_flags": 0,
        "premium_tier": 0,
        "preferred_locale": "en-US",
        "nsfw_level": 0,
        "stickers": [],
        "premium_progress_bar_enabled": false,
        "joined_at": "2026-01-01T00:00:00.000000Z",
        "large": false,
        "unavailable": false,
        "member_count": 2,
        "voice_states": [],
        "members": [],
        "channels": [],
        "threads": [],
        "presences": [],
        "stage_instances": [],
        "guild_scheduled_events": []
    })
}

/// What Discord sends after a successful IDENTIFY.
fn ready() -> Value {
    json!({
        "v": 10,
        "user": user(APP_ID, "radar", true),
        "guilds": [],
        "session_id": "session-1",
        "resume_gateway_url": "ws://127.0.0.1:1",
        "shard": [0, 1],
        "application": { "id": APP_ID.to_string(), "flags": 0 },
        "_trace_args": []
    })
}

fn user(id: u64, name: &str, bot: bool) -> Value {
    json!({ "id": id.to_string(), "username": name, "discriminator": "0", "avatar": null, "bot": bot, "flags": 0 })
}

fn application() -> Value {
    json!({
        "id": APP_ID.to_string(),
        "name": "radar",
        "icon": null,
        "description": "",
        "rpc_origins": [],
        "bot_public": true,
        "bot_require_code_grant": false,
        "owner": user(OWNER_ID, "owner", false),
        "summary": "",
        "verify_key": "key",
        "team": null,
        "flags": 0,
        "approximate_guild_count": 1
    })
}

/// A message as Discord returns one.
fn message() -> Value {
    json!({
        "id": "777",
        "channel_id": CHANNEL_ID.to_string(),
        "author": user(APP_ID, "radar", true),
        "content": "",
        "timestamp": "2026-12-26T12:00:00.000000+00:00",
        "edited_timestamp": null,
        "tts": false,
        "mention_everyone": false,
        "mentions": [],
        "mention_roles": [],
        "attachments": [],
        "embeds": [],
        "reactions": [],
        "nonce": null,
        "pinned": false,
        "type": 0,
        "flags": 0
    })
}

/// Every permission, as Discord reports it for administrators.
fn every_permission() -> String {
    serenity::all::Permissions::all().bits().to_string()
}

/// The member who uses the commands: an administrator of the guild.
fn member() -> Value {
    json!({
        "user": user(OWNER_ID, "owner", false),
        "nick": null,
        "avatar": null,
        "roles": [ROLE_ID.to_string()],
        "joined_at": "2026-01-01T00:00:00.000000Z",
        "deaf": false,
        "mute": false,
        "pending": false,
        "flags": 0,
        "permissions": every_permission(),
        "communication_disabled_until": null
    })
}

/// A slash command interaction from the guild's administrator.
pub fn command(id: u64, name: &str, options: Value) -> Value {
    json!({
        "version": 1,
        "id": id.to_string(),
        "application_id": APP_ID.to_string(),
        "type": 2,
        "token": format!("token-{id}"),
        "guild_id": GUILD_ID.to_string(),
        "channel_id": CHANNEL_ID.to_string(),
        "locale": "en-US",
        "guild_locale": "en-US",
        "member": member(),
        "app_permissions": every_permission(),
        "entitlements": [],
        "attachment_size_limit": 0,
        // "0" is a guild installation, which is the only one the bot needs.
        "authorizing_integration_owners": { "0": GUILD_ID.to_string() },
        "data": { "id": (700 + id).to_string(), "name": name, "type": 1, "options": options },
        "context": 0
    })
}

/// A slash command whose options mention a channel or a role. Discord sends
/// the mentioned objects separately, under `data.resolved`, and only their
/// IDs inside the options.
pub fn command_with_resolved(id: u64, name: &str, options: Value, resolved: Value) -> Value {
    let mut interaction = command(id, name, options);
    interaction["data"]["resolved"] = resolved;
    interaction
}

/// A channel as Discord resolves it.
pub fn resolved_channel() -> Value {
    json!({ "id": CHANNEL_ID.to_string(), "name": "alerts", "type": 0 })
}

/// A role as Discord resolves it.
pub fn resolved_role() -> Value {
    json!({
        "id": ROLE_ID.to_string(),
        "name": "supra-fans",
        "color": 0,
        "hoist": false,
        "position": 1,
        "permissions": "0",
        "managed": false,
        "mentionable": true,
        "colors": {
            "primary_color": 0,
            "secondary_color": null,
            "tertiary_color": null
        },
        "icon": null,
        "unicode_emoji": null,
        "flags": 0
    })
}

/// Options of one subcommand.
pub fn subcommand(name: &str, options: Value) -> Value {
    json!([{ "name": name, "type": 1, "options": options }])
}

/// An interaction for a choice in a dropdown.
pub fn select(id: u64, custom_id: &str, value: &str) -> Value {
    component(
        id,
        json!({ "component_type": 3, "custom_id": custom_id, "values": [value] }),
    )
}

/// An interaction for a button press.
pub fn press(id: u64, custom_id: &str) -> Value {
    component(id, json!({ "component_type": 2, "custom_id": custom_id }))
}

fn component(id: u64, data: Value) -> Value {
    let mut interaction = command(id, "watch", json!([]));
    interaction["type"] = json!(3);
    // Component interactions carry the message the component is attached to.
    interaction["message"] = message();
    interaction["data"] = data;
    interaction
}

/// The JSON body of a request the bot sent.
pub fn body(request: &Request) -> Value {
    request.body_json::<Value>().expect("the bot sends JSON")
}

/// The response the bot gave to the interaction with this ID, as sent to
/// Discord's callback endpoint.
pub async fn interaction_response(fake: &FakeDiscord, id: u64) -> Value {
    body(
        &fake
            .request(|request| {
                request.method.as_str() == "POST"
                    && request.url.path().contains(&format!("/interactions/{id}/"))
            })
            .await,
    )
}

/// The text of an interaction response or message body.
#[must_use]
pub fn content(value: &Value) -> &str {
    value["data"]["content"].as_str().unwrap_or_default()
}

/// The custom ID of the first dropdown in a response.
#[must_use]
pub fn first_dropdown(value: &Value) -> &str {
    value["data"]["components"][0]["components"][0]["custom_id"]
        .as_str()
        .unwrap_or_default()
}

/// The custom IDs of the buttons in a response, in order.
#[must_use]
pub fn button_ids(value: &Value) -> Vec<String> {
    value["data"]["components"][0]["components"]
        .as_array()
        .map(|buttons| {
            buttons
                .iter()
                .filter_map(|button| button["custom_id"].as_str())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The labels of a dropdown's choices.
#[must_use]
pub fn dropdown_labels(value: &Value) -> Vec<String> {
    value["data"]["components"][0]["components"][0]["options"]
        .as_array()
        .map(|options| {
            options
                .iter()
                .filter_map(|option| option["label"].as_str())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}
