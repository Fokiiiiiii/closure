//! A backup of the roles and channels of a server, and a way to bring back what is gone.
//!
//! `/backup create` keeps the roles and channels; a daily run keeps them again unless half of them are gone.
//! The backups before the last one stay for a while, for damage nobody saw in time.
//! `/backup restore` recreates what is missing; existing items are left alone, so it is safe to run twice.
//! The host stops a command after some seconds, so a long restore goes on in a job, a few at a time.
//!
//! Not kept: role and channel order, member roles, member overwrites, threads, webhooks, messages.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::{Duration, Instant};

use closure_core::action::{
    Action, ChannelKind, NewChannel, NewRole, Outcome, OverwriteSpec, OverwriteTarget, Reason,
};
use closure_core::event::{ChannelId, Event, EventKind, RoleId};
use closure_core::module::EventContext;
use closure_core::storage::{Expect, StorageError};
use closure_core::subscription::Flow;
use closure_sdk::{
    Args, Capability, Command, CommandArgs, CommandCx, CoreError, JobCx, Level, ModuleBuilder,
    ModuleError, PermissionSpec, SdkModule, Subscription, UserError, parse_module_config,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use twilight_model::channel::permission_overwrite::PermissionOverwriteType;
use twilight_model::channel::{Channel, ChannelType};
use twilight_model::guild::{Permissions, Role};

const DAILY: &str = "daily";
const META: &str = "meta";
/// Held by whoever is saving or restoring, so that two of them never work on the backup at once.
const LOCK: &str = "lock";
/// Longer than the host lets a command or a job run, so it only outlasts one that was cut off.
const LOCK_FOR: Duration = Duration::from_mins(1);
/// The job that carries a restore on.
const RESTORE: &str = "restore";
/// The restore that is not finished yet.
const RUN: &str = "run";
/// How long a restore that makes nothing more stays unfinished before it is forgotten.
const RUN_FOR: Duration = Duration::from_hours(1);
/// How the last restore ended.
const RESTORED: &str = "restored";
/// How long one command or job goes on making things; the host stops them at ten seconds.
const STEP: Duration = Duration::from_secs(5);
/// What restores have made, one record for each: `now:role:<id in the backup>` holds the new id.
const NOW_ROLE: &str = "now:role:";
const NOW_CHANNEL: &str = "now:channel:";
/// Where a version before kept what a restore had made.
const PROGRESS: &str = "progress";
/// The backups before the last one, by generation.
const OLD: &str = "old:";
/// How many backups are kept besides the last one: a week of daily ones.
const KEEP_OLD: usize = 7;
/// A backup that would hold less than this share of the last one is not taken by itself.
const SHRINK_LIMIT_PERCENT: usize = 50;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Config {
    daily: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self { daily: true }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Meta {
    at: i64,
    roles: Vec<u64>,
    channels: Vec<u64>,
    /// Which save the rows belong to; a save writes a new one and then points here, so a stop in
    /// the middle leaves the last whole backup as it was. 0 is a backup from before.
    #[serde(default)]
    generation: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Progress {
    roles: HashMap<u64, u64>,
    channels: HashMap<u64, u64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SavedRole {
    id: u64,
    name: String,
    color: u32,
    /// The extra colours of a gradient or holographic role; a backup from before has none.
    #[serde(default)]
    secondary_color: Option<u32>,
    #[serde(default)]
    tertiary_color: Option<u32>,
    permissions: u64,
    hoist: bool,
    mentionable: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct SavedOverwrite {
    role: u64,
    allow: u64,
    deny: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct SavedChannel {
    id: u64,
    name: String,
    kind: ChannelKind,
    parent: Option<u64>,
    topic: Option<String>,
    nsfw: bool,
    slowmode: u16,
    overwrites: Vec<SavedOverwrite>,
}

fn stored(error: &closure_core::storage::StorageError) -> ModuleError {
    ModuleError::other(error.to_string())
}

fn role_prefix(generation: u64) -> String {
    if generation == 0 {
        "role:".to_owned()
    } else {
        format!("g{generation}:role:")
    }
}

fn channel_prefix(generation: u64) -> String {
    if generation == 0 {
        "channel:".to_owned()
    } else {
        format!("g{generation}:channel:")
    }
}

fn role_key(generation: u64, id: u64) -> String {
    format!("{}{id}", role_prefix(generation))
}

fn channel_key(generation: u64, id: u64) -> String {
    format!("{}{id}", channel_prefix(generation))
}

/// Every record whose key starts with `prefix`.
async fn all(ctx: &EventContext, prefix: &str) -> Result<Vec<(String, Value)>, ModuleError> {
    const PAGE: usize = 1000;
    let mut found: Vec<(String, Value)> = Vec::new();
    loop {
        let page = match found.last() {
            None => ctx.store().list(prefix, PAGE).await,
            Some((after, _)) => ctx.store().list_after(prefix, after, PAGE).await,
        }
        .map_err(|e| stored(&e))?;
        let more = page.len() == PAGE;
        found.extend(page.into_iter().map(|(key, entry)| (key, entry.value)));
        if !more {
            return Ok(found);
        }
    }
}

fn read<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, ModuleError> {
    serde_json::from_value(value).map_err(|error| ModuleError::other(error.to_string()))
}

/// Takes the right to work on the backup; false when someone else has it.
async fn lock(ctx: &EventContext) -> Result<bool, ModuleError> {
    match ctx
        .store()
        .replace(LOCK, &ctx.now(), Expect::Missing, Some(LOCK_FOR))
        .await
    {
        Ok(_) => Ok(true),
        Err(StorageError::Conflict) => Ok(false),
        Err(error) => Err(stored(&error)),
    }
}

async fn unlock(ctx: &EventContext) {
    if let Err(error) = ctx.store().delete(LOCK).await {
        tracing::warn!(%error, "could not give the backup lock back");
    }
}

fn number(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

fn kind_of(kind: ChannelType) -> Option<ChannelKind> {
    match kind {
        ChannelType::GuildText => Some(ChannelKind::Text),
        ChannelType::GuildVoice => Some(ChannelKind::Voice),
        ChannelType::GuildCategory => Some(ChannelKind::Category),
        ChannelType::GuildAnnouncement => Some(ChannelKind::Announcement),
        ChannelType::GuildForum => Some(ChannelKind::Forum),
        ChannelType::GuildStageVoice => Some(ChannelKind::Stage),
        _ => None,
    }
}

fn saved_role(role: &Role) -> SavedRole {
    SavedRole {
        id: role.id.get(),
        name: role.name.clone(),
        color: role.colors.primary_color,
        secondary_color: role.colors.secondary_color,
        tertiary_color: role.colors.tertiary_color,
        permissions: role.permissions.bits(),
        hoist: role.hoist,
        mentionable: role.mentionable,
    }
}

fn saved_channel(channel: &Channel) -> Option<SavedChannel> {
    let kind = kind_of(channel.kind)?;
    let overwrites = channel
        .permission_overwrites
        .iter()
        .flatten()
        .filter(|overwrite| overwrite.kind == PermissionOverwriteType::Role)
        .map(|overwrite| SavedOverwrite {
            role: overwrite.id.get(),
            allow: overwrite.allow.bits(),
            deny: overwrite.deny.bits(),
        })
        .collect();
    Some(SavedChannel {
        id: channel.id.get(),
        name: channel.name.clone()?,
        kind,
        parent: channel.parent_id.map(twilight_model::id::Id::get),
        topic: channel.topic.clone(),
        nsfw: channel.nsfw.unwrap_or(false),
        slowmode: channel.rate_limit_per_user.unwrap_or(0),
        overwrites,
    })
}

async fn current(ctx: &EventContext) -> Result<(Vec<Role>, Vec<Channel>), ModuleError> {
    let Outcome::Roles(roles) = ctx
        .api
        .execute(Action::ListRoles {
            guild_id: ctx.guild_id,
        })
        .await?
    else {
        return Err(ModuleError::other(
            "the roles of the server are unavailable",
        ));
    };
    let Outcome::Channels(channels) = ctx
        .api
        .execute(Action::ListChannels {
            guild_id: ctx.guild_id,
        })
        .await?
    else {
        return Err(ModuleError::other(
            "the channels of the server are unavailable",
        ));
    };
    Ok((roles, channels))
}

async fn last(ctx: &EventContext) -> Result<Option<Meta>, ModuleError> {
    ctx.store().get(META).await.map_err(|e| stored(&e))
}

/// Every backup there is, the newest first.
async fn kept(ctx: &EventContext) -> Result<Vec<Meta>, ModuleError> {
    let mut backups: Vec<Meta> = last(ctx).await?.into_iter().collect();
    let Some(newest) = backups.first().map(|meta| meta.generation) else {
        return Ok(backups);
    };
    let mut old = Vec::new();
    for (_, value) in all(ctx, OLD).await? {
        old.push(read::<Meta>(value)?);
    }
    // A save that stopped before it was pointed to has named the last backup an old one already.
    old.retain(|meta| meta.generation < newest);
    old.sort_by_key(|meta| std::cmp::Reverse(meta.generation));
    backups.extend(old);
    Ok(backups)
}

async fn pending(ctx: &EventContext) -> Result<Option<Run>, ModuleError> {
    ctx.store().get(RUN).await.map_err(|e| stored(&e))
}

enum Taken {
    Kept(Meta),
    /// The server holds less than half of what the last backup does: it is left as it is.
    Shrank,
    /// A save or a restore is under way.
    Busy,
}

/// Keeps the roles and channels of the server (unless `force` is off and the server shrank).
async fn take(ctx: &EventContext, force: bool) -> Result<Taken, ModuleError> {
    if !lock(ctx).await? {
        return Ok(Taken::Busy);
    }
    let taken = match pending(ctx).await {
        // Half restored, the server is not what a backup should hold.
        Ok(Some(_)) => Ok(Taken::Busy),
        Ok(None) => save(ctx, force).await,
        Err(error) => Err(error),
    };
    unlock(ctx).await;
    taken
}

async fn save(ctx: &EventContext, force: bool) -> Result<Taken, ModuleError> {
    let (roles, channels) = current(ctx).await?;
    // @everyone has the id of the server and always exists; a managed role belongs to a bot.
    let roles: Vec<SavedRole> = roles
        .iter()
        .filter(|role| !role.managed && role.id.get() != ctx.guild_id.get())
        .map(saved_role)
        .collect();
    let channels: Vec<SavedChannel> = channels.iter().filter_map(saved_channel).collect();
    let before = last(ctx).await?;
    if !force && let Some(before) = &before {
        let shrank = |now: usize, then: usize| now * 100 < then * SHRINK_LIMIT_PERCENT;
        if shrank(roles.len(), before.roles.len()) || shrank(channels.len(), before.channels.len())
        {
            tracing::warn!(
                guild = ctx.guild_id.get(),
                "the server shrank by half: the backup is kept as it was"
            );
            return Ok(Taken::Shrank);
        }
    }
    let store = ctx.store();
    let generation = before.as_ref().map_or(0, |before| before.generation) + 1;
    // Rows of a save that stopped before it was pointed to are not part of this one.
    let prefix = format!("g{generation}:");
    for (key, _) in store.list(&prefix, 1000).await.map_err(|e| stored(&e))? {
        store.delete(&key).await.map_err(|e| stored(&e))?;
    }
    for role in &roles {
        store
            .set(&role_key(generation, role.id), role)
            .await
            .map_err(|e| stored(&e))?;
    }
    for channel in &channels {
        store
            .set(&channel_key(generation, channel.id), channel)
            .await
            .map_err(|e| stored(&e))?;
    }
    let meta = Meta {
        at: ctx.now(),
        roles: roles.iter().map(|role| role.id).collect(),
        channels: channels.iter().map(|channel| channel.id).collect(),
        generation,
    };
    if let Some(before) = &before {
        store
            .set(&format!("{OLD}{}", before.generation), before)
            .await
            .map_err(|e| stored(&e))?;
    }
    store.set(META, &meta).await.map_err(|e| stored(&e))?;
    forget(ctx).await?;
    Ok(Taken::Kept(meta))
}

/// Deletes the backups past [`KEEP_OLD`], and what restores have made for them.
async fn forget(ctx: &EventContext) -> Result<(), ModuleError> {
    let store = ctx.store();
    let mut backups = kept(ctx).await?;
    let old = backups.split_off(backups.len().min(KEEP_OLD + 1));
    if old.is_empty() {
        return Ok(());
    }
    for meta in old {
        for prefix in [
            role_prefix(meta.generation),
            channel_prefix(meta.generation),
        ] {
            for (key, _) in all(ctx, &prefix).await? {
                store.delete(&key).await.map_err(|e| stored(&e))?;
            }
        }
        store
            .delete(&format!("{OLD}{}", meta.generation))
            .await
            .map_err(|e| stored(&e))?;
    }
    let made = Made::read(ctx).await?;
    for (prefix, made, named) in [
        (
            NOW_ROLE,
            &made.roles,
            backups.iter().flat_map(|meta| &meta.roles).collect(),
        ),
        (
            NOW_CHANNEL,
            &made.channels,
            backups
                .iter()
                .flat_map(|meta| &meta.channels)
                .collect::<Vec<_>>(),
        ),
    ] {
        let mut needed = HashSet::new();
        for id in named {
            let mut id = *id;
            while needed.insert(id)
                && let Some(now) = made.get(&id)
            {
                id = *now;
            }
        }
        for id in made.keys().filter(|id| !needed.contains(id)) {
            store
                .delete(&format!("{prefix}{id}"))
                .await
                .map_err(|e| stored(&e))?;
        }
    }
    Ok(())
}

/// What restores have made: the new id of each role and channel, by the id it had.
#[derive(Debug, Default)]
struct Made {
    roles: HashMap<u64, u64>,
    channels: HashMap<u64, u64>,
}

impl Made {
    async fn read(ctx: &EventContext) -> Result<Self, ModuleError> {
        let store = ctx.store();
        if let Some(progress) = store
            .get::<Progress>(PROGRESS)
            .await
            .map_err(|e| stored(&e))?
        {
            for (prefix, made) in [(NOW_ROLE, progress.roles), (NOW_CHANNEL, progress.channels)] {
                for (id, now) in made {
                    store
                        .set(&format!("{prefix}{id}"), &now)
                        .await
                        .map_err(|e| stored(&e))?;
                }
            }
            store.delete(PROGRESS).await.map_err(|e| stored(&e))?;
        }
        let mut made = Self::default();
        for (prefix, ids) in [
            (NOW_ROLE, &mut made.roles),
            (NOW_CHANNEL, &mut made.channels),
        ] {
            for (key, value) in all(ctx, prefix).await? {
                if let Some(id) = key.strip_prefix(prefix).and_then(|id| id.parse().ok()) {
                    ids.insert(id, read(value)?);
                }
            }
        }
        Ok(made)
    }
}

/// The id everything of the backup has in the server now: its own when it is there, or that of
/// what a restore made for it, which may have been made again since.
fn found(have: &HashSet<u64>, made: &HashMap<u64, u64>) -> HashMap<u64, u64> {
    let mut found: HashMap<u64, u64> = have.iter().map(|id| (*id, *id)).collect();
    for id in made.keys() {
        let (mut now, mut seen) = (*id, HashSet::new());
        while !have.contains(&now) && seen.insert(now) {
            let Some(next) = made.get(&now) else { break };
            now = *next;
        }
        if have.contains(&now) {
            found.insert(*id, now);
        }
    }
    found
}

/// A restore under way: written down after everything it makes, so that a stop at any point leaves
/// one that can be carried on.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Run {
    /// The backup it brings back.
    generation: u64,
    reason: String,
    roles: usize,
    channels: usize,
    /// What could not be made; it is left for the next restore.
    failed_roles: BTreeSet<u64>,
    failed_channels: BTreeSet<u64>,
}

/// How a restore ended.
#[derive(Debug, Serialize, Deserialize)]
struct Ended {
    at: i64,
    roles: usize,
    channels: usize,
    failed: usize,
}

/// One go at a restore: as much as can be made before the host would stop it.
struct Step<'a> {
    ctx: &'a EventContext,
    run: &'a mut Run,
    until: Instant,
    /// Something was tried, so that every step gets the restore further.
    tried: bool,
}

impl Step<'_> {
    fn is_over(&self) -> bool {
        self.tried && Instant::now() >= self.until
    }

    /// Writes down what was tried, and keeps the lock while things are being made.
    async fn note(&mut self, made: Option<(&str, u64, u64)>) -> Result<(), ModuleError> {
        self.tried = true;
        let store = self.ctx.store();
        if let Some((prefix, id, now)) = made {
            store
                .set(&format!("{prefix}{id}"), &now)
                .await
                .map_err(|e| stored(&e))?;
        }
        store
            .set_for(RUN, &self.run, RUN_FOR)
            .await
            .map_err(|e| stored(&e))?;
        store
            .set_for(LOCK, &self.ctx.now(), LOCK_FOR)
            .await
            .map_err(|e| stored(&e))
    }

    /// Creates the roles of the backup the server lacks; false when there was no time for all.
    async fn roles(
        &mut self,
        meta: &Meta,
        now_role: &mut HashMap<u64, u64>,
    ) -> Result<bool, ModuleError> {
        let mut rows = HashMap::new();
        for (_, value) in all(self.ctx, &role_prefix(meta.generation)).await? {
            let saved: SavedRole = read(value)?;
            rows.insert(saved.id, saved);
        }
        for id in &meta.roles {
            if now_role.contains_key(id) || self.run.failed_roles.contains(id) {
                continue;
            }
            let Some(saved) = rows.remove(id) else {
                // The backup names this role but its row is gone: counted, not skipped.
                self.run.failed_roles.insert(*id);
                continue;
            };
            if self.is_over() {
                return Ok(false);
            }
            let created = self
                .ctx
                .api
                .execute(Action::CreateRole {
                    guild_id: self.ctx.guild_id,
                    spec: NewRole {
                        name: saved.name,
                        color: saved.color,
                        secondary_color: saved.secondary_color,
                        tertiary_color: saved.tertiary_color,
                        permissions: Permissions::from_bits_truncate(saved.permissions),
                        hoist: saved.hoist,
                        mentionable: saved.mentionable,
                    },
                    reason: Reason::truncated(&self.run.reason),
                })
                .await;
            if let Ok(Outcome::Role(role)) = created {
                now_role.insert(*id, role.id.get());
                self.run.roles += 1;
                self.note(Some((NOW_ROLE, *id, role.id.get()))).await?;
            } else {
                tracing::warn!(outcome = ?created, "could not create a role again");
                self.run.failed_roles.insert(*id);
                self.note(None).await?;
            }
        }
        Ok(true)
    }

    /// Creates the channels of the backup the server lacks; false when there was no time for all.
    async fn channels(
        &mut self,
        meta: &Meta,
        now_role: &HashMap<u64, u64>,
        now_channel: &mut HashMap<u64, u64>,
    ) -> Result<bool, ModuleError> {
        let mut rows = HashMap::new();
        for (_, value) in all(self.ctx, &channel_prefix(meta.generation)).await? {
            let saved: SavedChannel = read(value)?;
            rows.insert(saved.id, saved);
        }
        let mut missing = Vec::new();
        for id in &meta.channels {
            if now_channel.contains_key(id) || self.run.failed_channels.contains(id) {
                continue;
            }
            match rows.remove(id) {
                Some(saved) => missing.push(saved),
                None => {
                    self.run.failed_channels.insert(*id);
                }
            }
        }
        // Categories first, so that what they hold can be put in them.
        missing.sort_by_key(|channel| channel.kind != ChannelKind::Category);
        for saved in missing {
            // A channel whose category is in the backup but could not be made waits for the next
            // restore, so that it is not made at the top and left there. Made without its
            // overwrite, the channel would keep it missing, so it waits for its roles too.
            let waits = saved.parent.is_some_and(|parent| {
                meta.channels.contains(&parent) && !now_channel.contains_key(&parent)
            }) || saved.overwrites.iter().any(|overwrite| {
                meta.roles.contains(&overwrite.role) && !now_role.contains_key(&overwrite.role)
            });
            if waits {
                self.run.failed_channels.insert(saved.id);
                continue;
            }
            if self.is_over() {
                return Ok(false);
            }
            let id = saved.id;
            let created = self
                .ctx
                .api
                .execute(Action::CreateChannel {
                    guild_id: self.ctx.guild_id,
                    spec: new_channel(self.ctx, saved, now_role, now_channel),
                    reason: Reason::truncated(&self.run.reason),
                })
                .await;
            if let Ok(Outcome::Channel(channel)) = created {
                now_channel.insert(id, channel.id.get());
                self.run.channels += 1;
                self.note(Some((NOW_CHANNEL, id, channel.id.get()))).await?;
            } else {
                tracing::warn!(outcome = ?created, "could not create a channel again");
                self.run.failed_channels.insert(id);
                self.note(None).await?;
            }
        }
        Ok(true)
    }
}

fn new_channel(
    ctx: &EventContext,
    saved: SavedChannel,
    now_role: &HashMap<u64, u64>,
    now_channel: &HashMap<u64, u64>,
) -> NewChannel {
    let overwrites = saved
        .overwrites
        .iter()
        .filter_map(|overwrite| {
            let role = if overwrite.role == ctx.guild_id.get() {
                overwrite.role
            } else {
                *now_role.get(&overwrite.role)?
            };
            Some(OverwriteSpec {
                target: OverwriteTarget::Role(RoleId::new_checked(role)?),
                allow: Permissions::from_bits_truncate(overwrite.allow),
                deny: Permissions::from_bits_truncate(overwrite.deny),
            })
        })
        .collect();
    NewChannel {
        name: saved.name,
        kind: saved.kind,
        parent_id: saved
            .parent
            .and_then(|parent| now_channel.get(&parent))
            .and_then(|parent| ChannelId::new_checked(*parent)),
        topic: saved.topic,
        nsfw: saved.nsfw,
        slowmode_seconds: saved.slowmode,
        overwrites,
    }
}

/// Makes what is missing, as far as one step gets; false when there is more to do.
async fn step(ctx: &EventContext, run: &mut Run) -> Result<bool, ModuleError> {
    #[cfg(test)]
    let length = race::STEP.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let length = STEP;
    let until = Instant::now() + length;
    let Some(meta) = kept(ctx)
        .await?
        .into_iter()
        .find(|meta| meta.generation == run.generation)
    else {
        return Ok(true);
    };
    #[cfg(test)]
    race::pause().await;
    let (roles, channels) = current(ctx).await?;
    let made = Made::read(ctx).await?;
    let mut now_role = found(
        &roles.iter().map(|role| role.id.get()).collect(),
        &made.roles,
    );
    let mut now_channel = found(
        &channels.iter().map(|channel| channel.id.get()).collect(),
        &made.channels,
    );
    let mut step = Step {
        ctx,
        run,
        until,
        tried: false,
    };
    Ok(step.roles(&meta, &mut now_role).await?
        && step.channels(&meta, &now_role, &mut now_channel).await?)
}

async fn carry_on_in(ctx: &EventContext, delay: Duration) -> Result<(), ModuleError> {
    ctx.scheduler()
        .job(RESTORE, &json!({}))
        .map_err(|error| ModuleError::other(error.to_string()))?
        .key(RESTORE)
        .after(delay)
        .await
        .map_err(|error| ModuleError::other(error.to_string()))
}

/// Takes the restore a step further; how it ended, or `None` when a job carries it on.
/// The lock is held, so no save replaces the backup and no other restore makes the same things.
async fn work(ctx: &EventContext, mut run: Run) -> Result<Option<Ended>, ModuleError> {
    // Booked before anything is made: the host may stop this at any point.
    carry_on_in(ctx, LOCK_FOR + Duration::from_secs(5)).await?;
    if !step(ctx, &mut run).await? {
        carry_on_in(ctx, Duration::from_secs(1)).await?;
        return Ok(None);
    }
    let ended = Ended {
        at: ctx.now(),
        roles: run.roles,
        channels: run.channels,
        failed: run.failed_roles.len() + run.failed_channels.len(),
    };
    ctx.store()
        .set(RESTORED, &ended)
        .await
        .map_err(|e| stored(&e))?;
    stop(ctx).await?;
    Ok(Some(ended))
}

/// Forgets the restore under way; what it made stays known.
async fn stop(ctx: &EventContext) -> Result<(), ModuleError> {
    ctx.store().delete(RUN).await.map_err(|e| stored(&e))?;
    ctx.scheduler()
        .cancel(RESTORE)
        .await
        .map_err(|error| ModuleError::other(error.to_string()))?;
    Ok(())
}

/// The job that carries a restore on.
async fn resume(cx: JobCx) -> Result<(), ModuleError> {
    let ctx = cx.ctx();
    if pending(ctx).await?.is_none() {
        return Ok(());
    }
    if !lock(ctx).await? {
        return carry_on_in(ctx, Duration::from_secs(30)).await;
    }
    // Read under the lock: it may have come further, or to its end, meanwhile.
    let worked = match pending(ctx).await {
        Ok(Some(run)) => work(ctx, run).await.map(drop),
        Ok(None) => Ok(()),
        Err(error) => Err(error),
    };
    unlock(ctx).await;
    worked
}

fn failure(error: &ModuleError) -> UserError {
    tracing::warn!(%error, "backup failed");
    UserError::message("backup-failed")
}

async fn create(cx: CommandCx, (): ()) -> Result<(), UserError> {
    cx.defer(true).await?;
    let meta = match take(cx.ctx(), true)
        .await
        .map_err(|error| failure(&error))?
    {
        Taken::Kept(meta) => meta,
        Taken::Busy => return cx.reply_private_t("backup-busy", &Args::new()).await,
        Taken::Shrank => Meta::default(),
    };
    cx.reply_private_t(
        "backup-created",
        &Args::new()
            .with("roles", number(meta.roles.len()))
            .with("channels", number(meta.channels.len())),
    )
    .await
}

async fn info(cx: CommandCx, (): ()) -> Result<(), UserError> {
    let ctx = cx.ctx();
    let backups = kept(ctx).await.map_err(|error| failure(&error))?;
    let holds = |meta: &Meta| {
        Args::new()
            .with("when", format!("<t:{}:f>", meta.at))
            .with("roles", number(meta.roles.len()))
            .with("channels", number(meta.channels.len()))
    };
    let Some((newest, old)) = backups.split_first() else {
        return cx.reply_private_t("backup-none", &Args::new()).await;
    };
    let mut lines = vec![cx.t("backup-info", &holds(newest))];
    if !old.is_empty() {
        lines.push(cx.t("backup-older", &Args::new()));
        for (index, meta) in old.iter().enumerate() {
            lines.push(cx.t(
                "backup-older-line",
                &holds(meta).with("number", number(index + 2)),
            ));
        }
    }
    if pending(ctx)
        .await
        .map_err(|error| failure(&error))?
        .is_some()
    {
        lines.push(cx.t("backup-restoring", &Args::new()));
    } else if let Some(ended) = ctx
        .store()
        .get::<Ended>(RESTORED)
        .await
        .map_err(|error| failure(&stored(&error)))?
    {
        lines.push(cx.t(
            "backup-last-restore",
            &ended.args().with("when", format!("<t:{}:f>", ended.at)),
        ));
    }
    cx.reply_private(lines.join("\n")).await
}

impl Ended {
    fn args(&self) -> Args {
        Args::new()
            .with("roles", number(self.roles))
            .with("channels", number(self.channels))
            .with("failed", number(self.failed))
    }
}

#[derive(CommandArgs)]
struct RestoreArgs {
    /// Which backup, by its number in /backup info; the newest when left out
    #[arg(min = 1, max = 8)]
    backup: Option<i64>,
}

async fn restore_command(cx: CommandCx, args: RestoreArgs) -> Result<(), UserError> {
    cx.defer(true).await?;
    let ctx = cx.ctx();
    if !lock(ctx).await.map_err(|error| failure(&error))? {
        return cx.reply_private_t("backup-busy", &Args::new()).await;
    }
    let outcome = restore_under_lock(&cx, args.backup).await;
    if outcome.is_err()
        && let Err(error) = stop(ctx).await
    {
        tracing::warn!(%error, "could not forget the restore that failed");
    }
    unlock(ctx).await;
    let (key, args) = outcome.map_err(|error| failure(&error))?;
    cx.reply_private_t(key, &args).await
}

async fn restore_under_lock(
    cx: &CommandCx,
    number: Option<i64>,
) -> Result<(&'static str, Args), ModuleError> {
    let ctx = cx.ctx();
    let backups = kept(ctx).await?;
    if backups.is_empty() {
        return Ok(("backup-none", Args::new()));
    }
    let index = usize::try_from(number.unwrap_or(1).max(1) - 1).unwrap_or(usize::MAX);
    let Some(meta) = backups.get(index) else {
        return Ok(("backup-unknown", Args::new()));
    };
    // One that was cut off is carried on, and tries again what it could not make.
    let mut run = match pending(ctx).await? {
        Some(run) if number.is_none() || run.generation == meta.generation => run,
        _ => Run {
            generation: meta.generation,
            ..Run::default()
        },
    };
    run.reason = cx.t("backup-reason", &Args::new());
    run.failed_roles.clear();
    run.failed_channels.clear();
    ctx.store()
        .set_for(RUN, &run, RUN_FOR)
        .await
        .map_err(|e| stored(&e))?;
    Ok(match work(ctx, run).await? {
        Some(ended) => ("backup-restored", ended.args()),
        None => ("backup-restoring", Args::new()),
    })
}

/// The server came up, or its settings changed: the daily backup is set going, if it is not already.
async fn available(ctx: EventContext, event: Event) -> Result<Flow, ModuleError> {
    if !matches!(
        event,
        Event::GuildAvailable { .. } | Event::ConfigChanged { .. }
    ) {
        return Ok(Flow::Continue);
    }
    let config: Config = parse_module_config(&ctx)?;
    if config.daily {
        ctx.scheduler()
            .job(DAILY, &json!({}))
            .map_err(|error| ModuleError::other(error.to_string()))?
            .key(DAILY)
            .if_absent()
            .every(Duration::from_hours(24), Duration::from_mins(10))
            .await
            .map_err(|error| ModuleError::other(error.to_string()))?;
    }
    Ok(Flow::Continue)
}

async fn daily(cx: JobCx) -> Result<(), ModuleError> {
    let ctx = cx.ctx();
    let config: Config = parse_module_config(ctx)?;
    if config.daily {
        take(ctx, false).await?;
    }
    Ok(())
}

/// The module before it is built, so that tests can run it on the SDK's pretend Discord.
pub fn builder() -> Result<ModuleBuilder, CoreError> {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "daily": {
                "type": "boolean",
                "description": "config-backup-daily",
                "x-ui": { "level": "basic" }
            }
        }
    });
    Ok(
        ModuleBuilder::new("backup", "Backup", env!("CARGO_PKG_VERSION"))?
            .capability(Capability::ReadGuild)
            .capability(Capability::ManageRoles)
            .capability(Capability::ManageChannels)
            .capability(Capability::Storage)
            .capability(Capability::Schedule)
            .permission(PermissionSpec::new(
                "backup.manage",
                Level::ADMIN,
                "permission-backup-manage",
            )?)
            .config(schema, json!({ "daily": true }))
            .on(Subscription::new(EventKind::GuildAvailable), available)
            .on(Subscription::new(EventKind::ConfigChanged), available)
            .job(DAILY, daily)
            .job(RESTORE, resume)
            .group(
                "backup",
                [
                    Command::<()>::new("create")
                        .requires("backup.manage")
                        .handler(create),
                    Command::<()>::new("info")
                        .requires("backup.manage")
                        .handler(info),
                    Command::<RestoreArgs>::new("restore")
                        .requires("backup.manage")
                        .handler(restore_command),
                ],
            )
            .catalogs(closure_core::catalogs!()),
    )
}

pub fn module() -> Result<SdkModule, CoreError> {
    builder()?.build()
}

#[cfg(test)]
mod tests;

/// Lets a test run a save after the restore has read the backup; thread-local, one test per thread.
#[cfg(test)]
mod race {
    use std::cell::RefCell;
    use std::sync::Arc;

    use tokio::sync::Notify;

    thread_local! {
        pub(crate) static STEP: std::cell::Cell<std::time::Duration> = const { std::cell::Cell::new(super::STEP) };
        pub(crate) static PAUSE: RefCell<Option<(Arc<Notify>, Arc<Notify>)>> = const { RefCell::new(None) };
    }

    pub(crate) async fn pause() {
        let hook = PAUSE.with(|pause| pause.borrow_mut().take());
        if let Some((reached, go)) = hook {
            reached.notify_one();
            go.notified().await;
        }
    }
}
