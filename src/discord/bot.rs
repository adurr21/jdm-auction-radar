//! Connecting to Discord and keeping the bot alive: the gateway client, the
//! scan loop, and the handling of dropdowns and buttons.

use std::sync::Arc;
use std::time::Duration;

use poise::serenity_prelude as serenity;
use serenity::all::{ComponentInteraction, GatewayIntents};
use serenity::http::{Http, HttpBuilder};

use super::wizard::{self, Move, Step};
use super::{App, Refusal, commands};
use crate::catalog::Catalog;
use crate::config::Config;
use crate::scanner::Scanner;
use crate::store::{NewWatch, Store};

type BoxError = Box<dyn std::error::Error + Send + Sync>;
type FrameworkContext<'a> = poise::FrameworkContext<'a, Arc<App>, BoxError>;

/// The smallest gap between two alert messages in one channel.
const MESSAGE_GAP: Duration = Duration::from_millis(1100);

/// Builds the HTTP client that talks to Discord's API.
///
/// `proxy` replaces Discord's API address; only tests use it.
#[must_use]
pub fn http_client(token: &str, proxy: Option<&str>) -> Http {
    let builder = HttpBuilder::new(token);
    match proxy {
        Some(proxy) => builder.proxy(proxy).ratelimiter_disabled(true).build(),
        None => builder.build(),
    }
}

/// Connects to Discord and runs until the process is stopped.
///
/// Slash commands need no gateway intents, so the bot asks for none and
/// receives nothing beyond its own interactions.
///
/// # Errors
///
/// Returns an error when Discord refuses the connection.
pub async fn run(http: Http, store: Store, catalog: Catalog, config: Config) -> anyhow::Result<()> {
    // Startup runs in a callback that fires once Discord has accepted the
    // connection. A failure there travels back through this channel, so the
    // bot stops with the reason instead of staying online but unusable.
    let (startup_failed, mut startup_failure) = tokio::sync::oneshot::channel::<String>();
    let framework = poise::Framework::builder()
        .options(poise::FrameworkOptions {
            commands: commands::commands(),
            on_error: |error| Box::pin(report_error(error)),
            event_handler: |ctx, event| Box::pin(on_event(ctx, event)),
            ..Default::default()
        })
        .setup(move |ctx, ready, framework| {
            Box::pin(async move {
                let app = match start_up(ctx, ready, framework, store, catalog, config).await {
                    Ok(app) => app,
                    Err(error) => {
                        let _ = startup_failed.send(describe(error.as_ref()));
                        return Err(error);
                    }
                };
                Ok(app)
            })
        })
        .build();

    let mut client = serenity::ClientBuilder::new_with_http(http, GatewayIntents::empty())
        .framework(framework)
        .await?;
    let shard_manager = client.shard_manager.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            tracing::info!("stopping: disconnecting from Discord");
            shard_manager.shutdown_all().await;
        }
    });
    let running = client.start();
    tokio::pin!(running);
    // Two ways this can end: the connection closes, or startup fails. When
    // startup succeeds its channel simply closes, which is not a failure,
    // and the bot keeps running until the connection closes.
    let ended = tokio::select! {
        result = &mut running => Either::Left(result),
        startup = &mut startup_failure => Either::Right(startup),
    };
    match ended {
        Either::Left(result) => result.map_err(|error| anyhow::anyhow!(error)),
        Either::Right(Ok(description)) => Err(anyhow::anyhow!("{description}")),
        Either::Right(Err(_)) => (&mut running).await.map_err(|error| anyhow::anyhow!(error)),
    }
}

/// Which of two things happened first.
enum Either<A, B> {
    Left(A),
    Right(B),
}

/// Everything that happens once Discord has accepted the connection:
/// register the slash commands, then build what the commands work with.
async fn start_up(
    ctx: &serenity::Context,
    ready: &serenity::Ready,
    framework: &poise::Framework<Arc<App>, BoxError>,
    store: Store,
    catalog: Catalog,
    config: Config,
) -> Result<Arc<App>, BoxError> {
    // Slash commands belong to an application; its ID arrives with READY.
    ctx.http.set_application_id(ready.application.id);
    poise::builtins::register_globally(ctx, &framework.options().commands).await?;
    // Servers the bot is already in get the commands at once. The global
    // registration above covers servers the bot joins later, but can take
    // up to an hour to show up.
    let commands = poise::builtins::create_application_commands(&framework.options().commands);
    for guild in &ready.guilds {
        if let Err(err) = guild
            .id
            .set_commands(ctx.http.clone(), commands.clone())
            .await
        {
            tracing::warn!(
                server = %guild.id,
                error = %err,
                "could not register the commands in a server right away; the global registration still covers it"
            );
        }
    }
    tracing::info!(
        bot = %ready.user.name,
        servers = ready.guilds.len(),
        "online; slash commands are registered"
    );
    if ready.guilds.is_empty() {
        tracing::info!(
            "the bot is not in a server yet: add it with an invite link that has the `bot` and `applications.commands` scopes"
        );
    }
    let notifier = Arc::new(super::DiscordNotifier::new(ctx.http.clone(), MESSAGE_GAP));
    let scanner = Arc::new(Scanner::new(
        store.clone(),
        catalog.clone(),
        &config,
        notifier.clone(),
    ));
    tokio::spawn(keep_checking(scanner.clone()));
    Ok(Arc::new(App {
        store,
        catalog,
        scanner,
        notifier,
        config,
    }))
}

/// An error and the chain of its causes. A bare "setup error" says nothing
/// about what went wrong; its cause does.
fn describe(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(current) = cause {
        text.push_str("\n  caused by: ");
        text.push_str(&current.to_string());
        cause = current.source();
    }
    text
}

/// A framework failure as a line for the log: the error itself, and the cause
/// when the framework carries one (a command's own error).
fn explain(error: &poise::FrameworkError<'_, Arc<App>, BoxError>) -> String {
    match error {
        poise::FrameworkError::Command { error, .. }
        | poise::FrameworkError::EventHandler { error, .. }
        | poise::FrameworkError::CommandCheckFailed {
            error: Some(error), ..
        } => describe(error.as_ref()),
        other => other.to_string(),
    }
}

/// The scan loop: check the sites that are due, sleep until something is due.
async fn keep_checking(scanner: Arc<Scanner>) {
    loop {
        let report = scanner.tick().await;
        for (source, result) in report {
            match &result.error {
                Some(error) => tracing::error!(site = %source, error, "check failed"),
                None if result.alerts > 0 => {
                    tracing::info!(site = %source, new = result.new_listings, alerts = result.alerts, "alerts sent");
                }
                None => {
                    tracing::debug!(site = %source, listings = result.listings_seen, "check finished")
                }
            }
        }
        tokio::time::sleep(scanner.time_until_next_visit()).await;
    }
}

/// Tells the member when a command could not do what was asked, and logs
/// everything else as a bug.
async fn report_error(error: poise::FrameworkError<'_, Arc<App>, BoxError>) {
    let answer = match &error {
        poise::FrameworkError::Command { error, .. } => error
            .downcast_ref::<Refusal>()
            .map(|refusal| refusal.0.clone()),
        poise::FrameworkError::ArgumentParse { error, .. } => {
            Some(format!("That does not look right: {error}"))
        }
        poise::FrameworkError::GuildOnly { .. } => {
            Some("This command can only be used inside a server.".to_string())
        }
        poise::FrameworkError::MissingUserPermissions { .. }
        | poise::FrameworkError::NotAnOwner { .. } => {
            Some("You do not have permission to use this command.".to_string())
        }
        poise::FrameworkError::MissingBotPermissions {
            missing_permissions,
            ..
        } => Some(format!(
            "The bot is missing permissions for this: {missing_permissions}. Check its role and the channel settings."
        )),
        _ => None,
    };
    let Some(ctx) = error.ctx() else {
        tracing::error!("the bot failed outside a command: {}", explain(&error));
        return;
    };
    let text = answer.unwrap_or_else(|| {
        tracing::error!("command failed: {}", explain(&error));
        "Something went wrong. The details are in the bot's log.".to_string()
    });
    if let Err(err) = ctx
        .send(poise::CreateReply::default().content(text).ephemeral(true))
        .await
    {
        tracing::warn!(error = %err, "could not report an error to the member");
    }
}

/// Handles everything that is not a command: dropdowns and buttons.
async fn on_event(ctx: FrameworkContext<'_>, event: &serenity::FullEvent) -> Result<(), BoxError> {
    let serenity::FullEvent::InteractionCreate {
        interaction: serenity::all::Interaction::Component(interaction),
    } = event
    else {
        return Ok(());
    };
    if commands::is_wizard(&interaction.data.custom_id) {
        on_wizard(ctx, interaction).await
    } else if commands::list_page(&interaction.data.custom_id).is_some() {
        on_list_page(ctx, interaction).await
    } else {
        Ok(())
    }
}

/// A dropdown or button of the watch flow was used.
async fn on_wizard(
    ctx: FrameworkContext<'_>,
    interaction: &ComponentInteraction,
) -> Result<(), BoxError> {
    let app = ctx.user_data;
    let serenity_ctx = ctx.serenity_context;
    let custom_id = interaction.data.custom_id.as_str();
    let update = |text: String, rows: Vec<serenity::CreateActionRow>| {
        serenity::CreateInteractionResponse::UpdateMessage(
            serenity::CreateInteractionResponseMessage::new()
                .content(text)
                .components(rows),
        )
    };

    // Dropdowns carry their step in the custom ID; buttons carry it after
    // the button's name.
    let step_after = match (Step::parse(custom_id), commands::chosen(interaction)) {
        (Some(step), Some(value)) => {
            match wizard::select(&step, &value, &app.catalog, &app.sources()) {
                Move::Show(step) => step,
                // A choice that does not fit the screen starts the flow over.
                Move::Create { .. } | Move::Restart => Step::Make { page: 0 },
                Move::Cancel => Step::Make { page: 0 },
            }
        }
        _ => match wizard::press(custom_id) {
            Move::Show(step) => step,
            Move::Create { make, model } => {
                let text = create_watch(app, interaction, make, model).await?;
                interaction
                    .create_response(serenity_ctx, update(text, Vec::new()))
                    .await?;
                return Ok(());
            }
            Move::Cancel => {
                interaction
                    .create_response(
                        serenity_ctx,
                        update("Cancelled. Nothing was saved.".into(), Vec::new()),
                    )
                    .await?;
                return Ok(());
            }
            Move::Restart => Step::Make { page: 0 },
        },
    };
    let view = commands::wizard_view(&step_after, app).map_err(Refusal)?;
    interaction
        .create_response(serenity_ctx, commands::reply(&view))
        .await?;
    Ok(())
}

/// Saves the watch the member confirmed and returns the text to show.
async fn create_watch(
    app: &App,
    interaction: &ComponentInteraction,
    make: String,
    model: String,
) -> Result<String, BoxError> {
    let Some(make_entry) = app.catalog.make(&make) else {
        return Ok(
            "That make is no longer in the catalogue. Start again with `/watch add`.".to_string(),
        );
    };
    let every_model = model == wizard::ANY_MODEL;
    let model_name = if every_model {
        "all models".to_string()
    } else {
        match app.catalog.model(&make, &model) {
            Some((_, model)) => model.name.clone(),
            None => {
                return Ok(
                    "That model is no longer in the catalogue. Start again with `/watch add`."
                        .to_string(),
                );
            }
        }
    };
    let Some(guild) = interaction.guild_id else {
        return Err(Refusal("Watches live in a server.".into()).into());
    };
    let watch = app
        .store
        .create_watch(&NewWatch {
            guild_id: guild.get(),
            make_name: make_entry.name.clone(),
            model_name,
            make_id: make,
            model_id: model,
            role_id: None,
            message: None,
            filters: Default::default(),
            created_by: interaction.user.id.get(),
        })
        .await?;
    let mut text = format!(
        "**Watch #{} created: {}**\nThe first check only notes what is listed now. Alerts start for cars listed after that.",
        watch.id,
        watch.label()
    );
    if app
        .store
        .guild_settings(guild.get())
        .await?
        .alert_channel_id
        .is_none()
    {
        text.push_str("\nAn admin still needs to choose the alert channel with `/config channel`.");
    }
    Ok(text)
}

/// One of the list's paging buttons was pressed.
async fn on_list_page(
    ctx: FrameworkContext<'_>,
    interaction: &ComponentInteraction,
) -> Result<(), BoxError> {
    let app = ctx.user_data;
    let page = commands::list_page(&interaction.data.custom_id).unwrap_or(0);
    let Some(guild) = interaction.guild_id else {
        return Ok(());
    };
    let watches = app.store.watches_for_guild(guild.get()).await?;
    let page = commands::watch_list_page(&watches, page);
    interaction
        .create_response(
            ctx.serenity_context,
            serenity::CreateInteractionResponse::UpdateMessage(
                serenity::CreateInteractionResponseMessage::new()
                    .content(page.content)
                    .components(page.rows),
            ),
        )
        .await?;
    Ok(())
}
