//! Posting alerts to Discord.

use std::sync::Arc;
use std::time::Duration;

use serenity::http::{Http, HttpError};
use serenity::model::id::ChannelId;

use crate::alert::{Alert, message};
use crate::scanner::{MessagePacer, Notifier, SendError};

/// Sends alert messages through Discord's API.
pub struct DiscordNotifier {
    http: Arc<Http>,
    pacer: MessagePacer,
}

impl DiscordNotifier {
    /// `window` is the smallest gap between two messages in one channel.
    #[must_use]
    pub fn new(http: Arc<Http>, window: Duration) -> Self {
        Self {
            http,
            pacer: MessagePacer::new(window),
        }
    }

    /// Posts one alert.
    ///
    /// # Errors
    ///
    /// `SendError::ChannelUnavailable` when Discord answers that the bot may
    /// not post in that channel (403) or that the channel does not exist
    /// (404); otherwise a description of the failure.
    pub async fn post(&self, alert: &Alert) -> Result<(), SendError> {
        self.pacer.wait_turn(alert.channel_id).await;
        match ChannelId::new(alert.channel_id)
            .send_message(self.http.as_ref(), message(alert))
            .await
        {
            Ok(_) => Ok(()),
            Err(serror::Http(HttpError::UnsuccessfulRequest(response)))
                if response.status_code == 403 || response.status_code == 404 =>
            {
                Err(SendError::ChannelUnavailable)
            }
            Err(err) => Err(SendError::Other(err.to_string())),
        }
    }
}

use serenity::Error as serror;

#[async_trait::async_trait]
impl Notifier for DiscordNotifier {
    async fn send(&self, alert: &Alert) -> Result<(), SendError> {
        self.post(alert).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Currency, Price, SourceKind};
    use crate::store::{GuildSettings, Watch};
    use wiremock::matchers::{method, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn watch() -> Watch {
        Watch {
            id: 7,
            guild_id: 1,
            make_id: "toyota".into(),
            model_id: "supra".into(),
            make_name: "Toyota".into(),
            model_name: "Supra".into(),
            role_id: None,
            message: None,
            filters: Default::default(),
            enabled: true,
            created_by: 1,
            created_at: chrono::Utc::now(),
            last_match_at: None,
            match_count: 0,
        }
    }

    fn listing() -> crate::domain::Listing {
        crate::domain::Listing {
            source: SourceKind::CarSensor,
            id: "AU1".into(),
            url: "https://www.carsensor.net/usedcar/detail/AU1/index.html".into(),
            title: "トヨタ スープラ".into(),
            make: None,
            model: None,
            year: Some(1998),
            mileage_km: Some(50_000),
            price: Some(Price {
                amount: 3_000_000,
                currency: Currency::Jpy,
            }),
            grade: None,
            ends_at: None,
            listed_at: None,
            location: Some("Aichi".into()),
            image_url: None,
            extra: Vec::new(),
        }
    }

    fn alert() -> Alert {
        let settings = GuildSettings {
            guild_id: 1,
            alert_channel_id: Some(500),
            default_role_id: Some(42),
            default_message: None,
        };
        crate::alert::build(&watch(), &settings, &listing()).expect("alert")
    }

    /// A Discord API that only knows how to answer message posts.
    async fn discord(status: u16) -> (MockServer, DiscordNotifier) {
        let server = MockServer::start().await;
        let body = if status == 200 {
            serde_json::json!({
                "id": "900", "channel_id": "500", "author": { "id": "1", "username": "radar", "discriminator": "0", "avatar": null, "bot": true },
                "content": "x", "timestamp": "2026-12-26T00:00:00.000000+00:00", "edited_timestamp": null,
                "tts": false, "mention_everyone": false, "mentions": [], "mention_roles": [], "attachments": [],
                "embeds": [], "reactions": [], "nonce": null, "pinned": false, "type": 0, "flags": 0
            }).to_string()
        } else {
            serde_json::json!({ "message": "Missing Access", "code": 50001, "status": status, "error": "Missing Access" }).to_string()
        };
        Mock::given(method("POST"))
            .and(path_regex(r"^/api/v\d+/channels/500/messages$"))
            .respond_with(ResponseTemplate::new(status).set_body_string(body))
            .mount(&server)
            .await;
        let http = serenity::http::HttpBuilder::new("test-token")
            .proxy(server.uri())
            .ratelimiter_disabled(true)
            .build();
        (server, DiscordNotifier::new(Arc::new(http), Duration::ZERO))
    }

    #[tokio::test]
    async fn an_alert_is_posted_to_the_alert_channel() {
        let (server, notifier) = discord(200).await;
        notifier.post(&alert()).await.expect("posted");
        let requests = server.received_requests().await.expect("requests");
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert_eq!(request.method.as_str(), "POST");
        assert!(
            request.url.path().ends_with("/channels/500/messages"),
            "unexpected path {}",
            request.url.path()
        );
        assert_eq!(
            request.headers.get("authorization").unwrap(),
            "Bot test-token"
        );
        let body: serde_json::Value = request.body_json().expect("json");
        assert_eq!(
            body["content"],
            "<@&42> New Toyota Supra listed on CARSENSOR!"
        );
        assert_eq!(
            body["allowed_mentions"],
            serde_json::json!({ "parse": [], "roles": ["42"], "users": [] })
        );
        assert_eq!(body["embeds"][0]["title"], "Toyota Supra · 1998");
        assert_eq!(
            body["components"][0]["components"][0]["url"],
            "https://www.carsensor.net/usedcar/detail/AU1/index.html"
        );
    }

    #[tokio::test]
    async fn forbidden_and_missing_channels_are_told_apart_from_other_failures() {
        let (_, notifier) = discord(403).await;
        assert!(matches!(
            notifier.post(&alert()).await,
            Err(SendError::ChannelUnavailable)
        ));
        let (_, notifier) = discord(404).await;
        assert!(matches!(
            notifier.post(&alert()).await,
            Err(SendError::ChannelUnavailable)
        ));
        let (server, notifier) = discord(500).await;
        let outcome = notifier.post(&alert()).await;
        assert!(
            matches!(outcome, Err(SendError::Other(_))),
            "a server error is reported as a failure to deliver (outcome {outcome:?}; requests seen: {:?})",
            server.received_requests().await.unwrap_or_default()
        );
    }
}
