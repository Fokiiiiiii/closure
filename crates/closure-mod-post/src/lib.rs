//! Sends the posts scheduled in the dashboard when their time comes.
//!
//! Each post is kept as a job of this module and sent when due.
//! A post that can never be sent is dropped with a log line; other failures are retried.
//!
//! A failure can come after Discord has made the message (the answer was lost), so before a new
//! post is sent again the channel is read for it: a post the bot already made is not sent twice.

use closure_core::action::{Action, MessageCursor, Outcome};
use closure_core::error::DiscordError;
use closure_core::event::{ChannelId, MessageId};
use closure_core::message::MessageSpec;
use closure_sdk::{CoreError, JobCx, Locale, ModuleBuilder, ModuleError, SdkModule};
use serde::Deserialize;
use std::time::Duration;

const EN: &str = include_str!("../locales/en.ftl");
const JA: &str = include_str!("../locales/ja.ftl");
const SEND: &str = "send";
/// How long a try is remembered: a job is not retried for longer than this.
const SENDING_FOR: Duration = Duration::from_hours(7 * 24);
/// How many of the newest messages after a failed try are read for the post.
const LOOK_BACK: u16 = 50;
const DISCORD_EPOCH_MS: i64 = 1_420_070_400_000;

#[derive(Deserialize)]
struct Scheduled {
    channel: String,
    #[serde(default)]
    edit: Option<String>,
    message: serde_json::Value,
}

async fn send(cx: JobCx) -> Result<(), ModuleError> {
    let job: Scheduled = cx.payload()?;
    let Some(channel) = job
        .channel
        .parse::<u64>()
        .ok()
        .filter(|id| *id > 0)
        .map(ChannelId::new)
    else {
        tracing::warn!(guild = %cx.guild_id(), "a scheduled post has no channel; it is dropped");
        return Ok(());
    };
    let edit = job
        .edit
        .and_then(|id| id.parse::<u64>().ok())
        .filter(|id| *id > 0)
        .map(MessageId::new);
    let parts = serde_json::from_value::<MessageSpec>(job.message)
        .map_err(|error| error.to_string())
        .and_then(|spec| {
            spec.into_post(cx.now(), &str::to_owned)
                .map_err(|error| error.to_string())
        });
    let (content, embeds, components) = match parts {
        Ok(parts) => parts,
        Err(error) => {
            tracing::warn!(guild = %cx.guild_id(), %error, "a scheduled post is invalid; it is dropped");
            return Ok(());
        }
    };
    // An edit is the same however often it is made; a new post is not.
    let sending = format!("sending:{}", cx.id());
    if edit.is_none() {
        let tried = cx
            .store()
            .get::<i64>(&sending)
            .await
            .map_err(|error| ModuleError::other(error.to_string()))?;
        if let Some(tried) = tried
            && already_posted(&cx, channel, tried, content.as_deref(), embeds.len()).await?
        {
            tracing::info!(guild = %cx.guild_id(), "a scheduled post was sent on an earlier try");
            forget(&cx, &sending).await;
            return Ok(());
        }
        cx.store()
            .set_for(&sending, &cx.now(), SENDING_FOR)
            .await
            .map_err(|error| ModuleError::other(error.to_string()))?;
    }
    let result = cx
        .api()
        .execute(Action::PostMessage {
            channel_id: channel,
            message_id: edit,
            reply_to: None,
            files: Vec::new(),
            silent: false,
            content,
            embeds,
            components,
        })
        .await;
    match result {
        Ok(_) => {
            forget(&cx, &sending).await;
            Ok(())
        }
        Err(error) if error.is_retryable() => Err(error.into()),
        Err(
            error
            @ (DiscordError::Forbidden(_) | DiscordError::NotFound | DiscordError::Invalid(_)),
        ) => {
            tracing::warn!(guild = %cx.guild_id(), %error, "a scheduled post cannot be sent; it is dropped");
            forget(&cx, &sending).await;
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

/// Whether the bot made this post in the channel since an earlier try began, at `tried` (Unix
/// seconds). A channel that cannot be read counts as not holding it, except for a passing
/// failure, which is retried.
async fn already_posted(
    cx: &JobCx,
    channel: ChannelId,
    tried: i64,
    content: Option<&str>,
    embeds: usize,
) -> Result<bool, ModuleError> {
    // The snowflake of a moment a little before the try, so a message made then is after it.
    let since = (tried.saturating_sub(5).saturating_mul(1_000) - DISCORD_EPOCH_MS).max(1);
    let since = MessageId::new(u64::try_from(since).unwrap_or(1) << 22);
    let messages = match cx
        .api()
        .execute(Action::GetMessages {
            channel_id: channel,
            cursor: Some(MessageCursor::After(since)),
            limit: LOOK_BACK,
        })
        .await
    {
        Ok(Outcome::Messages(messages)) => messages,
        Ok(_) => return Ok(false),
        Err(error) if error.is_retryable() => return Err(error.into()),
        Err(error) => {
            tracing::warn!(guild = %cx.guild_id(), %error, "the channel of a scheduled post cannot be read");
            return Ok(false);
        }
    };
    let bot = cx.ctx().bot();
    Ok(messages.iter().any(|message| {
        let by_bot = bot.map_or(message.author.bot, |bot| message.author.id == bot);
        by_bot && message.content == content.unwrap_or_default() && message.embeds.len() == embeds
    }))
}

/// Forgets a try; a lost write only costs a read of the channel if the job were ever run again.
async fn forget(cx: &JobCx, sending: &str) {
    if let Err(error) = cx.store().delete(sending).await {
        tracing::warn!(guild = %cx.guild_id(), %error, "a scheduled post could not forget its try");
    }
}

pub fn builder() -> Result<ModuleBuilder, CoreError> {
    Ok(
        ModuleBuilder::new("post", "Scheduled posts", env!("CARGO_PKG_VERSION"))?
            .capability(closure_sdk::Capability::SendMessages)
            .capability(closure_sdk::Capability::Schedule)
            .capability(closure_sdk::Capability::Storage)
            .capability(closure_sdk::Capability::ReadMessages)
            .job(SEND, send)
            .catalog(Locale::En, EN)
            .catalog(Locale::Ja, JA)
            .enabled_by_default(),
    )
}

pub fn module() -> Result<SdkModule, CoreError> {
    builder()?.build()
}

#[cfg(test)]
mod tests;
