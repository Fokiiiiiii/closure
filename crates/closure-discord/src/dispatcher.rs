//! Delivers events to modules.
//!
//! - Each guild has up to `concurrency` *lanes*. An event goes to the lane of the channel, user
//!   or role it concerns, so everything about one channel (a message and its later deletion) is
//!   handled in order while unrelated activity runs in parallel.
//! - Lanes have bounded queues; when one is full the event is dropped and counted rather than
//!   letting memory grow behind a slow module.
//! - Every module call runs in its own task with a timeout; a panic or a hang costs only that
//!   call, and a module that keeps failing in a guild is skipped for a while (circuit breaker).

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use async_trait::async_trait;
use closure_core::action::{Action, InteractionReply, MentionPolicy, Outcome, Reason};
use closure_core::capability::{Capability, CapabilitySet};
use closure_core::cases::{Case, CaseBackend, CaseError, Cases, MemoryCases, NewCase};
use closure_core::client::{ApiClient, DiscordApi};
use closure_core::error::ModuleError;
use closure_core::event::{
    AutocompleteInvocation, ChannelId, CommandInvocation, ComponentInvocation, ContextTarget,
    Event, GuildId, InteractionRef, InteractionToken, MessageId, MessageInfo, ModalSubmission,
    UserId,
};
use closure_core::history::{HistoryBackend, MemoryHistory, MessageHistory};
use closure_core::integration_secrets::IntegrationSecretService;
use closure_core::interaction::{
    DirectMessageComponentRoute, DirectMessageComponentRoutes, InteractionGuilds,
    InteractionLimits, Recorded,
};
use closure_core::latency::GatewayLatency;
use closure_core::locale::{Args, Locale, Translator};
use closure_core::module::{
    CommandSpec, ContextKind, DashboardActionError, DashboardActionRequest, DashboardActionResult,
    DashboardPublicScope, DashboardScope, DynamicCommandAlias, DynamicCommandChangeError,
    EventContext, Module, ModuleId,
};
use closure_core::permission::Actor;
use closure_core::registry::ModuleRegistry;
use closure_core::schedule::{MemoryScheduler, ScheduledJob, Scheduler, SchedulerBackend};
use closure_core::settings::{ModuleSettings, SettingsProvider};
use closure_core::storage::{MemoryStorage, StorageBackend, Store};
use closure_core::subscription::Flow;
use closure_core::throttle::LogGate;
use closure_i18n::{CORE_NAMESPACE, user_message};
use dashmap::DashMap;
use dashmap::mapref::entry::Entry;
use futures_util::FutureExt;
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use twilight_model::guild::Permissions;
use twilight_model::id::Id;

use crate::breaker::{Breaker, BreakerConfig, Ticket};
use crate::notice;
use crate::text_commands::{NOTICE_LIFETIME, Reader, Reading, TextCommandApi};

/// Most usage lines answered at once; a usage line costs a Discord call, so past this an answer is dropped rather than queued, and a flood cannot spawn a task for each.
const MAX_USAGE_REPLIES: usize = 16;

/// Most notices about text commands shown at once.
const MAX_NOTICES: usize = 16;

const HARD_STOP_WAIT: Duration = Duration::from_secs(2);

/// How long an aborted module task gets to stop; shorter than [`HARD_STOP_WAIT`], so a blocked thread is reported by the lane before `shutdown` gives up.
const TASK_STOP_WAIT: Duration = Duration::from_secs(1);

/// How long the dispatcher waits for a reply to a user before giving up on it.
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

/// How far apart the full-queue messages are; a raid fills the queue for as long as it lasts, and each dropped event would otherwise log a line.
const QUEUE_FULL_LOG_EVERY: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub struct DispatcherConfig {
    pub breaker: BreakerConfig,
    /// A guild with nothing pending for this long releases its lanes.
    pub idle_after: Duration,
    /// How often idle guilds are looked for.
    pub reap_every: Duration,
    /// How many interactions may be waiting for an answer; see [`InteractionLimits`].
    pub interaction_limits: InteractionLimits,
    /// The bot's own user id (application id), given to every module call; `None` when unknown, as in tests that do not need it.
    pub bot_id: Option<UserId>,
    /// The gateway's heartbeat round trips, given to every module call; the gateway writes into the same value.
    pub gateway_latency: Arc<GatewayLatency>,
    /// The guilds whose scheduled jobs may run; `None` runs them for every guild. Set when `ALLOWED_GUILDS` is in use.
    pub allowed_guilds: Option<Arc<HashSet<GuildId>>>,
    /// Modules that exist but could not be loaded this time (a script that failed to load or
    /// register). Their jobs wait for them to come back instead of being dropped as a module's
    /// that is gone.
    pub unavailable_modules: Arc<HashSet<ModuleId>>,
    /// Host-encrypted integration secrets, absent when the host master key is unset.
    pub integration_secrets: Option<Arc<IntegrationSecretService>>,
    /// A validated public Dashboard origin used only to create token-free deep links.
    pub dashboard_base_url: Option<Arc<str>>,
    /// A host-owned callback that synchronizes merged per-guild command sets.
    pub dynamic_command_changes: Option<Arc<dyn closure_core::module::DynamicCommandChangeSink>>,
}

impl Default for DispatcherConfig {
    fn default() -> Self {
        Self {
            breaker: BreakerConfig::default(),
            idle_after: Duration::from_secs(60),
            reap_every: Duration::from_secs(30),
            interaction_limits: InteractionLimits::default(),
            bot_id: None,
            gateway_latency: Arc::default(),
            allowed_guilds: None,
            unavailable_modules: Arc::default(),
            integration_secrets: None,
            dashboard_base_url: None,
            dynamic_command_changes: None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DispatchError {
    #[error("module `{module}` failed to load: {source}")]
    ModuleLoad {
        module: ModuleId,
        source: ModuleError,
    },
}

/// How long a lane waits, counted from message arrival, for the history to be done with it; past this, the message goes to the modules without waiting for the history.
const RECORD_WAIT: Duration = Duration::from_secs(25);

/// How long an interaction may wait in its lane before it is answered as busy and not run; Discord allows three seconds for the first answer, which leaves time for the answer to arrive.
const INTERACTION_DEADLINE: Duration = Duration::from_millis(2_500);

struct Job {
    event: Arc<Event>,
    enqueued: Instant,
    /// The share of the guild's queue budget the job is counted against; commands also have their own lanes.
    share: Share,
    /// Where to say how a scheduled job went; dropped unsent if the job was lost on the way.
    outcome: Option<oneshot::Sender<JobOutcome>>,
    /// Set for a message: the lane waits for the history to be done with it, but only up to `RECORD_WAIT` after arrival. The history sends whether or not it kept the message; a dropped sender ends the wait too.
    recorded: Option<oneshot::Receiver<Event>>,
    /// Set by whichever takes the job first: the lane that runs it, or the deadline of an interaction that answers it as busy (see `answer_when_busy`).
    claim: Arc<AtomicBool>,
}

/// How a scheduled job went, for whoever keeps the jobs (see [`Dispatcher::run_job`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobOutcome {
    /// The module handled it.
    Done,
    /// The module failed, panicked or timed out: try again later.
    Failed(String),
    /// Nobody could run it for a reason that is not the job's (module paused, queue full, bot stopping): try again later, without counting.
    Postponed,
    /// Nobody wants it now, and not for a while: the module is switched off in the guild, the bot
    /// is not in it, the guild is not allowed or the module could not be loaded. Kept, and tried
    /// again much later than a postponed job, so the jobs of guilds the bot left do not take turns
    /// with the live ones every few seconds for ever.
    Idle,
    /// The module does not exist any more: the job can never run.
    Gone,
    /// The module said it cannot handle this job (`Flow::Stop`), for example a newer version lacks the handler: it is not tried again, and a repeating one stops.
    Dropped,
}

/// Lanes a long queue of ordinary events can never occupy, so slash commands are answered within Discord's three-second window even mid-raid.
fn command_lane_count(concurrency: usize) -> usize {
    (concurrency / 4).max(1)
}

/// Room in each lane's channel; the real limit is the guild-wide budget checked on dispatch, so this only has to exceed what an event lane can hold: any allowed `queue_capacity` of ordinary events plus as many case announcements.
const LANE_CHANNEL_CAPACITY: usize = 20_000;

/// The parts of a guild's queue budget, each `queue_capacity` large: a flood of one kind cannot crowd out the others.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Share {
    Events,
    Commands,
    /// Announcements of new cases. A flood of messages is when automod makes the most cases, and the rules that count cases must still see each of them.
    Cases,
}

impl Share {
    fn of(event: &Event) -> Self {
        if event.interaction_token().is_some() {
            Self::Commands
        } else if matches!(event, Event::CaseCreated(_)) {
            Self::Cases
        } else {
            Self::Events
        }
    }
}

/// State shared by the lanes of one guild.
struct GuildState {
    /// Events accepted and not finished (waiting or running), of either kind.
    pending: AtomicUsize,
    queued_events: AtomicUsize,
    queued_commands: AtomicUsize,
    queued_cases: AtomicUsize,
    last_activity: Mutex<Instant>,
    breakers: Mutex<HashMap<ModuleId, Breaker>>,
    queue_full_log: LogGate,
}

impl GuildState {
    fn new() -> Self {
        Self {
            pending: AtomicUsize::new(0),
            queued_events: AtomicUsize::new(0),
            queued_commands: AtomicUsize::new(0),
            queued_cases: AtomicUsize::new(0),
            last_activity: Mutex::new(Instant::now()),
            breakers: Mutex::new(HashMap::new()),
            queue_full_log: LogGate::new(QUEUE_FULL_LOG_EVERY),
        }
    }

    /// The budget the events of `share` are counted against.
    fn budget(&self, share: Share) -> &AtomicUsize {
        match share {
            Share::Events => &self.queued_events,
            Share::Commands => &self.queued_commands,
            Share::Cases => &self.queued_cases,
        }
    }

    fn finish(&self, share: Share) {
        self.budget(share).fetch_sub(1, Ordering::AcqRel);
        self.touch();
        self.pending.fetch_sub(1, Ordering::AcqRel);
    }

    fn touch(&self) {
        *self
            .last_activity
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    fn idle_for(&self) -> Duration {
        self.last_activity
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed()
    }

    fn with_breaker<R>(&self, module: &ModuleId, f: impl FnOnce(&mut Breaker) -> R) -> R {
        let mut breakers = self.breakers.lock().unwrap_or_else(PoisonError::into_inner);
        f(breakers.entry(module.clone()).or_default())
    }
}

/// The send side of a guild's lanes. Dropping it lets the lane workers drain and exit.
struct GuildLanes {
    /// Lanes for ordinary events; the senders after them are the command lanes.
    event_lanes: usize,
    senders: Vec<mpsc::Sender<Job>>,
    state: Arc<GuildState>,
}

impl GuildLanes {
    fn sender_for(&self, event: &Event) -> &mpsc::Sender<Job> {
        let key = ordering_key(event);
        let index = if event.interaction_token().is_some() {
            self.event_lanes + lane_index(key, self.senders.len() - self.event_lanes)
        } else {
            lane_index(key, self.event_lanes)
        };
        &self.senders[index]
    }
}

struct Shared {
    registry: Arc<ModuleRegistry>,
    settings: Arc<dyn SettingsProvider>,
    api: Arc<dyn DiscordApi>,
    translator: Arc<dyn Translator>,
    storage: Arc<dyn StorageBackend>,
    scheduler: Arc<dyn SchedulerBackend>,
    cases: Arc<dyn CaseBackend>,
    history: Arc<dyn HistoryBackend>,
    config: DispatcherConfig,
    guilds: DashMap<GuildId, Arc<GuildLanes>>,
    /// Per-guild aliases mapped to the module that owns their durable tag record.
    dynamic_command_aliases: DashMap<GuildId, HashMap<String, Arc<dyn Module>>>,
    /// The guild of every live interaction, so a module cannot answer another guild's.
    interactions: Arc<InteractionGuilds>,
    dm_component_routes: Arc<DirectMessageComponentRoutes>,
    /// Per module, how many of its calls overran the timeout and still run, since they block a thread and cannot be aborted; a module with any gets no new calls.
    wedged: DashMap<ModuleId, Arc<AtomicUsize>>,
    pending_total: AtomicUsize,
    /// The answers to incomplete text commands still allowed to run at once.
    usage_replies: Arc<Semaphore>,
    /// The notices about text commands that are shown in their channels.
    notices: Arc<Semaphore>,
    closing: AtomicBool,
    cancel: CancellationToken,
    /// Cancelled when the grace period of `shutdown` ran out: lanes stop taking work and running module calls are aborted, so nothing runs when modules are unloaded.
    abort: CancellationToken,
    tracker: TaskTracker,
}

/// Cheap to clone; all clones share the same lanes.
#[derive(Clone)]
pub struct Dispatcher {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Dispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dispatcher")
            .field("guilds", &self.shared.guilds.len())
            .field("pending", &self.pending())
            .finish_non_exhaustive()
    }
}

tokio::task_local! {
    /// Whether the module call in this task was given a `CaseCreated`; a case recorded then is not announced again, or two modules answering each other's cases would loop.
    static HANDLING_CASE_ANNOUNCEMENT: bool;
}

/// Records cases through `inner`, then queues a `CaseCreated` for the guild; queuing never waits, and the modules that get the event cannot fail the recording.
struct NotifyingCases {
    inner: Arc<dyn CaseBackend>,
    shared: Weak<Shared>,
}

#[async_trait]
impl CaseBackend for NotifyingCases {
    async fn create(
        &self,
        module: &ModuleId,
        guild: GuildId,
        case: NewCase,
    ) -> Result<Case, CaseError> {
        let created = self.inner.create(module, guild, case).await?;
        let chained = HANDLING_CASE_ANNOUNCEMENT
            .try_with(|handling| *handling)
            .unwrap_or(false);
        // Gone only once the dispatcher is dropped, when nobody is left to tell.
        if !chained && let Some(shared) = self.shared.upgrade() {
            Dispatcher { shared }.dispatch(Event::CaseCreated(created.clone()));
        }
        Ok(created)
    }

    async fn get(&self, guild: GuildId, number: i64) -> Result<Option<Case>, CaseError> {
        self.inner.get(guild, number).await
    }

    async fn list_for_target(
        &self,
        guild: GuildId,
        target: UserId,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Case>, CaseError> {
        self.inner
            .list_for_target(guild, target, before, limit)
            .await
    }

    async fn list_recent(
        &self,
        guild: GuildId,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Case>, CaseError> {
        self.inner.list_recent(guild, before, limit).await
    }

    async fn list_standing(
        &self,
        guild: GuildId,
        target: UserId,
        kind: &str,
        now: i64,
        limit: usize,
    ) -> Result<Vec<Case>, CaseError> {
        self.inner
            .list_standing(guild, target, kind, now, limit)
            .await
    }

    async fn revoke(
        &self,
        guild: GuildId,
        number: i64,
        by: UserId,
        reason: Option<String>,
    ) -> Result<Case, CaseError> {
        self.inner.revoke(guild, number, by, reason).await
    }

    async fn edit(
        &self,
        guild: GuildId,
        number: i64,
        change: closure_core::cases::CaseEdit,
    ) -> Result<Case, CaseError> {
        self.inner.edit(guild, number, change).await
    }

    async fn delete(&self, guild: GuildId, number: i64) -> Result<bool, CaseError> {
        self.inner.delete(guild, number).await
    }

    async fn search(
        &self,
        guild: GuildId,
        filter: &closure_core::cases::CaseFilter,
        now: i64,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Case>, CaseError> {
        self.inner.search(guild, filter, now, before, limit).await
    }
}

/// How an event concerns a channel, user or role: events with the same key are handled in order.
fn ordering_key(event: &Event) -> u64 {
    match event {
        Event::MemberJoined(member)
        | Event::MemberUpdated(member)
        | Event::MemberDeparted(member) => member.user.id.get(),
        Event::MemberLeft { user, .. }
        | Event::BanAdded { user, .. }
        | Event::BanRemoved { user, .. }
        | Event::NicknameChanged { user, .. }
        | Event::TimeoutChanged { user, .. }
        | Event::VoiceStateChanged { user, .. } => user.id.get(),
        Event::MessageCreated(message) | Event::MessageUpdated(message) => message.channel_id.get(),
        Event::MessageDeleted { channel_id, .. }
        | Event::MessagesBulkDeleted { channel_id, .. } => channel_id.get(),
        Event::ReactionAdded(reaction) | Event::ReactionRemoved(reaction) => {
            reaction.channel_id.get()
        }
        Event::ChannelCreated(channel)
        | Event::ChannelUpdated(channel)
        | Event::ChannelDeleted(channel) => channel.id.get(),
        Event::RoleCreated(role) | Event::RoleUpdated(role) => role.id.get(),
        Event::RoleDeleted { role_id, .. } => role_id.get(),
        Event::RolesChanged(change) => change.user.id.get(),
        Event::ChannelChanged { after, .. } => after.id.get(),
        Event::RoleChanged { after, .. } => after.id.get(),
        Event::EmojiCreated(emoji) | Event::EmojiDeleted(emoji) => emoji.id.get(),
        Event::EmojiUpdated { after, .. } => after.id.get(),
        Event::StickerCreated(sticker) | Event::StickerDeleted(sticker) => sticker.id.get(),
        Event::StickerUpdated { after, .. } => after.id.get(),
        Event::StageCreated(stage) | Event::StageDeleted(stage) => stage.id.get(),
        Event::StageUpdated { after, .. } => after.id.get(),
        Event::ThreadCreated(thread)
        | Event::ThreadArchived(thread)
        | Event::ThreadUnarchived(thread) => thread.id.get(),
        Event::ThreadDeleted { thread_id, .. } => thread_id.get(),
        Event::CaseCreated(case) => case.target.get(),
        Event::Command(invocation) => invocation.user.id.get(),
        Event::Autocomplete(query) => query.user.id.get(),
        Event::ContextCommand(invocation) => invocation.user.id.get(),
        Event::Component(click) | Event::DirectMessageComponent(click) => click.user.id.get(),
        Event::Modal(submission) | Event::DirectMessageModal { submission, .. } => {
            submission.user.id.get()
        }
        Event::Scheduled(job) => u64::try_from(job.id).unwrap_or(0),
        Event::GuildAvailable { .. } | Event::GuildRemoved { .. } | Event::ConfigChanged { .. } => {
            0
        }
    }
}

fn lane_index(key: u64, lanes: usize) -> usize {
    // Snowflakes carry a counter in their low bits; mix before taking the remainder so lanes fill evenly.
    let mixed = key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
    usize::try_from(mixed % lanes as u64).unwrap_or(0)
}

impl Dispatcher {
    /// Loads the modules in dependency order and starts accepting events; a module that fails to load stops startup.
    pub async fn start(
        registry: Arc<ModuleRegistry>,
        settings: Arc<dyn SettingsProvider>,
        api: Arc<dyn DiscordApi>,
        translator: Arc<dyn Translator>,
        config: DispatcherConfig,
    ) -> Result<Self, DispatchError> {
        Self::start_with_storage(
            registry,
            settings,
            api,
            translator,
            config,
            Arc::new(MemoryStorage::default()),
        )
        .await
    }

    /// [`Self::start`] with the place modules keep their data (see [`closure_core::storage`]); without it, data lives in memory and is gone when the bot stops.
    pub async fn start_with_storage(
        registry: Arc<ModuleRegistry>,
        settings: Arc<dyn SettingsProvider>,
        api: Arc<dyn DiscordApi>,
        translator: Arc<dyn Translator>,
        config: DispatcherConfig,
        storage: Arc<dyn StorageBackend>,
    ) -> Result<Self, DispatchError> {
        Self::start_with_services(
            registry,
            settings,
            api,
            translator,
            config,
            storage,
            Arc::new(MemoryScheduler::default()),
            Arc::new(MemoryCases::default()),
            Arc::new(MemoryHistory::default()),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn start_with_services(
        registry: Arc<ModuleRegistry>,
        settings: Arc<dyn SettingsProvider>,
        api: Arc<dyn DiscordApi>,
        translator: Arc<dyn Translator>,
        config: DispatcherConfig,
        storage: Arc<dyn StorageBackend>,
        scheduler: Arc<dyn SchedulerBackend>,
        cases: Arc<dyn CaseBackend>,
        history: Arc<dyn HistoryBackend>,
    ) -> Result<Self, DispatchError> {
        for module in registry.iter() {
            module
                .on_load()
                .await
                .map_err(|source| DispatchError::ModuleLoad {
                    module: module.manifest().id.clone(),
                    source,
                })?;
        }

        let interactions = Arc::new(InteractionGuilds::with_limits(config.interaction_limits));
        let dm_component_routes = Arc::new(DirectMessageComponentRoutes::new(Arc::clone(&storage)));
        let api: Arc<dyn DiscordApi> = Arc::new(TextCommandApi::new(
            api,
            Arc::clone(&interactions),
            Arc::clone(&settings),
            Arc::clone(&translator),
        ));
        // The case backend needs the shared state it is part of, so it holds a weak reference.
        let shared = Arc::new_cyclic(|weak| Shared {
            registry,
            settings,
            api,
            translator,
            storage,
            scheduler,
            cases: Arc::new(NotifyingCases {
                inner: cases,
                shared: Weak::clone(weak),
            }),
            history,
            config,
            guilds: DashMap::new(),
            dynamic_command_aliases: DashMap::new(),
            interactions,
            dm_component_routes,
            wedged: DashMap::new(),
            pending_total: AtomicUsize::new(0),
            usage_replies: Arc::new(Semaphore::new(MAX_USAGE_REPLIES)),
            notices: Arc::new(Semaphore::new(MAX_NOTICES)),
            closing: AtomicBool::new(false),
            cancel: CancellationToken::new(),
            abort: CancellationToken::new(),
            tracker: TaskTracker::new(),
        });
        shared.tracker.spawn(reaper(Arc::clone(&shared)));
        Ok(Self { shared })
    }

    pub async fn collect_dynamic_command_aliases(
        &self,
        guild: GuildId,
    ) -> Result<Vec<(ModuleId, DynamicCommandAlias)>, DynamicCommandChangeError> {
        let mut aliases = Vec::new();
        let mut names = HashSet::new();
        for module in self.shared.registry.iter() {
            let id = module.manifest().id.clone();
            let Some(settings) = self
                .shared
                .settings
                .module(guild, &id)
                .filter(|settings| settings.enabled)
            else {
                continue;
            };
            let ctx = context_for(self.shared.as_ref(), guild, &id, &settings);
            let timeout = self.shared.settings.limits(guild).handler_timeout;
            let descriptors = match tokio::time::timeout(
                timeout,
                AssertUnwindSafe(module.dynamic_command_aliases(ctx)).catch_unwind(),
            )
            .await
            {
                Ok(Ok(Ok(aliases))) => aliases,
                Ok(Ok(Err(error))) => {
                    tracing::warn!(module = %id, %guild, %error, "dynamic command alias collection failed");
                    return Err(DynamicCommandChangeError::Unavailable);
                }
                Ok(Err(_)) => {
                    tracing::error!(module = %id, %guild, "dynamic command alias collection panicked");
                    return Err(DynamicCommandChangeError::Unavailable);
                }
                Err(_) => {
                    tracing::error!(module = %id, %guild, timeout = ?timeout, "dynamic command alias collection timed out");
                    return Err(DynamicCommandChangeError::Unavailable);
                }
            };
            for alias in descriptors {
                if !valid_dynamic_command_alias(&alias) {
                    tracing::warn!(module = %id, %guild, "module returned an invalid dynamic command alias");
                    return Err(DynamicCommandChangeError::Rejected);
                }
                if self.shared.registry.command_owner(&alias.name).is_some()
                    || !names.insert(alias.name.clone())
                {
                    tracing::warn!(module = %id, %guild, "module returned a conflicting dynamic command alias");
                    return Err(DynamicCommandChangeError::Rejected);
                }
                aliases.push((id.clone(), alias));
            }
        }
        Ok(aliases)
    }

    pub fn install_dynamic_command_aliases(
        &self,
        guild: GuildId,
        aliases: Vec<(ModuleId, DynamicCommandAlias)>,
    ) -> Result<(), DynamicCommandChangeError> {
        let mut routes = HashMap::with_capacity(aliases.len());
        for (id, alias) in aliases {
            if !valid_dynamic_command_alias(&alias)
                || self.shared.registry.command_owner(&alias.name).is_some()
            {
                return Err(DynamicCommandChangeError::Rejected);
            }
            let Some(module) = self.shared.registry.get(&id) else {
                return Err(DynamicCommandChangeError::Unavailable);
            };
            if routes.insert(alias.name, Arc::clone(module)).is_some() {
                return Err(DynamicCommandChangeError::Rejected);
            }
        }
        self.shared.dynamic_command_aliases.insert(guild, routes);
        Ok(())
    }

    fn dashboard_context(
        &self,
        module_id: &ModuleId,
        guild: GuildId,
    ) -> Result<(Arc<dyn Module>, EventContext, Duration), DashboardActionError> {
        if self.shared.closing.load(Ordering::Acquire)
            || self
                .shared
                .config
                .allowed_guilds
                .as_ref()
                .is_some_and(|allowed| !allowed.contains(&guild))
        {
            return Err(DashboardActionError::Unavailable);
        }
        let module = self
            .shared
            .registry
            .get(module_id)
            .cloned()
            .ok_or(DashboardActionError::Unsupported)?;
        let settings = self
            .shared
            .settings
            .module(guild, module_id)
            .filter(|settings| settings.enabled)
            .ok_or(DashboardActionError::NotFound)?;
        let context = context_for(&self.shared, guild, module_id, &settings);
        let timeout = self.shared.settings.limits(guild).handler_timeout;
        Ok((module, context, timeout))
    }

    /// Reads dashboard data through the enabled module, with its usual scoped runtime context.
    pub async fn dashboard_state(
        &self,
        module_id: &ModuleId,
        guild: GuildId,
        actor: Actor,
        scope: DashboardScope,
    ) -> Result<DashboardActionResult, DashboardActionError> {
        let (module, context, timeout) = self.dashboard_context(module_id, guild)?;
        self.call_dashboard(module_id, timeout, async move {
            module.dashboard_state(context, actor, scope).await
        })
        .await
    }

    /// Reads the plugin's published-only public dashboard projection without a viewer identity.
    pub async fn dashboard_public_state(
        &self,
        module_id: &ModuleId,
        guild: GuildId,
        scope: DashboardPublicScope,
    ) -> Result<DashboardActionResult, DashboardActionError> {
        let (module, context, timeout) = self.dashboard_context(module_id, guild)?;
        self.call_dashboard(module_id, timeout, async move {
            module.dashboard_public_state(context, scope).await
        })
        .await
    }

    /// Runs a dashboard action through the module that owns its state and permission checks.
    pub async fn dashboard_action(
        &self,
        module_id: &ModuleId,
        guild: GuildId,
        actor: Actor,
        request: DashboardActionRequest,
    ) -> Result<DashboardActionResult, DashboardActionError> {
        let (module, context, timeout) = self.dashboard_context(module_id, guild)?;
        self.call_dashboard(module_id, timeout, async move {
            module.dashboard_action(context, actor, request).await
        })
        .await
    }

    async fn call_dashboard<T, Fut>(
        &self,
        module_id: &ModuleId,
        timeout: Duration,
        future: Fut,
    ) -> Result<T, DashboardActionError>
    where
        T: Send + 'static,
        Fut: Future<Output = Result<T, DashboardActionError>> + Send + 'static,
    {
        if self.shared.is_wedged(module_id) || self.shared.abort.is_cancelled() {
            return Err(DashboardActionError::Unavailable);
        }
        let mut task = tokio::spawn(future);
        let result = tokio::select! {
            biased;
            () = self.shared.abort.cancelled() => None,
            result = tokio::time::timeout(timeout, &mut task) => Some(result),
        };
        let Some(result) = result else {
            if !stop_task(&mut task, module_id).await {
                self.shared.wedge(module_id, task);
            }
            return Err(DashboardActionError::Unavailable);
        };
        match result {
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err(error))) => Err(error),
            Ok(Err(error)) => {
                tracing::error!(
                    module = %module_id,
                    panic = error.is_panic(),
                    "dashboard module handler failed"
                );
                Err(DashboardActionError::Internal(
                    "the module handler failed".into(),
                ))
            }
            Err(_) => {
                if !stop_task(&mut task, module_id).await {
                    self.shared.wedge(module_id, task);
                }
                Err(DashboardActionError::Unavailable)
            }
        }
    }

    /// Queues an event. Never blocks: when the guild already has `queue_capacity` events waiting or running, the event is dropped and counted.
    pub fn dispatch(&self, event: Event) {
        self.enqueue(event, None);
    }

    /// Like [`dispatch`](Self::dispatch), but says whether the event was accepted; a refused event is not delivered at all, so the caller may send it again.
    #[must_use]
    pub fn try_dispatch(&self, event: Event) -> bool {
        self.enqueue(event, None)
    }

    /// Like [`Self::dispatch`], and a message that is a text command also runs as that command (see [`crate::text_commands`]); `permissions` is asked for only when a command runs.
    pub fn dispatch_message(
        &self,
        event: Event,
        permissions: impl FnOnce(&MessageInfo) -> Permissions,
    ) {
        self.dispatch_message_recorded(event, None, permissions);
    }

    /// Like [`Self::dispatch_message`], but modules get the event only once `recorded` has fired or been dropped, or `RECORD_WAIT` has passed since arrival, whichever is first; firing means the history is done with the event.
    pub fn dispatch_message_after(
        &self,
        event: Event,
        recorded: oneshot::Receiver<Event>,
        permissions: impl FnOnce(&MessageInfo) -> Permissions,
    ) {
        self.dispatch_message_recorded(event, Some(recorded), permissions);
    }

    fn dispatch_message_recorded(
        &self,
        event: Event,
        recorded: Option<oneshot::Receiver<Event>>,
        permissions: impl FnOnce(&MessageInfo) -> Permissions,
    ) {
        let reading = match &event {
            Event::MessageCreated(message) => self.read_text_command(message, permissions),
            _ => Reading::Ignore,
        };
        self.enqueue_recorded(event, None, recorded);
        match reading {
            Reading::Ignore => {}
            Reading::Run(invocation) => {
                self.enqueue(Event::Command(invocation), None);
            }
            Reading::Usage { invocation, text } => self.answer_usage(invocation, text),
        }
    }

    fn read_text_command(
        &self,
        message: &MessageInfo,
        permissions: impl FnOnce(&MessageInfo) -> Permissions,
    ) -> Reading {
        // The application a text command runs as is the bot; without its id, nothing runs.
        let Some(bot) = self.shared.config.bot_id else {
            return Reading::Ignore;
        };
        let guild = message.guild_id;
        let policy = self.shared.settings.policy(guild);
        let Some(prefix) = policy.prefix.as_deref() else {
            return Reading::Ignore;
        };
        if !message.content.starts_with(prefix) {
            return Reading::Ignore;
        }
        let commands: Vec<&CommandSpec> = self
            .shared
            .registry
            .commands()
            .filter(|(module, _)| {
                self.shared
                    .settings
                    .module(guild, module)
                    .is_some_and(|settings| settings.enabled)
            })
            .map(|(_, spec)| spec)
            .collect();
        Reader {
            prefix,
            application: Id::new(bot.get()),
            locale: self.shared.settings.locale(guild),
            commands: &commands,
            translator: self.shared.translator.as_ref(),
        }
        .read(message, permissions)
    }

    /// Says what a text command should have looked like; the answer is ephemeral, so it does not stay in the channel.
    fn answer_usage(&self, invocation: CommandInvocation, text: String) {
        if self.shared.closing.load(Ordering::Acquire) {
            return;
        }
        let Ok(place) = Arc::clone(&self.shared.usage_replies).try_acquire_owned() else {
            tracing::debug!("too many usage lines are being answered; one is dropped");
            return;
        };
        let shared = Arc::clone(&self.shared);
        self.shared.tracker.spawn(async move {
            let _place = place;
            reply_in(&shared, &invocation, text, notice::INFO).await;
        });
    }

    /// Hands a due job to its module and says how it went; the job takes the same route as an event (the guild's lane and queue, the module's timeout and breaker).
    pub async fn run_job(&self, job: ScheduledJob) -> JobOutcome {
        let (sender, receiver) = oneshot::channel();
        if !self.enqueue(Event::Scheduled(job), Some(sender)) {
            return JobOutcome::Postponed;
        }
        receiver.await.unwrap_or(JobOutcome::Postponed)
    }

    fn enqueue(&self, event: Event, outcome: Option<oneshot::Sender<JobOutcome>>) -> bool {
        match event {
            Event::DirectMessageComponent(click) => {
                self.enqueue_direct_message_component(click, outcome)
            }
            event => self.enqueue_recorded(event, outcome, None),
        }
    }

    fn enqueue_recorded(
        &self,
        event: Event,
        outcome: Option<oneshot::Sender<JobOutcome>>,
        recorded: Option<oneshot::Receiver<Event>>,
    ) -> bool {
        match event {
            Event::DirectMessageComponent(click) => {
                self.enqueue_direct_message_component(click, outcome)
            }
            Event::DirectMessageModal {
                message_id,
                submission,
            } => self.enqueue_direct_message_modal(message_id, submission, outcome),
            event => self.enqueue_recorded_at(
                event,
                outcome,
                recorded,
                Instant::now(),
                Arc::new(AtomicBool::new(false)),
                true,
            ),
        }
    }

    fn enqueue_recorded_at(
        &self,
        event: Event,
        outcome: Option<oneshot::Sender<JobOutcome>>,
        recorded: Option<oneshot::Receiver<Event>>,
        enqueued: Instant,
        claim: Arc<AtomicBool>,
        start_busy_timer: bool,
    ) -> bool {
        let kind = event.kind().as_str();
        if self.shared.closing.load(Ordering::Acquire) {
            metrics::counter!("closure_events_dropped_total", "reason" => "shutdown").increment(1);
            return false;
        }
        metrics::counter!("closure_events_total", "kind" => kind).increment(1);

        let command = event.interaction_token().is_some();
        // Checked before a lane reservation is taken, so a refused command gives nothing back.
        if command && claim.load(Ordering::Acquire) {
            return false;
        }
        let guild = event.guild_id();
        let limits = self.shared.settings.limits(guild);
        let Some(lanes) = self.lanes_for(guild, limits.concurrency) else {
            metrics::counter!("closure_events_dropped_total", "reason" => "shutdown").increment(1);
            return false;
        };

        let share = Share::of(&event);
        let budget = lanes.state.budget(share);
        if budget.fetch_add(1, Ordering::AcqRel) >= limits.queue_capacity {
            budget.fetch_sub(1, Ordering::AcqRel);
            lanes.state.pending.fetch_sub(1, Ordering::AcqRel);
            metrics::counter!("closure_events_dropped_total", "reason" => "queue_full")
                .increment(1);
            log_queue_full(&lanes.state, guild, kind);
            return false;
        }

        if let Some(token) = event.interaction_token() {
            let recorded_interaction = self.shared.interactions.register(token, guild);
            if !recorded_interaction.is_recorded() {
                budget.fetch_sub(1, Ordering::AcqRel);
                lanes.state.pending.fetch_sub(1, Ordering::AcqRel);
                let reason = match recorded_interaction {
                    Recorded::GuildFull => "interaction_records_guild_full",
                    Recorded::TableFull | Recorded::New | Recorded::Known => {
                        "interaction_records_table_full"
                    }
                };
                metrics::counter!("closure_events_dropped_total", "reason" => reason).increment(1);
                return false;
            }
        }

        let sender = lanes.sender_for(&event).clone();
        let event = Arc::new(event);
        if command && start_busy_timer {
            self.shared.tracker.spawn(answer_when_busy(
                Arc::clone(&self.shared),
                Some(guild),
                Arc::clone(&event),
                Arc::clone(&claim),
                enqueued + INTERACTION_DEADLINE,
            ));
        }
        let job = Job {
            event,
            enqueued,
            share,
            outcome,
            recorded,
            claim,
        };
        self.shared.pending_total.fetch_add(1, Ordering::AcqRel);
        if sender.try_send(job).is_err() {
            lanes.state.finish(share);
            self.shared.pending_total.fetch_sub(1, Ordering::AcqRel);
            metrics::counter!("closure_events_dropped_total", "reason" => "closed").increment(1);
            tracing::warn!(%guild, kind, "event dropped: the lane is closed");
            return false;
        }
        true
    }

    /// Holds a DM click or modal until the host has checked its route. `None` when the queue is full
    /// or closing; the caller then drops it.
    fn admit_direct_message(&self, raw_event: Event) -> Option<(Instant, Arc<AtomicBool>)> {
        let pending = self.shared.pending_total.fetch_add(1, Ordering::AcqRel);
        if pending >= self.shared.config.interaction_limits.total {
            self.shared.pending_total.fetch_sub(1, Ordering::AcqRel);
            metrics::counter!("closure_events_dropped_total", "reason" => "dm_component_queue_full")
                .increment(1);
            return None;
        }
        if self.shared.closing.load(Ordering::Acquire) {
            self.shared.pending_total.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        let enqueued = Instant::now();
        let claim = Arc::new(AtomicBool::new(false));
        self.shared.tracker.spawn(answer_when_busy(
            Arc::clone(&self.shared),
            None,
            Arc::new(raw_event),
            Arc::clone(&claim),
            enqueued + INTERACTION_DEADLINE,
        ));
        Some((enqueued, claim))
    }

    fn enqueue_direct_message_component(
        &self,
        click: ComponentInvocation,
        outcome: Option<oneshot::Sender<JobOutcome>>,
    ) -> bool {
        let Some((enqueued, claim)) =
            self.admit_direct_message(Event::DirectMessageComponent(click.clone()))
        else {
            return false;
        };
        let dispatcher = self.clone();
        self.shared.tracker.spawn(async move {
            dispatcher
                .resolve_direct_message_component(click, outcome, enqueued, claim)
                .await;
        });
        true
    }

    fn enqueue_direct_message_modal(
        &self,
        message_id: MessageId,
        submission: ModalSubmission,
        outcome: Option<oneshot::Sender<JobOutcome>>,
    ) -> bool {
        let Some((enqueued, claim)) = self.admit_direct_message(Event::DirectMessageModal {
            message_id,
            submission: submission.clone(),
        }) else {
            return false;
        };
        let dispatcher = self.clone();
        self.shared.tracker.spawn(async move {
            dispatcher
                .resolve_direct_message_modal(message_id, submission, outcome, enqueued, claim)
                .await;
        });
        true
    }

    /// The checks a saved DM route makes before a click or submission goes on, apart from its custom id.
    fn direct_route_accepts(
        &self,
        route: &DirectMessageComponentRoute,
        message_id: MessageId,
        channel_id: ChannelId,
        user_id: UserId,
        bot: bool,
    ) -> bool {
        let allowed = self
            .shared
            .config
            .allowed_guilds
            .as_ref()
            .is_none_or(|guilds| guilds.contains(&route.guild_id));
        let enabled = self
            .shared
            .settings
            .module(route.guild_id, &route.module_id)
            .is_some_and(|settings| settings.enabled);
        allowed
            && enabled
            && route.message_id == message_id
            && route.channel_id == channel_id
            && route.user_id == user_id
            && !bot
    }

    async fn resolve_direct_message_component(
        &self,
        mut click: ComponentInvocation,
        outcome: Option<oneshot::Sender<JobOutcome>>,
        enqueued: Instant,
        claim: Arc<AtomicBool>,
    ) {
        let route = tokio::select! {
            () = self.shared.cancel.cancelled() => {
                self.shared.pending_total.fetch_sub(1, Ordering::AcqRel);
                return;
            }
            route = self.shared.dm_component_routes.get(click.message_id) => route,
        };
        match route {
            Ok(Some(route)) => {
                let owner_matches = self
                    .shared
                    .registry
                    .interaction_owner(&click.custom_id)
                    .is_some_and(|module| module.manifest().id == route.module_id);
                let matches_record = route.custom_ids.contains(&click.custom_id)
                    && self.direct_route_accepts(
                        &route,
                        click.message_id,
                        click.channel_id,
                        click.user.id,
                        click.user.bot,
                    );
                if owner_matches && matches_record {
                    click.guild_id = route.guild_id;
                    if !self.enqueue_recorded_at(
                        Event::DirectMessageComponent(click.clone()),
                        outcome,
                        None,
                        enqueued,
                        Arc::clone(&claim),
                        false,
                    ) {
                        self.refuse_direct_message(&click, &claim, "error-busy")
                            .await;
                    }
                } else {
                    self.refuse_direct_message(&click, &claim, "error-dm-component-invalid")
                        .await;
                }
            }
            Ok(None) => {
                self.refuse_direct_message(&click, &claim, "error-dm-component-invalid")
                    .await;
            }
            Err(error) => {
                tracing::error!(
                    message = %click.message_id,
                    channel = %click.channel_id,
                    %error,
                    "could not look up a direct-message component route"
                );
                self.refuse_direct_message(&click, &claim, "error-internal")
                    .await;
            }
        }
        self.shared.pending_total.fetch_sub(1, Ordering::AcqRel);
    }

    /// A modal from a DM is checked against the route of the message it was opened from, and the
    /// module that owns its custom id must be the one that route belongs to.
    async fn resolve_direct_message_modal(
        &self,
        message_id: MessageId,
        mut submission: ModalSubmission,
        outcome: Option<oneshot::Sender<JobOutcome>>,
        enqueued: Instant,
        claim: Arc<AtomicBool>,
    ) {
        let route = tokio::select! {
            () = self.shared.cancel.cancelled() => {
                self.shared.pending_total.fetch_sub(1, Ordering::AcqRel);
                return;
            }
            route = self.shared.dm_component_routes.get(message_id) => route,
        };
        match route {
            Ok(Some(route)) => {
                let owner_matches = self
                    .shared
                    .registry
                    .interaction_owner(&submission.custom_id)
                    .is_some_and(|module| module.manifest().id == route.module_id);
                if owner_matches
                    && self.direct_route_accepts(
                        &route,
                        message_id,
                        submission.channel_id,
                        submission.user.id,
                        submission.user.bot,
                    )
                {
                    submission.guild_id = route.guild_id;
                    if !self.enqueue_recorded_at(
                        Event::Modal(submission.clone()),
                        outcome,
                        None,
                        enqueued,
                        Arc::clone(&claim),
                        false,
                    ) {
                        self.refuse_direct_message(&submission, &claim, "error-busy")
                            .await;
                    }
                } else {
                    self.refuse_direct_message(&submission, &claim, "error-dm-component-invalid")
                        .await;
                }
            }
            Ok(None) => {
                self.refuse_direct_message(&submission, &claim, "error-dm-component-invalid")
                    .await;
            }
            Err(error) => {
                tracing::error!(
                    message = %message_id,
                    channel = %submission.channel_id,
                    %error,
                    "could not look up a direct-message modal's route"
                );
                self.refuse_direct_message(&submission, &claim, "error-internal")
                    .await;
            }
        }
        self.shared.pending_total.fetch_sub(1, Ordering::AcqRel);
    }

    async fn refuse_direct_message(
        &self,
        invocation: &dyn InteractionRef,
        claim: &Arc<AtomicBool>,
        key: &str,
    ) {
        if claim.swap(true, Ordering::AcqRel) {
            return;
        }
        let locale = invocation.locale().unwrap_or(Locale::DEFAULT);
        reply(&self.shared, invocation, text(&self.shared, locale, key)).await;
    }

    /// Lanes of `guild`, created on first use and rebuilt when the configured lane count changed while nothing was pending. The pending count is raised under the map lock so the reaper cannot release lanes about to receive an event; returns `None` once shutdown has begun.
    fn lanes_for(&self, guild: GuildId, concurrency: usize) -> Option<Arc<GuildLanes>> {
        let concurrency = concurrency.max(1);
        if let Some(existing) = self.shared.guilds.get(&guild)
            && existing.event_lanes == concurrency
        {
            existing.state.pending.fetch_add(1, Ordering::AcqRel);
            return Some(Arc::clone(&existing));
        }

        // `pending` is raised inside each arm, while the map entry is still locked, so a concurrent caller replacing the lanes, and the reaper, see them as busy.
        let lanes = match self.shared.guilds.entry(guild) {
            Entry::Occupied(mut entry) => {
                let replace = entry.get().event_lanes != concurrency
                    && entry.get().state.pending.load(Ordering::Acquire) == 0;
                // `shutdown` sets `closing` before it clears the map; this check runs under the same shard lock, so a lane can never be created behind its back.
                if replace && !self.shared.closing.load(Ordering::Acquire) {
                    entry.insert(self.spawn_lanes(guild, concurrency));
                }
                let lanes = Arc::clone(entry.get());
                lanes.state.pending.fetch_add(1, Ordering::AcqRel);
                lanes
            }
            Entry::Vacant(entry) => {
                if self.shared.closing.load(Ordering::Acquire) {
                    return None;
                }
                let lanes = self.spawn_lanes(guild, concurrency);
                lanes.state.pending.fetch_add(1, Ordering::AcqRel);
                entry.insert(Arc::clone(&lanes));
                lanes
            }
        };
        Some(lanes)
    }

    fn spawn_lanes(&self, guild: GuildId, concurrency: usize) -> Arc<GuildLanes> {
        let total = concurrency + command_lane_count(concurrency);
        let state = Arc::new(GuildState::new());
        let mut senders = Vec::with_capacity(total);
        for _ in 0..total {
            let (sender, receiver) = mpsc::channel(LANE_CHANNEL_CAPACITY);
            senders.push(sender);
            self.shared.tracker.spawn(lane_worker(
                Arc::clone(&self.shared),
                guild,
                Arc::clone(&state),
                receiver,
            ));
        }
        Arc::new(GuildLanes {
            event_lanes: concurrency,
            senders,
            state,
        })
    }

    /// Whether `module` has calls that overran their timeout and cannot be stopped because they block a thread; such a module gets no new calls until they return.
    #[must_use]
    pub fn is_wedged(&self, module: &ModuleId) -> bool {
        self.shared.is_wedged(module)
    }

    /// Events accepted but not finished yet.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.shared.pending_total.load(Ordering::Acquire)
    }

    /// Guilds that currently hold lanes.
    #[must_use]
    pub fn active_guilds(&self) -> usize {
        self.shared.guilds.len()
    }

    /// Waits until every accepted event has been handled.
    pub async fn flush(&self) {
        while self.pending() > 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    /// Stops accepting events, lets queued ones finish for up to `grace`, then unloads the modules in reverse dependency order; returns whether everything drained in time.
    pub async fn shutdown(&self, grace: Duration) -> bool {
        self.shared.closing.store(true, Ordering::Release);
        self.shared.cancel.cancel();
        // Dropping the senders lets each lane finish its queue and exit.
        self.shared.guilds.clear();
        self.shared.tracker.close();
        let drained = tokio::time::timeout(grace, self.shared.tracker.wait())
            .await
            .is_ok();
        if !drained {
            tracing::warn!(
                ?grace,
                pending = self.pending(),
                "dispatcher did not drain in time; stopping what is still running"
            );
            // Without this, lanes would keep handling events and a running module call would carry on after the modules are unloaded.
            self.shared.abort.cancel();
            if tokio::time::timeout(HARD_STOP_WAIT, self.shared.tracker.wait())
                .await
                .is_err()
            {
                tracing::error!(
                    "lanes did not stop after being told to; a module is blocking a thread"
                );
            }
        }

        let modules: Vec<&Arc<dyn Module>> = self.shared.registry.iter().collect();
        for module in modules.into_iter().rev() {
            module.on_unload().await;
        }
        drained
    }
}

async fn reaper(shared: Arc<Shared>) {
    let mut interval = tokio::time::interval(shared.config.reap_every);
    interval.tick().await;
    loop {
        tokio::select! {
            () = shared.cancel.cancelled() => return,
            _ = interval.tick() => {}
        }
        let idle_after = shared.config.idle_after;
        shared.guilds.retain(|_, lanes| {
            lanes.state.pending.load(Ordering::Acquire) > 0 || lanes.state.idle_for() < idle_after
        });
    }
}

async fn lane_worker(
    shared: Arc<Shared>,
    guild: GuildId,
    state: Arc<GuildState>,
    mut receiver: mpsc::Receiver<Job>,
) {
    loop {
        let job = tokio::select! {
            biased;
            () = shared.abort.cancelled() => break,
            job = receiver.recv() => job,
        };
        let Some(mut job) = job else { break };
        if job.claim.swap(true, Ordering::AcqRel) {
            // It was answered as busy while it waited, so it is not run.
            settle(&shared, &state, &job);
            continue;
        }
        if let Some(recorded) = job.recorded.take() {
            // The wait runs from arrival, so queue time counts; past `RECORD_WAIT` the message goes to the modules without waiting for the history.
            if let Ok(Ok(recorded)) =
                tokio::time::timeout_at(job.enqueued + RECORD_WAIT, recorded).await
            {
                // The history hands back the event as it changed it (see `GuildHooks::message`).
                job.event = Arc::new(recorded);
            }
        }
        metrics::histogram!("closure_event_queue_seconds")
            .record(job.enqueued.elapsed().as_secs_f64());
        let handled = AssertUnwindSafe(handle_event(&shared, guild, &state, &job.event))
            .catch_unwind()
            .await;
        match handled {
            Ok(outcome) => {
                if let (Some(sender), Some(outcome)) = (job.outcome.take(), outcome) {
                    // Nobody waiting any more is fine: the job is then handed out again.
                    let _ = sender.send(outcome);
                }
            }
            Err(_) => {
                // handle_event isolates module panics itself; reaching this is a dispatcher bug, and the lane must survive it.
                tracing::error!(%guild, kind = job.event.kind().as_str(), "dispatcher panicked while handling an event");
            }
        }
        settle(&shared, &state, &job);
    }
    // Jobs still queued when the lane was told to stop would be dropped with the receiver and never counted off, leaving `pending` (and so `flush`) stuck for good.
    drain_closed(&mut receiver, |job| settle(&shared, &state, &job)).await;
}

/// Closes `receiver` and hands every message that was or will be sent to `each`.
/// `try_recv` is not enough: a sender that took its capacity but has not pushed the message yet looks like an empty queue, and its message would be dropped unseen. `recv` returns `None` only once all such senders are done.
async fn drain_closed<T>(receiver: &mut mpsc::Receiver<T>, mut each: impl FnMut(T)) {
    receiver.close();
    while let Some(message) = receiver.recv().await {
        each(message);
    }
}

/// Counts an accepted job off once it was handled or discarded.
fn settle(shared: &Shared, state: &GuildState, job: &Job) {
    state.finish(job.share);
    shared.pending_total.fetch_sub(1, Ordering::AcqRel);
}

/// Says that events are dropped because the guild's queue is full, but not for every one of them (see [`QUEUE_FULL_LOG_EVERY`]); returns whether it said so.
fn log_queue_full(state: &GuildState, guild: GuildId, kind: &str) -> bool {
    let Some(held_back) = state.queue_full_log.pass() else {
        return false;
    };
    tracing::warn!(%guild, kind, held_back, "events are dropped: the guild's queue is full");
    true
}

impl Shared {
    fn is_wedged(&self, module: &ModuleId) -> bool {
        self.wedged
            .get(module)
            .is_some_and(|count| count.load(Ordering::Acquire) > 0)
    }

    /// Takes note of an aborted call that did not stop: it blocks a thread and keeps running until it returns on its own. The module gets no new calls meanwhile, or each would take another worker thread until the runtime has none left.
    fn wedge<T: Send + 'static>(&self, module: &ModuleId, task: JoinHandle<T>) {
        let count = Arc::clone(&*self.wedged.entry(module.clone()).or_default());
        let now = count.fetch_add(1, Ordering::AcqRel) + 1;
        metrics::gauge!("closure_module_wedged_calls", "module" => module.to_string())
            .set(f64::from(u32::try_from(now).unwrap_or(u32::MAX)));
        if now == 1 {
            tracing::error!(%module, "a module blocks a thread; it gets no new calls until its running ones return");
        }
        let module = module.clone();
        tokio::spawn(async move {
            // Ends when the blocked call finally returns and the abort takes effect.
            let _ = task.await;
            let left = count.fetch_sub(1, Ordering::AcqRel) - 1;
            metrics::gauge!("closure_module_wedged_calls", "module" => module.to_string())
                .set(f64::from(u32::try_from(left).unwrap_or(u32::MAX)));
            if left == 0 {
                tracing::warn!(%module, "a module that blocked a thread has returned; it gets calls again");
            }
        });
    }
}

/// Aborts a module task and waits until it is really gone: `abort` only requests cancellation, and the modules must not be unloaded while a handler (or its destructors) still runs; returns whether it stopped.
async fn stop_task<T>(task: &mut JoinHandle<T>, module: &ModuleId) -> bool {
    task.abort();
    let stopped = tokio::time::timeout(TASK_STOP_WAIT, task).await.is_ok();
    if !stopped {
        tracing::error!(%module, "a module task did not stop after being aborted; it is blocking a thread");
    }
    stopped
}

async fn handle_event(
    shared: &Arc<Shared>,
    guild: GuildId,
    state: &Arc<GuildState>,
    event: &Arc<Event>,
) -> Option<JobOutcome> {
    match &**event {
        Event::Command(invocation) => {
            let owner = shared.registry.command_owner(&invocation.command);
            if owner.is_some() {
                handle_interaction(shared, guild, state, event, owner, invocation, None).await;
            } else {
                let dynamic_owner = shared
                    .dynamic_command_aliases
                    .get(&guild)
                    .and_then(|aliases| aliases.get(&invocation.command).map(Arc::clone));
                let dynamic_alias = dynamic_owner.as_ref().map(|_| invocation.command.as_str());
                handle_interaction(
                    shared,
                    guild,
                    state,
                    event,
                    dynamic_owner.as_ref(),
                    invocation,
                    dynamic_alias,
                )
                .await;
            }
            return None;
        }
        Event::ContextCommand(invocation) => {
            let kind = match invocation.target {
                ContextTarget::User(_) => ContextKind::User,
                ContextTarget::Message(_) => ContextKind::Message,
            };
            let owner = shared.registry.context_owner(&invocation.command, kind);
            handle_interaction(shared, guild, state, event, owner, invocation, None).await;
            return None;
        }
        Event::Autocomplete(query) => {
            let owner = shared.registry.command_owner(&query.command);
            handle_autocomplete(shared, guild, state, event, owner, query).await;
            return None;
        }
        Event::Component(click) | Event::DirectMessageComponent(click) => {
            let owner = shared.registry.interaction_owner(&click.custom_id);
            handle_interaction(shared, guild, state, event, owner, click, None).await;
            return None;
        }
        Event::Modal(submission) => {
            let owner = shared.registry.interaction_owner(&submission.custom_id);
            handle_interaction(shared, guild, state, event, owner, submission, None).await;
            return None;
        }
        Event::Scheduled(job) => {
            return Some(handle_job(shared, guild, state, event, job).await);
        }
        _ => {}
    }
    // Modules with the same priority run together; the groups follow each other, highest first, and a module that stops the event keeps it from the groups after its own.
    let receivers: Vec<(Arc<dyn Module>, i16)> = shared
        .registry
        .subscriptions(event.kind())
        .into_iter()
        .filter(|(_, subscription)| subscription.filter.matches(event))
        .map(|(module, subscription)| (Arc::clone(module), subscription.priority))
        .collect();
    for group in receivers.chunk_by(|a, b| a.1 == b.1) {
        let calls = group.iter().map(|(module, _)| {
            call_module(shared, guild, state, Arc::clone(module), event, None, None)
        });
        let verdicts = futures_util::future::join_all(calls).await;
        if verdicts
            .iter()
            .any(|verdict| matches!(verdict, Verdict::Done(Flow::Stop)))
        {
            break;
        }
    }
    None
}

/// A due job goes to the module that scheduled it, whatever the subscriptions say.
async fn handle_job(
    shared: &Arc<Shared>,
    guild: GuildId,
    state: &Arc<GuildState>,
    event: &Arc<Event>,
    job: &ScheduledJob,
) -> JobOutcome {
    // Not run here: the job stays queued, so it runs if the guild is allowed again.
    if shared
        .config
        .allowed_guilds
        .as_ref()
        .is_some_and(|allowed| !allowed.contains(&guild))
    {
        tracing::warn!(module = %job.module, job = %job.name, %guild, "a scheduled job is for a guild that is not allowed; it waits");
        return JobOutcome::Idle;
    }
    let Some(module) = shared.registry.get(&job.module) else {
        if shared.config.unavailable_modules.contains(&job.module) {
            tracing::warn!(module = %job.module, job = %job.name, %guild, "a scheduled job is for a module that could not be loaded; it waits");
            return JobOutcome::Idle;
        }
        return JobOutcome::Gone;
    };
    if shared
        .settings
        .module(guild, &job.module)
        .is_none_or(|settings| !settings.enabled)
    {
        return JobOutcome::Idle;
    }
    match call_module(shared, guild, state, Arc::clone(module), event, None, None).await {
        Verdict::Done(Flow::Stop) => JobOutcome::Dropped,
        Verdict::Done(_) => JobOutcome::Done,
        Verdict::Failed(error) => JobOutcome::Failed(error.to_string()),
        Verdict::Panicked => JobOutcome::Failed("the handler panicked".to_owned()),
        Verdict::TimedOut => JobOutcome::Failed("the handler timed out".to_owned()),
        Verdict::Skipped => JobOutcome::Postponed,
    }
}

/// How a module call ended, as far as the breaker and the user are concerned.
#[derive(Debug)]
enum Verdict {
    Done(Flow),
    /// The module ran but returned an error.
    Failed(ModuleError),
    Panicked,
    TimedOut,
    /// The breaker is open, the module is disabled or unknown.
    Skipped,
}

async fn call_module(
    shared: &Arc<Shared>,
    guild: GuildId,
    state: &Arc<GuildState>,
    module: Arc<dyn Module>,
    event: &Arc<Event>,
    deadline: Option<Duration>,
    dynamic_alias: Option<&str>,
) -> Verdict {
    let id = module.manifest().id.clone();
    let Some(settings) = shared.settings.module(guild, &id).filter(|s| s.enabled) else {
        return Verdict::Skipped;
    };
    if shared.is_wedged(&id) {
        metrics::counter!("closure_handler_total", "module" => id.to_string(), "result" => "wedged")
            .increment(1);
        return Verdict::Skipped;
    }
    let config = shared.config.breaker;
    let Some(ticket) = state.with_breaker(&id, |breaker| breaker.allow(Instant::now())) else {
        metrics::counter!("closure_handler_total", "module" => id.to_string(), "result" => "skipped")
            .increment(1);
        return Verdict::Skipped;
    };

    let ctx = context_for(shared, guild, &id, &settings);
    // Read per call, so a changed timeout applies to the very next event.
    let handler_timeout = shared.settings.limits(guild).handler_timeout;
    let handler_timeout = match deadline {
        Some(deadline) => handler_timeout.min(deadline),
        None => handler_timeout,
    };
    let started = Instant::now();
    let announcing = matches!(**event, Event::CaseCreated(_));
    let dynamic_alias = dynamic_alias.map(str::to_owned);
    let mut task = tokio::spawn({
        let event = Arc::clone(event);
        async move {
            let handler = async move {
                match dynamic_alias {
                    Some(alias) => module.dispatch_dynamic_command(&ctx, &event, &alias).await,
                    None => module.on_event_flow(&ctx, &event).await,
                }
            };
            HANDLING_CASE_ANNOUNCEMENT.scope(announcing, handler).await
        }
    });
    let waited = tokio::select! {
        result = tokio::time::timeout(handler_timeout, &mut task) => Some(result),
        () = shared.abort.cancelled() => None,
    };
    let Some(waited) = waited else {
        if !stop_task(&mut task, &id).await {
            shared.wedge(&id, task);
        }
        return Verdict::Skipped;
    };
    let verdict = match waited {
        Ok(Ok(Ok(flow))) => Verdict::Done(flow),
        Ok(Ok(Err(error))) => Verdict::Failed(error),
        Ok(Err(join_error)) => {
            tracing::error!(module = %id, %guild, kind = event.kind().as_str(), panic = join_error.is_panic(), "module task failed");
            Verdict::Panicked
        }
        Err(_elapsed) => {
            if !stop_task(&mut task, &id).await {
                shared.wedge(&id, task);
            }
            tracing::error!(module = %id, %guild, kind = event.kind().as_str(), timeout = ?handler_timeout, "module timed out");
            Verdict::TimedOut
        }
    };

    record_verdict(state, &id, guild, event, ticket, &verdict, &config);
    metrics::histogram!("closure_handler_seconds", "module" => id.to_string())
        .record(started.elapsed().as_secs_f64());
    verdict
}

fn valid_dynamic_command_alias(alias: &DynamicCommandAlias) -> bool {
    let valid_key = |key: &str, max_len| {
        (1..=max_len).contains(&key.len())
            && key.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
            })
    };
    valid_key(&alias.name, 32) && valid_key(&alias.description_key, 64)
}

fn context_for(
    shared: &Shared,
    guild: GuildId,
    id: &ModuleId,
    settings: &ModuleSettings,
) -> EventContext {
    let api = ApiClient::new(
        Arc::clone(&shared.api),
        settings.granted.clone(),
        id.clone(),
    )
    .with_interactions(Arc::clone(&shared.interactions))
    .with_direct_message_component_routes(Arc::clone(&shared.dm_component_routes))
    .scoped_to(guild);
    let context = EventContext::new(
        id.clone(),
        guild,
        api,
        shared.settings.locale(guild),
        shared.settings.policy(guild),
        Arc::clone(&settings.config),
        Arc::clone(&shared.translator),
    )
    .with_settings_provider(Arc::clone(&shared.settings))
    .with_permissions(shared.settings.permissions(guild))
    .with_scheduler(Scheduler::new(
        Arc::clone(&shared.scheduler),
        &settings.granted,
        id.clone(),
        guild,
    ))
    .with_store(Store::new(
        Arc::clone(&shared.storage),
        &settings.granted,
        id.clone(),
        guild,
    ))
    .with_restrictions(Store::restrictions(Arc::clone(&shared.storage), guild))
    .with_cases(Cases::new(
        Arc::clone(&shared.cases),
        &settings.granted,
        id.clone(),
        guild,
    ))
    .with_history(MessageHistory::new(
        Arc::clone(&shared.history),
        &settings.granted,
        id.clone(),
        guild,
    ))
    .with_gateway_latency(Arc::clone(&shared.config.gateway_latency))
    .with_dashboard_base_url(shared.config.dashboard_base_url.clone())
    .with_dynamic_command_changes(shared.config.dynamic_command_changes.clone());
    let context = match &shared.config.integration_secrets {
        Some(service) => context.with_integration_secrets(Arc::clone(service)),
        None => context,
    };
    match shared.config.bot_id {
        Some(bot) => context.with_bot(bot),
        None => context,
    }
}

/// Updates the breaker and logs. An error from Discord (forbidden, not found, ...) means the module did its job and Discord said no, so it does not count against the module.
fn record_verdict(
    state: &GuildState,
    id: &ModuleId,
    guild: GuildId,
    event: &Event,
    ticket: Ticket,
    verdict: &Verdict,
    config: &BreakerConfig,
) {
    let now = Instant::now();
    let (result, blame_module) = match verdict {
        Verdict::Done(_) => ("ok", false),
        Verdict::Failed(ModuleError::Discord(_)) => ("discord_error", false),
        Verdict::Failed(_) => ("error", true),
        Verdict::Panicked => ("panic", true),
        Verdict::TimedOut => ("timeout", true),
        Verdict::Skipped => return,
    };
    metrics::counter!("closure_handler_total", "module" => id.to_string(), "result" => result)
        .increment(1);

    if let Verdict::Failed(error) = verdict {
        tracing::warn!(module = %id, %guild, kind = event.kind().as_str(), %error, "module returned an error");
    }
    state.with_breaker(id, |breaker| {
        if blame_module {
            let was_open = breaker.is_open(now);
            breaker.record_failure(ticket, now, config);
            if !was_open && breaker.is_open(now) {
                tracing::error!(module = %id, %guild, "module is failing repeatedly; pausing it for this guild");
            }
        } else {
            breaker.record_success(ticket);
        }
    });
}

/// A command, click or submitted form goes to the one module that owns it; the person who sent it is told in their language if that module cannot answer.
async fn handle_interaction(
    shared: &Arc<Shared>,
    guild: GuildId,
    state: &Arc<GuildState>,
    event: &Arc<Event>,
    owner: Option<&Arc<dyn Module>>,
    invocation: &dyn InteractionRef,
    dynamic_alias: Option<&str>,
) {
    let locale = invocation
        .locale()
        .unwrap_or_else(|| shared.settings.locale(guild));
    let Some(module) = owner else {
        reply(
            shared,
            invocation,
            text(shared, locale, "error-command-failed"),
        )
        .await;
        return;
    };
    let id = module.manifest().id.clone();
    if shared
        .settings
        .module(guild, &id)
        .is_none_or(|settings| !settings.enabled)
    {
        reply(
            shared,
            invocation,
            text(shared, locale, "error-module-disabled"),
        )
        .await;
        return;
    }

    let verdict = call_module(
        shared,
        guild,
        state,
        Arc::clone(module),
        event,
        None,
        dynamic_alias,
    )
    .await;
    let message = match verdict {
        Verdict::Done(flow) if dynamic_alias.is_none() || matches!(flow, Flow::Stop) => return,
        Verdict::Done(_) => text(shared, locale, "error-command-failed"),
        Verdict::Failed(ModuleError::Discord(error)) => {
            user_message(shared.translator.as_ref(), locale, &error)
        }
        // A wrong setting is not mended by trying again: the person is told whom to ask.
        Verdict::Failed(ModuleError::Config(_)) => text(shared, locale, "error-not-set-up"),
        Verdict::Failed(_) | Verdict::Panicked | Verdict::TimedOut | Verdict::Skipped => {
            text(shared, locale, "error-command-failed")
        }
    };
    reply(shared, invocation, message).await;
}

/// Discord shows the user nothing when no choices come within three seconds, so the module gets less than that and the answer is given before Discord gives up.
const AUTOCOMPLETE_DEADLINE: Duration = Duration::from_millis(2_500);

/// An autocomplete request goes to the module that owns the command, in the same lane and under the same breaker as a command. Whatever goes wrong, the user gets no choices: Discord has no place for an error there.
async fn handle_autocomplete(
    shared: &Arc<Shared>,
    guild: GuildId,
    state: &Arc<GuildState>,
    event: &Arc<Event>,
    owner: Option<&Arc<dyn Module>>,
    query: &AutocompleteInvocation,
) {
    let Some(module) = owner else {
        return answer_without_choices(shared, query).await;
    };
    let id = module.manifest().id.clone();
    if shared
        .settings
        .module(guild, &id)
        .is_none_or(|settings| !settings.enabled)
    {
        return answer_without_choices(shared, query).await;
    }
    // A module that answered is done; one that did not, or overran the deadline, gets the empty answer.
    let verdict = call_module(
        shared,
        guild,
        state,
        Arc::clone(module),
        event,
        Some(AUTOCOMPLETE_DEADLINE),
        None,
    )
    .await;
    if !matches!(verdict, Verdict::Done(_)) {
        answer_without_choices(shared, query).await;
    }
}

async fn answer_without_choices(shared: &Shared, query: &AutocompleteInvocation) {
    let granted: CapabilitySet = [Capability::RespondToInteractions].into_iter().collect();
    let client = ApiClient::new(Arc::clone(&shared.api), granted, ModuleId::system());
    match tokio::time::timeout(REPLY_TIMEOUT, client.autocomplete(query, Vec::new())).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::warn!(%error, "could not answer an autocomplete request"),
        Err(_) => tracing::warn!("timed out answering an autocomplete request"),
    }
}

async fn answer_when_busy(
    shared: Arc<Shared>,
    guild: Option<GuildId>,
    event: Arc<Event>,
    claim: Arc<AtomicBool>,
    deadline: Instant,
) {
    tokio::select! {
        () = shared.abort.cancelled() => return,
        () = tokio::time::sleep_until(deadline) => {}
    }
    if claim.swap(true, Ordering::AcqRel) {
        // The lane took it in time.
        return;
    }
    metrics::counter!("closure_interactions_busy_total").increment(1);
    tracing::warn!(guild = ?guild, kind = event.kind().as_str(), "an interaction waited too long in its lane; it is answered as busy");
    answer_busy(&shared, guild, &event).await;
}

/// Says the bot is busy, in the invoker's language; an autocomplete gets no choices, which is all Discord takes there.
async fn answer_busy(shared: &Shared, guild: Option<GuildId>, event: &Event) {
    let invocation: &dyn InteractionRef = match event {
        Event::Command(invocation) => invocation,
        Event::ContextCommand(invocation) => invocation,
        Event::Component(click) | Event::DirectMessageComponent(click) => click,
        Event::Modal(submission) => submission,
        Event::Autocomplete(query) => return answer_without_choices(shared, query).await,
        _ => return,
    };
    let locale = invocation
        .locale()
        .or_else(|| guild.map(|guild| shared.settings.locale(guild)))
        .unwrap_or(Locale::DEFAULT);
    reply_in(
        shared,
        invocation,
        text(shared, locale, "error-busy"),
        notice::WAIT,
    )
    .await;
}

fn text(shared: &Shared, locale: Locale, key: &str) -> String {
    shared
        .translator
        .translate(locale, CORE_NAMESPACE, key, &Args::new())
}

/// Tells the invoker something went wrong; if the module already acknowledged the command, a follow-up is used. Failures here are only logged, as nobody is left to tell.
async fn reply(shared: &Shared, invocation: &dyn InteractionRef, message: String) {
    reply_in(shared, invocation, message, notice::ERROR).await;
}

/// [`reply`] as an embed of `color`.
async fn reply_in(shared: &Shared, invocation: &dyn InteractionRef, message: String, color: u32) {
    // A text command has no interaction to answer privately: what the host says is a notice in the channel, taken back after a while.
    if invocation.token().text_command_message().is_some() {
        notice_in_channel(shared, invocation.token(), message, color);
        return;
    }
    let granted: CapabilitySet = [Capability::RespondToInteractions].into_iter().collect();
    let client = ApiClient::new(Arc::clone(&shared.api), granted, ModuleId::system());
    let reply = InteractionReply {
        content: None,
        embeds: vec![notice::embed(&message, color)],
        components: Vec::new(),
        ephemeral: true,
    };
    let attempt = async {
        if client.respond(invocation, reply.clone()).await.is_err() {
            client.followup(invocation, reply).await
        } else {
            Ok(())
        }
    };
    match tokio::time::timeout(REPLY_TIMEOUT, attempt).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::warn!(%error, "could not tell the user a command failed"),
        Err(_) => tracing::warn!("timed out telling the user a command failed"),
    }
}

/// Posts a host notice in the channel of a text command, as a reply, and takes it back after `NOTICE_LIFETIME`; at most `MAX_NOTICES` are shown at once, and past that one is skipped.
fn notice_in_channel(shared: &Shared, token: &InteractionToken, message: String, color: u32) {
    if shared.closing.load(Ordering::Acquire) {
        return;
    }
    let Some((channel, invoker)) = token.text_command_message() else {
        return;
    };
    let Ok(place) = Arc::clone(&shared.notices).try_acquire_owned() else {
        tracing::debug!("too many notices about text commands are shown; one is skipped");
        return;
    };
    let show = Action::SendMessage {
        channel_id: channel,
        content: None,
        embeds: vec![notice::embed(&message, color)],
        reply_to: Some(invoker),
        mentions: MentionPolicy::default(),
        silent: true,
    };
    let api = Arc::clone(&shared.api);
    let cancel = shared.cancel.clone();
    shared.tracker.spawn(async move {
        let _place = place;
        let Ok(Outcome::Message(sent)) = api.execute(show).await else {
            tracing::debug!("could not show a notice about a text command");
            return;
        };
        tokio::select! {
            () = cancel.cancelled() => {}
            () = tokio::time::sleep(NOTICE_LIFETIME) => {
                let take_back = Action::DeleteMessage {
                    channel_id: channel,
                    message_id: sent.id,
                    reason: Reason::truncated(&message),
                };
                if let Err(error) = api.execute(take_back).await {
                    tracing::debug!(%error, "could not take back a notice about a text command");
                }
            }
        }
    });
}

#[cfg(test)]
mod dynamic_alias_validation_tests {
    use super::*;

    #[test]
    fn validates_dynamic_alias_name_and_description_key() {
        let alias = |name: &str, description_key: &str| DynamicCommandAlias {
            name: name.to_owned(),
            description_key: description_key.to_owned(),
        };

        assert!(valid_dynamic_command_alias(&alias("tag-1", "command-tag")));
        assert!(!valid_dynamic_command_alias(&alias("Tag", "command-tag")));
        assert!(!valid_dynamic_command_alias(&alias(
            &"a".repeat(33),
            "command-tag"
        )));
        assert!(!valid_dynamic_command_alias(&alias("tag", &"a".repeat(65))));
    }
}

#[cfg(test)]
#[path = "dispatcher_tests.rs"]
mod tests;
