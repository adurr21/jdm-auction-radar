//! The slash commands.
//!
//! Commands do three things: read what the member asked for, call the bot's
//! own code (the store, the catalogue, the scanner), and phrase the result.
//! Everything that needs testing lives outside this file.

use std::fmt::Write as _;

use poise::serenity_prelude as serenity;

use super::wizard::{self, ANY_MODEL, PREFIX, Step, View};
use super::{App, Context, Refusal};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// How many watches one page of `/watch list` shows.
const WATCHES_PER_PAGE: usize = 8;
/// Custom IDs of the list's paging buttons.
const LIST_PREFIX: &str = "list:";

pub fn commands() -> Vec<poise::Command<std::sync::Arc<App>, BoxError>> {
    vec![
        help(),
        poise::Command {
            subcommands: vec![
                config_show(),
                config_channel(),
                config_role(),
                config_message(),
                config_clear(),
                config_sync(),
            ],
            ..config()
        },
        poise::Command {
            subcommands: vec![
                watch_add(),
                watch_list(),
                watch_remove(),
                watch_pause(),
                watch_resume(),
                watch_limit(),
                watch_show(),
            ],
            ..watch()
        },
        test_alert(),
        status(),
        scan_now(),
    ]
}

// ---------------------------------------------------------------------------
// Help

/// What the bot can do.
#[poise::command(slash_command, ephemeral)]
pub async fn help(ctx: Context<'_>) -> Result<(), BoxError> {
    let sources = ctx.data().sources();
    let mut text = String::from(
        "**jdm-auction-radar** watches Japanese car sites and alerts this server when a car you want is newly listed.\n\n\
         1. An admin runs `/config channel`, `/config role` and `/config message` once.\n\
         2. Anyone runs `/watch add` and picks a make and a model from the dropdowns.\n\
         3. The first check only notes what is listed; alerts start for cars listed after that.\n\n\
         `/watch list`, `/watch limit`, `/watch pause`, `/watch remove` manage watches. \
         `/test-alert` sends a sample alert. `/status` shows how the last checks went.",
    );
    if sources.is_empty() {
        text.push_str("\n\n**No site is enabled yet.** Edit `config.toml` and restart the bot.");
    } else {
        let _ = write!(text, "\n\nSites checked: {}.", list(&sources));
    }
    ctx.say(text).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Server settings

/// Server-wide settings (admins only).
#[poise::command(
    slash_command,
    guild_only,
    default_member_permissions = "MANAGE_GUILD",
    required_permissions = "MANAGE_GUILD"
)]
pub async fn config(ctx: Context<'_>) -> Result<(), BoxError> {
    ctx.say(
        "Settings: `channel`, `role`, `message`, `clear`, `sync`. Use `/config show` to see them.",
    )
    .await?;
    Ok(())
}

/// Shows this server's settings.
#[poise::command(slash_command, ephemeral, rename = "show")]
pub async fn config_show(ctx: Context<'_>) -> Result<(), BoxError> {
    let settings = ctx.data().store.guild_settings(guild(ctx)?).await?;
    let mention = |id: Option<u64>| id.map_or("not set".to_string(), |id| format!("<#{}>", id));
    let role = settings
        .default_role_id
        .map_or("not set".to_string(), |id| format!("<@&{}>", id));
    let text = format!(
        "**Alert channel:** {}\n**Role to ping:** {}\n**Message:** {}",
        mention(settings.alert_channel_id),
        role,
        settings
            .default_message
            .as_deref()
            .unwrap_or(crate::alert::DEFAULT_MESSAGE)
    );
    ctx.say(text).await?;
    Ok(())
}

/// Sets or shows the channel alerts are posted to.
#[poise::command(slash_command, ephemeral, rename = "channel")]
pub async fn config_channel(
    ctx: Context<'_>,
    #[description = "The channel to post alerts to; leave out to see the current one"]
    channel: Option<serenity::PartialChannel>,
) -> Result<(), BoxError> {
    let store = &ctx.data().store;
    let guild = guild(ctx)?;
    match channel {
        Some(channel) => {
            store
                .set_guild_setting(
                    guild,
                    crate::store::GuildSetting::AlertChannel(Some(channel.id.get())),
                )
                .await?;
            ctx.say(format!("Alerts will be posted in <#{}>.", channel.id.get()))
                .await?;
        }
        None => {
            let current = store.guild_settings(guild).await?.alert_channel_id;
            ctx.say(match current {
                Some(id) => format!(
                    "Alerts are posted in <#{}>. Add a channel to change it.",
                    id
                ),
                None => "No alert channel yet. Add a channel to set one.".to_string(),
            })
            .await?;
        }
    }
    Ok(())
}

/// Sets or shows the role every alert pings.
#[poise::command(slash_command, ephemeral, rename = "role")]
pub async fn config_role(
    ctx: Context<'_>,
    #[description = "The role to ping; leave out to see the current one"] role: Option<
        serenity::Role,
    >,
) -> Result<(), BoxError> {
    let store = &ctx.data().store;
    let guild = guild(ctx)?;
    match role {
        Some(role) => {
            store
                .set_guild_setting(
                    guild,
                    crate::store::GuildSetting::DefaultRole(Some(role.id.get())),
                )
                .await?;
            let tip = if role.mentionable {
                ""
            } else {
                " The bot needs the \"Mention Everyone\" permission to ping a role that is not mentionable by everyone."
            };
            ctx.say(format!("Alerts will ping <@&{}>.{}", role.id.get(), tip))
                .await?;
        }
        None => {
            let current = store.guild_settings(guild).await?.default_role_id;
            ctx.say(match current {
                Some(id) => format!("Alerts ping <@&{}>. Add a role to change it.", id),
                None => "No role yet. Add a role to set one.".to_string(),
            })
            .await?;
        }
    }
    Ok(())
}

/// Sets or shows the message sent with every alert.
#[poise::command(slash_command, ephemeral, rename = "message")]
pub async fn config_message(
    ctx: Context<'_>,
    #[description = "The message; leave out to see the current one"] message: Option<String>,
) -> Result<(), BoxError> {
    let store = &ctx.data().store;
    let guild = guild(ctx)?;
    match message {
        Some(text) => {
            if let Some(problem) = crate::alert::template_problem(&text) {
                return Err(Refusal(problem).into());
            }
            store
                .set_guild_setting(
                    guild,
                    crate::store::GuildSetting::DefaultMessage(Some(&text)),
                )
                .await?;
            let text = format!(
                "The message is set. Example: {}",
                crate::alert::render(&text, &crate::alert::sample_listing(), "Toyota", "Supra")
            );
            ctx.say(text).await?;
        }
        None => {
            let current = store.guild_settings(guild).await?.default_message;
            let current = current.unwrap_or_else(|| crate::alert::DEFAULT_MESSAGE.to_string());
            let text = format!(
                "The message is: {}\nIt reads: {}\nPlaceholders: make, model, year, mileage, price, grade, location, listed, ends, title, source, url, ref",
                current,
                crate::alert::render(&current, &crate::alert::sample_listing(), "Toyota", "Supra")
            );
            ctx.say(text).await?;
        }
    }
    Ok(())
}

/// One of the settings that can be cleared.
#[derive(Debug, poise::ChoiceParameter)]
pub enum Setting {
    Channel,
    Role,
    Message,
}

/// Removes a setting, so the bot stops using it.
#[poise::command(slash_command, ephemeral, rename = "clear")]
pub async fn config_clear(
    ctx: Context<'_>,
    #[description = "Which setting to remove"] setting: Setting,
) -> Result<(), BoxError> {
    let guild = guild(ctx)?;
    let (which, change) = match setting {
        Setting::Channel => (
            "alert channel",
            crate::store::GuildSetting::AlertChannel(None),
        ),
        Setting::Role => ("role", crate::store::GuildSetting::DefaultRole(None)),
        Setting::Message => ("message", crate::store::GuildSetting::DefaultMessage(None)),
    };
    ctx.data().store.set_guild_setting(guild, change).await?;
    ctx.say(format!("The {which} is removed.")).await?;
    Ok(())
}

/// Registers the bot's commands in this server right now.
#[poise::command(slash_command, ephemeral, rename = "sync")]
pub async fn config_sync(ctx: Context<'_>) -> Result<(), BoxError> {
    let guild_id = serenity::GuildId::new(guild(ctx)?);
    let commands =
        poise::builtins::create_application_commands(&ctx.framework().options().commands);
    let count = commands.len();
    guild_id.set_commands(ctx, commands).await?;
    ctx.say(format!("Registered {count} commands in this server."))
        .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Watches

/// Manage the cars this server is warned about.
#[poise::command(slash_command, guild_only)]
pub async fn watch(ctx: Context<'_>) -> Result<(), BoxError> {
    ctx.say("Watches: `add`, `list`, `remove`, `pause`, `resume`, `limit`, `show`.")
        .await?;
    Ok(())
}

/// Starts a new watch: pick a make and a model from the dropdowns.
#[poise::command(slash_command, ephemeral, rename = "add")]
pub async fn watch_add(ctx: Context<'_>) -> Result<(), BoxError> {
    let data = ctx.data();
    let view = wizard::show(&Step::Make { page: 0 }, &data.catalog, &data.sources())
        .map_err(|problem| Refusal(problem.to_string()))?;
    ctx.send(
        poise::CreateReply::default()
            .content(view.content)
            .components(view.rows),
    )
    .await?;
    Ok(())
}

/// One page of the watch list.
#[derive(Debug, Clone)]
pub struct WatchListPage {
    pub content: String,
    pub rows: Vec<serenity::CreateActionRow>,
}

/// Lists this server's watches.
#[poise::command(slash_command, ephemeral, rename = "list")]
pub async fn watch_list(
    ctx: Context<'_>,
    #[description = "Page to show, counting from 1"] page: Option<usize>,
) -> Result<(), BoxError> {
    let watches = ctx.data().store.watches_for_guild(guild(ctx)?).await?;
    let page = watch_list_page(&watches, page.unwrap_or(1).saturating_sub(1));
    ctx.send(
        poise::CreateReply::default()
            .content(page.content)
            .components(page.rows),
    )
    .await?;
    Ok(())
}

/// Builds one page of the watch list.
#[must_use]
pub fn watch_list_page(watches: &[crate::store::Watch], page: usize) -> WatchListPage {
    let pages = watches.len().div_ceil(WATCHES_PER_PAGE).max(1);
    let page = page.min(pages - 1);
    if watches.is_empty() {
        return WatchListPage {
            content: "No watches yet. Start one with `/watch add`.".to_string(),
            rows: Vec::new(),
        };
    }
    let mut text = format!("**Watches (page {} of {})**\n", page + 1, pages);
    for watch in watches
        .iter()
        .skip(page * WATCHES_PER_PAGE)
        .take(WATCHES_PER_PAGE)
    {
        let _ = writeln!(
            text,
            "`#{}` **{}**{}{}{} — {} match{}",
            watch.id,
            watch.label(),
            if watch.enabled { "" } else { " (paused)" },
            limits(&watch.filters),
            status_tail(watch),
            watch.match_count,
            if watch.match_count == 1 { "" } else { "es" }
        );
    }
    let _ = write!(text, "\nUse `/watch show` for one watch's details.");
    let mut buttons = Vec::new();
    if page > 0 {
        buttons.push(button(
            format!("{LIST_PREFIX}{}", page - 1),
            '◀',
            "Previous page",
        ));
    }
    if page + 1 < pages {
        buttons.push(button(
            format!("{LIST_PREFIX}{}", page + 1),
            '▶',
            "Next page",
        ));
    }
    let rows = if buttons.is_empty() {
        Vec::new()
    } else {
        vec![serenity::CreateActionRow::Buttons(buttons)]
    };
    WatchListPage {
        content: text,
        rows,
    }
}

fn status_tail(watch: &crate::store::Watch) -> String {
    match (watch.last_match_at, watch.match_count) {
        (Some(at), count) if count > 0 => format!(
            " (last {} <t:{}:R>)",
            crate::alert::format_date(at.into(), false),
            at.timestamp()
        ),
        _ => String::new(),
    }
}

fn limits(filters: &crate::store::Filters) -> String {
    let mut parts: Vec<String> = Vec::new();
    let years = (filters.min_year, filters.max_year);
    match years {
        (Some(min), Some(max)) if min == max => parts.push(format!("built {min}")),
        (Some(min), Some(max)) => parts.push(format!("built {min}–{max}")),
        (Some(min), None) => parts.push(format!("built {min} or later")),
        (None, Some(max)) => parts.push(format!("built {max} or earlier")),
        (None, None) => {}
    }
    if let Some(price) = filters.max_price_jpy {
        parts.push(format!("up to ¥{}", crate::domain::group_thousands(price)));
    }
    if let Some(km) = filters.max_mileage_km {
        parts.push(format!(
            "up to {} km",
            crate::domain::group_thousands(u64::from(km))
        ));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" ({})", parts.join(", "))
    }
}

fn button(custom_id: String, emoji: char, label: &str) -> serenity::CreateButton {
    serenity::CreateButton::new(custom_id)
        .emoji(emoji)
        .label(label)
        .style(serenity::model::application::ButtonStyle::Secondary)
}

/// Suggests this server's watches while typing an ID.
async fn watch_choices(ctx: Context<'_>, partial: &str) -> serenity::CreateAutocompleteResponse {
    let watches = match ctx.guild_id() {
        Some(guild) => ctx
            .data()
            .store
            .watches_for_guild(guild.get())
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let needle = partial.trim().to_lowercase();
    let choices = watches
        .iter()
        .filter(|watch| {
            needle.is_empty()
                || watch.label().to_lowercase().contains(&needle)
                || watch.id.to_string().starts_with(&needle)
        })
        .take(25)
        .map(|watch| {
            serenity::AutocompleteChoice::new(
                format!(
                    "#{} {}{}",
                    watch.id,
                    watch.label(),
                    if watch.enabled { "" } else { " (paused)" }
                ),
                watch.id,
            )
        })
        .collect();
    serenity::CreateAutocompleteResponse::new().set_choices(choices)
}

async fn own_watch(ctx: Context<'_>, id: i64) -> Result<crate::store::Watch, BoxError> {
    let guild = guild(ctx)?;
    let watch = ctx
        .data()
        .store
        .watch(id)
        .await?
        .filter(|watch| watch.guild_id == guild)
        .ok_or_else(|| Refusal(format!("Watch #{id} does not exist in this server.")))?;
    Ok(watch)
}

/// Removes a watch.
#[poise::command(slash_command, ephemeral, rename = "remove")]
pub async fn watch_remove(
    ctx: Context<'_>,
    #[description = "The watch to remove"]
    #[autocomplete = "watch_choices"]
    id: i64,
) -> Result<(), BoxError> {
    let watch = own_watch(ctx, id).await?;
    ctx.data()
        .store
        .delete_watch(watch.id, watch.guild_id)
        .await?;
    ctx.say(format!(
        "Watch #{} ({}) is removed.",
        watch.id,
        watch.label()
    ))
    .await?;
    Ok(())
}

/// Pauses a watch so it stops alerting, without deleting it.
#[poise::command(slash_command, ephemeral, rename = "pause")]
pub async fn watch_pause(
    ctx: Context<'_>,
    #[description = "The watch to pause"]
    #[autocomplete = "watch_choices"]
    id: i64,
) -> Result<(), BoxError> {
    let watch = own_watch(ctx, id).await?;
    ctx.data()
        .store
        .set_watch_enabled(watch.id, watch.guild_id, false)
        .await?;
    ctx.say(format!(
        "Watch #{} ({}) is paused.",
        watch.id,
        watch.label()
    ))
    .await?;
    Ok(())
}

/// Resumes a paused watch.
#[poise::command(slash_command, ephemeral, rename = "resume")]
pub async fn watch_resume(
    ctx: Context<'_>,
    #[description = "The watch to resume"]
    #[autocomplete = "watch_choices"]
    id: i64,
) -> Result<(), BoxError> {
    let watch = own_watch(ctx, id).await?;
    ctx.data()
        .store
        .set_watch_enabled(watch.id, watch.guild_id, true)
        .await?;
    ctx.say(format!(
        "Watch #{} ({}) is active again.",
        watch.id,
        watch.label()
    ))
    .await?;
    Ok(())
}

/// Sets the limits of a watch. Limits left out are removed.
#[poise::command(slash_command, ephemeral, rename = "limit")]
pub async fn watch_limit(
    ctx: Context<'_>,
    #[description = "The watch to limit"]
    #[autocomplete = "watch_choices"]
    id: i64,
    #[description = "Highest price in yen, e.g. 3000000"] max_price: Option<u64>,
    #[description = "Earliest model year"] min_year: Option<i16>,
    #[description = "Latest model year"] max_year: Option<i16>,
    #[description = "Highest mileage in kilometres"] max_mileage: Option<u32>,
) -> Result<(), BoxError> {
    let watch = own_watch(ctx, id).await?;
    if matches!((min_year, max_year), (Some(min), Some(max)) if min > max) {
        return Err(Refusal("The earliest year must not be after the latest year.".into()).into());
    }
    let filters = crate::store::Filters {
        min_year,
        max_year,
        max_price_jpy: max_price,
        max_mileage_km: max_mileage,
    };
    ctx.data()
        .store
        .set_watch_filters(watch.id, watch.guild_id, &filters)
        .await?;
    let limits = limits(&filters);
    ctx.say(if limits.is_empty() {
        format!("Watch #{} ({}) has no limits.", watch.id, watch.label())
    } else {
        format!(
            "Watch #{} ({}) now has limits{}.",
            watch.id,
            watch.label(),
            limits
        )
    })
    .await?;
    Ok(())
}

/// Shows one watch in detail.
#[poise::command(slash_command, ephemeral, rename = "show")]
pub async fn watch_show(
    ctx: Context<'_>,
    #[description = "The watch to show"]
    #[autocomplete = "watch_choices"]
    id: i64,
) -> Result<(), BoxError> {
    let data = ctx.data();
    let watch = own_watch(ctx, id).await?;
    let settings = data.store.guild_settings(watch.guild_id).await?;
    let sites: Vec<String> =
        crate::discord::wizard::sites_for(&ids_of(data, &watch), &data.sources())
            .iter()
            .map(ToString::to_string)
            .collect();
    let mut text = format!(
        "**Watch #{}: {}**\n{}{}\nMatches so far: {}\nCreated <t:{}:R>",
        watch.id,
        watch.label(),
        if watch.enabled { "Active" } else { "Paused" },
        limits(&watch.filters),
        watch.match_count,
        watch.created_at.timestamp()
    );
    let _ = write!(
        text,
        "\nChecked on: {}",
        if sites.is_empty() {
            "no enabled site".to_string()
        } else {
            list(&sites)
        }
    );
    let _ = write!(
        text,
        "\nAlerts go to {} and ping {}.",
        settings.alert_channel_id.map_or(
            "no channel yet (set one with /config channel)".to_string(),
            |id| format!("<#{id}>")
        ),
        settings
            .default_role_id
            .map_or("no role".to_string(), |id| format!("<@&{id}>"))
    );
    ctx.say(text).await?;
    Ok(())
}

/// The site identifiers of what a watch covers.
fn ids_of(
    data: &std::sync::Arc<App>,
    watch: &crate::store::Watch,
) -> std::collections::BTreeMap<String, String> {
    if watch.model_id == ANY_MODEL {
        data.catalog
            .make(&watch.make_id)
            .map(|make| make.source_ids.clone())
            .unwrap_or_default()
    } else {
        data.catalog
            .model(&watch.make_id, &watch.model_id)
            .map(|(_, model)| model.source_ids.clone())
            .unwrap_or_default()
    }
}

// ---------------------------------------------------------------------------
// Test alert, status, manual check

/// Posts a sample alert so you can check the channel, role and message.
#[poise::command(slash_command, guild_only, rename = "test-alert")]
pub async fn test_alert(ctx: Context<'_>) -> Result<(), BoxError> {
    let data = ctx.data();
    let guild = guild(ctx)?;
    let settings = data.store.guild_settings(guild).await?;
    let watch = crate::store::Watch {
        id: 0,
        guild_id: guild,
        make_id: "toyota".into(),
        model_id: "supra".into(),
        make_name: "Toyota".into(),
        model_name: "Supra".into(),
        role_id: None,
        message: None,
        filters: Default::default(),
        enabled: true,
        created_by: ctx.author().id.get(),
        created_at: chrono::Utc::now(),
        last_match_at: None,
        match_count: 0,
    };
    let Some(alert) = crate::alert::build(&watch, &settings, &crate::alert::sample_listing())
    else {
        return Err(Refusal(
            "This server has no alert channel yet. Set one with `/config channel`.".into(),
        )
        .into());
    };
    match data.notifier.post(&alert).await {
        Ok(()) => {
            ctx.say(format!("Sent a sample alert to <#{}>.", alert.channel_id))
                .await?;
        }
        Err(crate::scanner::SendError::ChannelUnavailable) => {
            return Err(Refusal(format!(
                "Discord did not let the bot post in <#{}>. Check that the channel exists and that the bot may send messages and embed links there.",
                alert.channel_id
            ))
            .into());
        }
        Err(crate::scanner::SendError::Other(message)) => {
            return Err(Refusal(format!("The alert could not be sent: {message}")).into());
        }
    }
    Ok(())
}

/// Shows how the last checks of each site went.
#[poise::command(slash_command, ephemeral)]
pub async fn status(ctx: Context<'_>) -> Result<(), BoxError> {
    let data = ctx.data();
    let sources = data.sources();
    let mut text = String::from("**Sites**\n");
    if sources.is_empty() {
        text.push_str("No site is enabled. Edit `config.toml` and restart the bot.\n");
    }
    let health = data.store.source_health().await?;
    let watches = data.store.enabled_watches().await?;
    for source in &sources {
        let entry = health.iter().find(|entry| entry.source == *source);
        let line = match entry {
            None => "not checked yet".to_string(),
            Some(entry) if entry.consecutive_failures > 0 => format!(
                "**failing** ({} in a row): {}",
                entry.consecutive_failures,
                entry.last_error.as_deref().unwrap_or("unknown error")
            ),
            Some(entry) => format!(
                "ok, last check {} — {} listings seen",
                entry
                    .last_success_at
                    .map(|at| format!("<t:{}:R>", at.timestamp()))
                    .unwrap_or_else(|| "never".to_string()),
                entry.last_listing_count.unwrap_or(0)
            ),
        };
        let _ = writeln!(text, "**{}**: {}", source, line);
    }
    let next = data.scanner.time_until_next_visit();
    let _ = write!(
        text,
        "\n**Watches:** {} active. Next check {}.",
        watches.len(),
        if next.is_zero() {
            "due now".to_string()
        } else {
            format!("in about {}", crate::config::format_duration(next))
        }
    );
    ctx.say(text).await?;
    Ok(())
}

/// Checks every site now (admins only).
#[poise::command(
    slash_command,
    guild_only,
    rename = "scan",
    default_member_permissions = "MANAGE_GUILD",
    required_permissions = "MANAGE_GUILD"
)]
pub async fn scan_now(ctx: Context<'_>) -> Result<(), BoxError> {
    let data = ctx.data();
    if data.sources().is_empty() {
        return Err(
            Refusal("No site is enabled. Edit `config.toml` and restart the bot.".into()).into(),
        );
    }
    ctx.defer_or_broadcast().await?;
    let report = data.scanner.scan().await;
    let mut text = String::from("**Check finished**\n");
    for (source, result) in report {
        let _ = writeln!(
            text,
            "**{}**: {}",
            source,
            match &result.error {
                Some(error) => format!("failed: {error}"),
                None => format!(
                    "{} searches, {} listings, {} new, {} alert{}",
                    result.searches,
                    result.listings_seen,
                    result.new_listings,
                    result.alerts,
                    if result.alerts == 1 { "" } else { "s" }
                ),
            }
        );
    }
    ctx.say(text).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Shared helpers

fn guild(ctx: Context<'_>) -> Result<u64, BoxError> {
    ctx.guild_id()
        .map(|id| id.get())
        .ok_or_else(|| Refusal("This command can only be used inside a server.".into()).into())
}

fn list<T: std::fmt::Display>(items: &[T]) -> String {
    items
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Renders a step of the watch flow.
pub(super) fn wizard_view(step: &Step, app: &App) -> Result<View, String> {
    wizard::show(step, &app.catalog, &app.sources()).map_err(|problem| problem.to_string())
}

/// The list's page buttons carry the page number in their ID.
pub(super) fn list_page(custom_id: &str) -> Option<usize> {
    custom_id.strip_prefix(LIST_PREFIX)?.parse().ok()
}

/// The flow's buttons start with the wizard's prefix.
pub(super) fn is_wizard(custom_id: &str) -> bool {
    custom_id.starts_with(PREFIX)
}

/// Reads the first value chosen in a dropdown.
pub(super) fn chosen(interaction: &serenity::ComponentInteraction) -> Option<String> {
    match &interaction.data.kind {
        serenity::model::application::ComponentInteractionDataKind::StringSelect { values } => {
            values.first().cloned()
        }
        _ => None,
    }
}

/// A dropdown reply that keeps only the wizard's components.
pub(super) fn reply(view: &View) -> serenity::CreateInteractionResponse {
    serenity::CreateInteractionResponse::UpdateMessage(
        serenity::CreateInteractionResponseMessage::new()
            .content(&view.content)
            .components(view.rows.clone()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// Discord's rule for command and option names: 1 to 32 characters of
    /// lower-case letters, digits, `-` or `_`, in any script. Spaces are not
    /// allowed, and Discord refuses the whole set of commands over one bad name.
    fn name_problem(name: &str) -> Option<String> {
        let count = name.chars().count();
        if !(1..=32).contains(&count) {
            return Some(format!("`{name}` has {count} characters"));
        }
        let bad = name
            .chars()
            .find(|c| !(c.is_lowercase() || c.is_ascii_digit() || *c == '-' || *c == '_'));
        bad.map(|c| format!("`{name}` contains `{c}`"))
    }

    fn check_options(prefix: &str, options: &Value, problems: &mut Vec<String>) {
        for option in options.as_array().unwrap_or(&Vec::new()) {
            let name = option["name"].as_str().unwrap_or_default();
            if let Some(problem) = name_problem(name) {
                problems.push(format!("{prefix}: {problem}"));
            }
            let description = option["description"].as_str().unwrap_or_default();
            if description.is_empty() || description.chars().count() > 100 {
                problems.push(format!(
                    "{prefix}: option `{name}` needs a description of at most 100 characters"
                ));
            }
            check_options(&format!("{prefix} {name}"), &option["options"], problems);
        }
    }

    #[test]
    fn every_command_and_option_name_follows_discords_rule() {
        let sent_to_discord = poise::builtins::create_application_commands(&commands());
        let json = serde_json::to_value(&sent_to_discord).expect("serialises");
        let mut problems = Vec::new();
        for command in json.as_array().expect("commands") {
            let name = command["name"].as_str().unwrap_or_default();
            if let Some(problem) = name_problem(name) {
                problems.push(problem);
            }
            check_options(name, &command["options"], &mut problems);
        }
        assert!(problems.is_empty(), "{problems:#?}");
        assert_eq!(
            sent_to_discord.len(),
            6,
            "help, config, watch, test-alert, status and scan"
        );
    }
}
