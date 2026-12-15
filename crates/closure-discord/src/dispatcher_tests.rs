use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use closure_core::action::{Action, InteractionResponse};
use closure_core::capability::{Capability, CapabilitySet};
use closure_core::client::{ApiClient, DiscordApi};
use closure_core::error::{DiscordError, ModuleError};
use closure_core::event::ModalSubmission;
use closure_core::event::{
    ChannelId, CommandInvocation, CommandOption, CommandOptionValue, ComponentInvocation, Event,
    EventKind, InteractionToken, MessageInfo, UserInfo,
};
use closure_core::history::{HistoryBackend, MemoryHistory, SavedMessage};
use closure_core::interaction::{
    DirectMessageComponentRoute, DirectMessageComponentRoutes, InteractionGuilds,
};
use closure_core::latency::GatewayLatency;
use closure_core::locale::Locale;
use closure_core::module::{
    CommandSpec, EventContext, Module, ModuleId, ModuleManifest, OptionKind, OptionSpec,
};
use closure_core::settings::{GuildPolicy, RuntimeLimits, SettingsProvider};
use closure_core::subscription::Subscription;
use closure_core::testing::{MockApi, StaticSettings};
use closure_i18n::TranslatorBuilder;
use serde_json::json;
use tokio::sync::{Barrier, Semaphore};
use twilight_model::channel::message::Component;
use twilight_model::channel::message::component::{ActionRow, TextInput, TextInputStyle};
use twilight_model::guild::Permissions;
use twilight_model::id::Id;

use super::*;

const GUILD: u64 = 1;

#[derive(Clone)]
enum Behavior {
    Ok,
    Fail,
    Misconfigured,
    Forbidden,
    Panic,
    Hang,
    /// Hangs, and needs a moment of real (blocking) work to be torn down once aborted.
    SlowToStop,
    /// Blocks its thread (no `await`) for this long: nothing can abort that.
    BlockThread(Duration),
    /// Blocks until a permit is available.
    Gate(Arc<Semaphore>),
    /// Waits for another handler to arrive: only completes if two run at the same time.
    Rendezvous(Arc<Barrier>),
    /// Sleeps `id % 3` milliseconds, so naive parallelism would reorder events.
    Staggered,
    TryBan,
    /// Answers the command it received, then tries a token it was never given.
    RespondThenForge,
    /// Keeps the client of a message event, then replays it on a command of another guild.
    HoldThenReplay,
    /// Logs the guild policy the module was given.
    ReadPolicy,
    /// Logs the bot's own user id as the context carries it.
    ReadBot,
    /// Logs the Gateway latency summary the context carries, if any.
    ReadGatewayLatency,
    /// Counts the events it sees in its own storage and logs the total.
    CountEvents,
    /// Answers the click it got, then tries a token it was never given.
    RespondToClick,
    /// Schedules another job from the job it got.
    ScheduleAnother,
    /// Records a case for the message it got and logs the guild and the case's number.
    RecordCase,
    /// Like `RecordCase`, but only for messages, so a module that also gets the case announcements does not record one for each.
    RecordCaseOnMessage,
    /// Logs the content of the kept message it was told about, or why it cannot read it.
    ReadHistoryOfMessage,
    /// Logs the command, subcommand and options of a command it gets.
    LogCommand,
    LogModal,
    /// Asks for a form in answer to the command.
    AskForForm,
    /// Answers the command with a message and logs whether Discord took the answer.
    AnswerCommand,
}

struct Probe {
    manifest: ModuleManifest,
    log: Arc<Mutex<Vec<String>>>,
    behavior: Mutex<Behavior>,
    running: AtomicUsize,
    max_running: AtomicUsize,

    /// How many handlers were still running when `on_unload` started.
    running_at_unload: AtomicUsize,
    /// A client a module kept from an earlier event.
    held: Mutex<Option<ApiClient>>,
    /// The log entries say which module made them, for tests that look at the order across modules, which share one log.
    prefixed: bool,
    /// The module keeps the lower priorities from the events it handles.
    stops: AtomicBool,
}

impl Probe {
    fn new(id: &str, events: &[EventKind], capabilities: &[Capability]) -> Arc<Self> {
        let manifest = ModuleManifest::new(ModuleId::new(id).unwrap(), id, "0.1.0")
            .events(events.iter().copied())
            .capabilities(capabilities.iter().copied());
        Arc::new(Self {
            manifest,
            log: Arc::new(Mutex::new(Vec::new())),
            behavior: Mutex::new(Behavior::Ok),
            running: AtomicUsize::new(0),
            max_running: AtomicUsize::new(0),
            running_at_unload: AtomicUsize::new(usize::MAX),
            held: Mutex::new(None),
            prefixed: false,
            stops: AtomicBool::new(false),
        })
    }

    /// A module with one subscription, writing to the log all such modules share.
    fn subscribed(
        id: &str,
        subscription: Subscription,
        log: &Arc<Mutex<Vec<String>>>,
    ) -> Arc<Self> {
        let manifest =
            ModuleManifest::new(ModuleId::new(id).unwrap(), id, "0.1.0").subscribe(subscription);
        Arc::new(Self {
            manifest,
            log: Arc::clone(log),
            behavior: Mutex::new(Behavior::Ok),
            running: AtomicUsize::new(0),
            max_running: AtomicUsize::new(0),
            running_at_unload: AtomicUsize::new(usize::MAX),
            held: Mutex::new(None),
            prefixed: true,
            stops: AtomicBool::new(false),
        })
    }

    /// A log entry, saying whose it is when several modules share the log.
    fn entry(&self, text: String) -> String {
        if self.prefixed {
            format!("{}:{text}", self.manifest.id)
        } else {
            text
        }
    }

    fn stop_events(&self) {
        self.stops.store(true, Ordering::SeqCst);
    }

    fn with_command(id: &str, command: &str) -> Arc<Self> {
        let mut probe = Self::new(id, &[], &[]);
        Arc::get_mut(&mut probe)
            .unwrap()
            .manifest
            .commands
            .push(CommandSpec {
                name: command.into(),
                options: vec![],
                subcommands: vec![],
                default_member_permissions: None,
            });
        probe
    }

    fn set(&self, behavior: Behavior) {
        *self.behavior.lock().unwrap() = behavior;
    }

    /// Keeps the client of a message event, then replays it on a command of another guild, also with a record of interactions of its own making.
    async fn hold_then_replay(&self, ctx: &EventContext, event: &Event) {
        match event {
            Event::MessageCreated(_) => {
                *self.held.lock().unwrap() = Some(ctx.api.clone());
            }
            Event::Command(invocation) => {
                let held = self.held.lock().unwrap().clone().expect("a held client");
                let reply = || InteractionReply {
                    content: Some("pong".into()),
                    embeds: vec![],
                    components: Vec::new(),
                    ephemeral: true,
                };
                let plain = held.respond(invocation, reply()).await;
                // In this record the token belongs to the guild the held client is bound to.
                let own_record = Arc::new(InteractionGuilds::default());
                assert!(
                    own_record
                        .register(&invocation.token, Id::new(GUILD))
                        .is_recorded()
                );
                let forged = held
                    .clone()
                    .with_interactions(own_record)
                    .respond(invocation, reply())
                    .await;
                self.log.lock().unwrap().push(format!(
                    "plain:{} forged:{}",
                    matches!(plain, Err(DiscordError::Forbidden(_))),
                    matches!(forged, Err(DiscordError::Forbidden(_)))
                ));
            }
            _ => {}
        }
    }

    /// Answers the click it got, then tries a token it was never given.
    async fn respond_to_click(&self, ctx: &EventContext, event: &Event) -> Result<(), ModuleError> {
        let (Event::Component(click) | Event::DirectMessageComponent(click)) = event else {
            return Ok(());
        };
        let reply = || InteractionReply {
            content: Some("ok".into()),
            ..InteractionReply::default()
        };
        let own = ctx.api.respond(click, reply()).await;
        let forged = ctx
            .api
            .followup(
                &closure_core::event::ComponentInvocation {
                    token: InteractionToken::new("a-token-of-another-guild"),
                    ..click.clone()
                },
                reply(),
            )
            .await;
        self.log.lock().unwrap().push(format!(
            "answered:{} forged:{}",
            own.is_ok(),
            matches!(forged, Err(DiscordError::Forbidden(_)))
        ));
        Ok(())
    }

    fn read_policy(&self, ctx: &EventContext) {
        let policy = ctx.policy();
        self.log.lock().unwrap().push(format!(
            "policy:{:?}:{}",
            policy.log_channel.map(Id::get),
            policy.is_moderator(&[Id::new(5)])
        ));
    }

    /// Schedules another job, a minute from now.
    async fn schedule_another(&self, ctx: &EventContext) -> Result<(), ModuleError> {
        ctx.scheduler()
            .job("again", &1)
            .map_err(|error| ModuleError::other(error.to_string()))?
            .after(Duration::from_secs(60))
            .await
            .map_err(|error| ModuleError::other(error.to_string()))
    }

    /// Records a case against the author of the message and logs its number.
    async fn record_case(&self, ctx: &EventContext) -> Result<(), ModuleError> {
        let case = ctx
            .cases()
            .create(closure_core::cases::NewCase {
                source: closure_core::cases::CaseSource::Command,
                kind: closure_core::cases::CaseKind::new("warn").unwrap(),
                target: Id::new(9),
                moderator: Id::new(8),
                reason: None,
                expires_at: None,
            })
            .await
            .map_err(|error| ModuleError::other(error.to_string()))?;
        self.log
            .lock()
            .unwrap()
            .push(format!("case:{}:{}", ctx.guild_id, case.number));
        Ok(())
    }

    /// Counts the events in the module's own storage and logs the total.
    async fn count_events(&self, ctx: &EventContext) -> Result<(), ModuleError> {
        let total = ctx
            .store()
            .counter_add("seen", 1_u64, 1)
            .await
            .map_err(|error| ModuleError::other(error.to_string()))?;
        self.log.lock().unwrap().push(format!("count:{total}"));
        Ok(())
    }

    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn running(&self) -> usize {
        self.running.load(Ordering::SeqCst)
    }

    fn max_running(&self) -> usize {
        self.max_running.load(Ordering::SeqCst)
    }
}

fn label(event: &Event) -> String {
    match event {
        Event::MessageCreated(message) => format!("msg:{}", message.id),
        Event::DirectMessageComponent(click) => format!("dm_component:{}", click.guild_id),
        other => other.kind().as_str().to_owned(),
    }
}

// The probe has one arm per behaviour, so its `on_event` grows with every test that needs one.
#[allow(clippy::too_many_lines)]
#[async_trait]
impl Module for Probe {
    fn manifest(&self) -> &ModuleManifest {
        &self.manifest
    }

    async fn on_load(&self) -> Result<(), ModuleError> {
        self.log.lock().unwrap().push(self.entry("load".into()));
        Ok(())
    }

    async fn on_event(&self, ctx: &EventContext, event: &Event) -> Result<(), ModuleError> {
        /// Counts a handler as running until it finishes *or is dropped* (aborted).
        struct Running<'a>(&'a AtomicUsize);
        impl Drop for Running<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        let _running = Running(&self.running);
        self.max_running.fetch_max(running, Ordering::SeqCst);
        self.log.lock().unwrap().push(self.entry(label(event)));

        let behavior = self.behavior.lock().unwrap().clone();
        match behavior {
            Behavior::Ok => Ok(()),
            Behavior::Fail => Err(ModuleError::other("boom")),
            Behavior::Misconfigured => Err(ModuleError::Config("x is not a channel".into())),
            Behavior::Forbidden => Err(DiscordError::Forbidden("nope".into()).into()),
            Behavior::Panic => panic!("module bug"),
            Behavior::Hang => {
                tokio::time::sleep(Duration::from_secs(3600)).await;
                Ok(())
            }
            Behavior::SlowToStop => {
                /// Dropped (on abort) before the `Running` guard above.
                struct SlowDrop;
                impl Drop for SlowDrop {
                    fn drop(&mut self) {
                        std::thread::sleep(Duration::from_millis(150));
                    }
                }
                let _slow = SlowDrop;
                tokio::time::sleep(Duration::from_secs(3600)).await;
                Ok(())
            }
            Behavior::BlockThread(duration) => {
                std::thread::sleep(duration);
                Ok(())
            }
            Behavior::Gate(gate) => {
                let _permit = gate.acquire().await.unwrap();
                Ok(())
            }
            Behavior::Rendezvous(barrier) => {
                barrier.wait().await;
                Ok(())
            }
            Behavior::Staggered => {
                let Event::MessageCreated(message) = event else {
                    return Ok(());
                };
                tokio::time::sleep(Duration::from_millis(message.id.get() % 3)).await;
                Ok(())
            }
            Behavior::CountEvents => self.count_events(ctx).await,
            Behavior::RespondToClick => self.respond_to_click(ctx, event).await,
            Behavior::ScheduleAnother => self.schedule_another(ctx).await,
            Behavior::RecordCase => self.record_case(ctx).await,
            Behavior::RecordCaseOnMessage => match event {
                Event::MessageCreated(_) => self.record_case(ctx).await,
                _ => Ok(()),
            },
            Behavior::ReadHistoryOfMessage => {
                let Event::MessageCreated(message) = event else {
                    return Ok(());
                };
                let line = match ctx.history().get(message.channel_id, message.id).await {
                    Ok(Some(saved)) => format!("history:{}", saved.content),
                    Ok(None) => "history:none".to_owned(),
                    Err(error) => format!("history:error:{error}"),
                };
                self.log.lock().unwrap().push(line);
                Ok(())
            }
            Behavior::LogModal => {
                if let Event::Modal(submission) = event {
                    self.log.lock().unwrap().push(format!(
                        "modal:{}:{}:{}",
                        submission.guild_id.get(),
                        submission.custom_id,
                        submission.user.id.get()
                    ));
                }
                Ok(())
            }
            Behavior::LogCommand => {
                if let Event::Command(invocation) = event {
                    self.log.lock().unwrap().push(format!(
                        "command:{}:{:?}:{:?}",
                        invocation.command, invocation.subcommand, invocation.options
                    ));
                }
                Ok(())
            }
            Behavior::AskForForm => {
                let Event::Command(invocation) = event else {
                    return Ok(());
                };
                // `label` is deprecated, but a text input has to be built with it.
                #[allow(deprecated)]
                let input = Component::ActionRow(ActionRow {
                    id: None,
                    components: vec![Component::TextInput(TextInput {
                        id: None,
                        custom_id: "warn:reason".into(),
                        label: None,
                        max_length: None,
                        min_length: None,
                        placeholder: None,
                        required: None,
                        style: TextInputStyle::Short,
                        value: None,
                    })],
                });
                let spec = closure_core::action::ModalSpec {
                    custom_id: "warn:form".into(),
                    title: "Warn".into(),
                    components: vec![closure_core::action::ModalComponent::from(input)],
                };
                Ok(ctx.api.modal(invocation, spec).await?)
            }
            Behavior::AnswerCommand => {
                let Event::Command(invocation) = event else {
                    return Ok(());
                };
                let reply = InteractionReply {
                    content: Some("done".into()),
                    ..InteractionReply::default()
                };
                let outcome = match ctx.api.respond(invocation, reply).await {
                    Ok(()) => "ok",
                    Err(DiscordError::Forbidden(_)) => "forbidden",
                    Err(_) => "other",
                };
                self.log.lock().unwrap().push(format!("answered:{outcome}"));
                Ok(())
            }
            Behavior::ReadPolicy => {
                self.read_policy(ctx);
                Ok(())
            }
            Behavior::ReadBot => {
                self.log
                    .lock()
                    .unwrap()
                    .push(format!("bot:{:?}", ctx.bot().map(Id::get)));
                Ok(())
            }
            Behavior::ReadGatewayLatency => {
                let summary = ctx
                    .gateway_latency()
                    .map(|summary| (summary.samples, summary.mean.as_millis()));
                self.log
                    .lock()
                    .unwrap()
                    .push(format!("latency:{summary:?}"));
                Ok(())
            }
            Behavior::HoldThenReplay => {
                self.hold_then_replay(ctx, event).await;
                Ok(())
            }
            Behavior::RespondThenForge => {
                let Event::Command(invocation) = event else {
                    return Ok(());
                };
                let reply = || InteractionReply {
                    content: Some("pong".into()),
                    embeds: vec![],
                    components: Vec::new(),
                    ephemeral: true,
                };
                let own = ctx.api.respond(invocation, reply()).await;
                let forged = ctx
                    .api
                    .followup(
                        &CommandInvocation {
                            token: InteractionToken::new("a-token-of-another-guild"),
                            ..invocation.clone()
                        },
                        reply(),
                    )
                    .await;
                self.log.lock().unwrap().push(format!(
                    "own:{} forged:{}",
                    own.is_ok(),
                    matches!(forged, Err(DiscordError::Forbidden(_)))
                ));
                Ok(())
            }
            Behavior::TryBan => {
                let outcome = ctx.api.ban(Id::new(GUILD), Id::new(9), 0, reason()).await;
                self.log.lock().unwrap().push(match outcome {
                    Ok(()) => "ban:sent".to_owned(),
                    Err(DiscordError::CapabilityDenied(_)) => "ban:denied".to_owned(),
                    Err(other) => format!("ban:{other}"),
                });
                Ok(())
            }
        }
    }

    async fn on_event_flow(&self, ctx: &EventContext, event: &Event) -> Result<Flow, ModuleError> {
        self.on_event(ctx, event).await?;
        Ok(if self.stops.load(Ordering::SeqCst) {
            Flow::Stop
        } else {
            Flow::Continue
        })
    }

    async fn on_unload(&self) {
        self.running_at_unload
            .store(self.running(), Ordering::SeqCst);
        self.log.lock().unwrap().push(self.entry("unload".into()));
    }
}

fn reason() -> closure_core::action::Reason {
    closure_core::action::Reason::new("test").unwrap()
}

fn user(id: u64) -> UserInfo {
    UserInfo {
        id: Id::new(id),
        name: "user".into(),
        bot: false,
    }
}

fn message(channel: u64, id: u64) -> Event {
    Event::MessageCreated(MessageInfo {
        removed_attachments: Vec::new(),
        previous_content: None,
        id: Id::new(id),
        channel_id: Id::new(channel),
        guild_id: Id::new(GUILD),
        author: user(7),
        author_roles: vec![],
        content: String::new(),
        mentioned_users: vec![],
        mentions_everyone: false,
        mentioned_roles: Vec::new(),
        attachments: Vec::new(),
        embed_count: 0,
        embeds_text: String::new(),
        sticker_count: 0,
        reply_to: None,
        from_webhook: false,
        created_at: 0,
        edited_at: None,
    })
}

fn message_in(guild: u64, channel: u64, id: u64) -> Event {
    let Event::MessageCreated(mut info) = message(channel, id) else {
        unreachable!("`message` makes a message");
    };
    info.guild_id = Id::new(guild);
    Event::MessageCreated(info)
}

fn command(name: &str, locale: Option<Locale>) -> Event {
    Event::Command(CommandInvocation {
        interaction_id: Id::new(50),
        application_id: Id::new(60),
        token: InteractionToken::new("tok"),
        guild_id: Id::new(GUILD),
        channel_id: Id::new(3),
        user: user(7),
        roles: vec![],
        invoker_permissions: Permissions::empty(),
        locale,
        command: name.into(),
        subcommand: None,
        options: vec![],
    })
}

fn limits(queue_capacity: usize, concurrency: usize) -> RuntimeLimits {
    RuntimeLimits {
        handler_timeout: Duration::from_millis(100),
        queue_capacity,
        concurrency,
    }
}

struct Harness {
    dispatcher: Dispatcher,
    api: Arc<MockApi>,
    storage: Arc<MemoryStorage>,
}

async fn harness(
    probes: &[(&Arc<Probe>, bool)],
    limits: RuntimeLimits,
    config: DispatcherConfig,
) -> Harness {
    let registry = Arc::new(
        ModuleRegistry::new(
            probes
                .iter()
                .map(|(probe, _)| Arc::clone(*probe) as Arc<dyn Module>)
                .collect(),
        )
        .unwrap(),
    );
    let mut settings = StaticSettings::new(probes.iter().map(|(probe, enabled)| {
        (
            probe.manifest.id.clone(),
            ModuleSettings {
                enabled: *enabled,
                config: Arc::new(json!({})),
                granted: probe.manifest.capabilities.clone(),
            },
        )
    }));
    settings.limits = limits;
    let api = Arc::new(MockApi::default());
    let storage = Arc::new(MemoryStorage::default());
    let translator = Arc::new(TranslatorBuilder::new().unwrap().build());
    let dispatcher = Dispatcher::start_with_storage(
        registry,
        Arc::new(settings),
        Arc::clone(&api) as Arc<dyn DiscordApi>,
        translator,
        config,
        Arc::clone(&storage) as Arc<dyn StorageBackend>,
    )
    .await
    .unwrap();
    Harness {
        dispatcher,
        api,
        storage,
    }
}

async fn harness_with_history(
    probes: &[(&Arc<Probe>, bool)],
    limits: RuntimeLimits,
    config: DispatcherConfig,
    history: Arc<dyn HistoryBackend>,
) -> Harness {
    let registry = Arc::new(
        ModuleRegistry::new(
            probes
                .iter()
                .map(|(probe, _)| Arc::clone(*probe) as Arc<dyn Module>)
                .collect(),
        )
        .unwrap(),
    );
    let mut settings = StaticSettings::new(probes.iter().map(|(probe, enabled)| {
        (
            probe.manifest.id.clone(),
            ModuleSettings {
                enabled: *enabled,
                config: Arc::new(json!({})),
                granted: probe.manifest.capabilities.clone(),
            },
        )
    }));
    settings.limits = limits;
    let api = Arc::new(MockApi::default());
    let storage = Arc::new(MemoryStorage::default());
    let translator = Arc::new(TranslatorBuilder::new().unwrap().build());
    let dispatcher = Dispatcher::start_with_services(
        registry,
        Arc::new(settings),
        Arc::clone(&api) as Arc<dyn DiscordApi>,
        translator,
        config,
        Arc::clone(&storage) as Arc<dyn StorageBackend>,
        Arc::new(MemoryScheduler::default()),
        Arc::new(MemoryCases::default()),
        history,
    )
    .await
    .unwrap();
    Harness {
        dispatcher,
        api,
        storage,
    }
}

fn messages_only(id: &str) -> Arc<Probe> {
    Probe::new(id, &[EventKind::MessageCreated], &[])
}

#[tokio::test]
async fn only_subscribed_and_enabled_modules_receive_an_event() {
    let subscribed = messages_only("subscribed");
    let off = messages_only("off");
    let other = Probe::new("other", &[EventKind::BanAdded], &[]);
    let h = harness(
        &[(&subscribed, true), (&off, false), (&other, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(message(3, 100));
    h.dispatcher.flush().await;

    assert_eq!(subscribed.log(), ["load", "msg:100"]);
    assert_eq!(off.log(), ["load"]);
    assert_eq!(other.log(), ["load"]);
}

#[tokio::test(start_paused = true)]
async fn events_of_one_channel_keep_their_order_despite_uneven_handler_times() {
    let probe = messages_only("order");
    probe.set(Behavior::Staggered);
    let h = harness(
        &[(&probe, true)],
        limits(256, 8),
        DispatcherConfig::default(),
    )
    .await;

    for id in 1..=30 {
        h.dispatcher.dispatch(message(3, id));
    }
    h.dispatcher.flush().await;

    let expected: Vec<String> = std::iter::once("load".to_owned())
        .chain((1..=30).map(|id| format!("msg:{id}")))
        .collect();
    assert_eq!(probe.log(), expected);
    assert_eq!(
        probe.max_running(),
        1,
        "one channel is never handled concurrently"
    );
}

fn channels_on_different_lanes(lanes: usize) -> (u64, u64) {
    let first = 100;
    let second = (101..1000)
        .find(|candidate| lane_index(*candidate, lanes) != lane_index(first, lanes))
        .expect("some channel id maps to another lane");
    (first, second)
}

#[tokio::test]
async fn different_channels_are_handled_in_parallel() {
    let probe = messages_only("parallel");
    probe.set(Behavior::Rendezvous(Arc::new(Barrier::new(2))));
    let h = harness(
        &[(&probe, true)],
        limits(64, 8),
        DispatcherConfig::default(),
    )
    .await;
    let (a, b) = channels_on_different_lanes(8);

    h.dispatcher.dispatch(message(a, 1));
    h.dispatcher.dispatch(message(b, 2));

    // Each handler waits for the other; serial processing would hit the module timeout and both would count as failures instead of finishing together.
    tokio::time::timeout(Duration::from_secs(5), async {
        while probe.max_running() < 2 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("handlers never ran at the same time");
    h.dispatcher.flush().await;
}

#[tokio::test]
async fn the_guild_wide_budget_drops_new_events_instead_of_growing() {
    let probe = messages_only("slow");
    let gate = Arc::new(Semaphore::new(0));
    probe.set(Behavior::Gate(Arc::clone(&gate)));
    let mut slow_limits = limits(3, 1);
    slow_limits.handler_timeout = Duration::from_secs(30);
    let h = harness(&[(&probe, true)], slow_limits, DispatcherConfig::default()).await;

    h.dispatcher.dispatch(message(3, 1));
    while probe.log().len() < 2 {
        tokio::task::yield_now().await;
    }
    for id in 2..=6 {
        h.dispatcher.dispatch(message(3, id));
    }
    assert_eq!(
        h.dispatcher.pending(),
        3,
        "the budget counts running and waiting events"
    );

    gate.add_permits(100);
    h.dispatcher.flush().await;
    assert_eq!(probe.log(), ["load", "msg:1", "msg:2", "msg:3"]);
}

#[tokio::test]
async fn a_case_is_announced_even_while_a_flood_fills_the_guilds_queue() {
    let probe = Probe::new(
        "counter",
        &[EventKind::MessageCreated, EventKind::CaseCreated],
        &[],
    );
    let gate = Arc::new(Semaphore::new(0));
    probe.set(Behavior::Gate(Arc::clone(&gate)));
    let mut slow_limits = limits(3, 1);
    slow_limits.handler_timeout = Duration::from_secs(30);
    let h = harness(&[(&probe, true)], slow_limits, DispatcherConfig::default()).await;

    for id in 1..=3 {
        assert!(h.dispatcher.try_dispatch(message(3, id)));
    }
    assert!(
        !h.dispatcher.try_dispatch(message(3, 4)),
        "the messages have used the budget"
    );
    assert!(
        h.dispatcher.try_dispatch(case_announced()),
        "a case has its own share of the budget"
    );

    gate.add_permits(100);
    h.dispatcher.flush().await;
    assert_eq!(
        probe.log(),
        ["load", "msg:1", "msg:2", "msg:3", "case_created"]
    );
    let lanes = h.dispatcher.shared.guilds.get(&Id::new(GUILD)).unwrap();
    assert_eq!(lanes.state.queued_cases.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn one_busy_channel_may_use_the_whole_budget_of_the_guild() {
    let probe = messages_only("hot");
    let gate = Arc::new(Semaphore::new(0));
    probe.set(Behavior::Gate(Arc::clone(&gate)));
    let mut wide = limits(8, 8);
    wide.handler_timeout = Duration::from_secs(30);
    let h = harness(&[(&probe, true)], wide, DispatcherConfig::default()).await;

    // Every event concerns the same channel, so they all share one of the eight lanes.
    for id in 1..=20 {
        h.dispatcher.dispatch(message(3, id));
    }
    assert_eq!(
        h.dispatcher.pending(),
        8,
        "a lane is not limited to its share of the budget"
    );

    gate.add_permits(100);
    h.dispatcher.flush().await;
    assert_eq!(probe.log().len(), 1 + 8);
}

#[tokio::test]
async fn commands_are_not_stuck_behind_a_backlog_of_ordinary_events() {
    let slow = messages_only("slow");
    let gate = Arc::new(Semaphore::new(0));
    slow.set(Behavior::Gate(Arc::clone(&gate)));
    let tools = Probe::with_command("tools", "ping");
    let mut wide = limits(64, 4);
    wide.handler_timeout = Duration::from_secs(30);
    let h = harness(
        &[(&slow, true), (&tools, true)],
        wide,
        DispatcherConfig::default(),
    )
    .await;

    // Occupy every lane that ordinary events can use, with a queue behind each.
    for channel in 1..=64 {
        for id in 1..=3 {
            h.dispatcher.dispatch(message(channel, channel * 10 + id));
        }
    }
    h.dispatcher.dispatch(command("ping", None));

    tokio::time::timeout(Duration::from_secs(5), async {
        while !tools.log().contains(&"command".to_owned()) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the command waited behind the message backlog");
    assert!(h.dispatcher.pending() > 1, "the backlog is still there");

    gate.add_permits(10_000);
    h.dispatcher.flush().await;
}

#[tokio::test]
async fn a_flood_of_events_does_not_use_up_the_budget_of_commands() {
    let slow = messages_only("slow");
    let gate = Arc::new(Semaphore::new(0));
    slow.set(Behavior::Gate(Arc::clone(&gate)));
    let tools = Probe::with_command("tools", "ping");
    let mut small = limits(4, 2);
    small.handler_timeout = Duration::from_secs(30);
    let h = harness(
        &[(&slow, true), (&tools, true)],
        small,
        DispatcherConfig::default(),
    )
    .await;

    for id in 1..=50 {
        h.dispatcher.dispatch(message(3, id));
    }
    h.dispatcher.dispatch(command("ping", None));
    tokio::time::timeout(Duration::from_secs(5), async {
        while !tools.log().contains(&"command".to_owned()) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the command was dropped with the flood");

    gate.add_permits(1000);
    h.dispatcher.flush().await;
}

/// Settings whose handler timeout can be changed while the dispatcher runs.
struct Tunable {
    inner: StaticSettings,
    timeout: Mutex<Duration>,
}

impl SettingsProvider for Tunable {
    fn locale(&self, guild: closure_core::event::GuildId) -> Locale {
        self.inner.locale(guild)
    }

    fn limits(&self, guild: closure_core::event::GuildId) -> RuntimeLimits {
        RuntimeLimits {
            handler_timeout: *self.timeout.lock().unwrap(),
            ..self.inner.limits(guild)
        }
    }

    fn policy(&self, guild: closure_core::event::GuildId) -> Arc<GuildPolicy> {
        self.inner.policy(guild)
    }

    fn permissions(
        &self,
        guild: closure_core::event::GuildId,
    ) -> Arc<closure_core::permission::GuildPermissions> {
        self.inner.permissions(guild)
    }

    fn module(
        &self,
        guild: closure_core::event::GuildId,
        module: &ModuleId,
    ) -> Option<ModuleSettings> {
        self.inner.module(guild, module)
    }
}

#[tokio::test(start_paused = true)]
async fn a_changed_timeout_applies_to_the_next_event_without_waiting_for_idle() {
    let hung = messages_only("hung");
    hung.set(Behavior::Hang);
    let registry =
        Arc::new(ModuleRegistry::new(vec![Arc::clone(&hung) as Arc<dyn Module>]).unwrap());
    let settings = Arc::new(Tunable {
        inner: StaticSettings::new([(
            hung.manifest.id.clone(),
            ModuleSettings {
                enabled: true,
                config: Arc::new(json!({})),
                granted: CapabilitySet::new(),
            },
        )]),
        timeout: Mutex::new(Duration::from_secs(30)),
    });
    let dispatcher = Dispatcher::start(
        registry,
        Arc::clone(&settings) as Arc<dyn SettingsProvider>,
        Arc::new(MockApi::default()),
        Arc::new(TranslatorBuilder::new().unwrap().build()),
        DispatcherConfig::default(),
    )
    .await
    .unwrap();

    let started = tokio::time::Instant::now();
    dispatcher.dispatch(message(3, 1));
    dispatcher.flush().await;
    assert!(started.elapsed() >= Duration::from_secs(30));

    *settings.timeout.lock().unwrap() = Duration::from_millis(100);
    let started = tokio::time::Instant::now();
    dispatcher.dispatch(message(3, 2));
    dispatcher.flush().await;
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "the new timeout should apply to the lanes that already exist: {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn nothing_is_dispatched_after_shutdown_and_no_lanes_are_left_behind() {
    let probe = messages_only("late");
    let h = harness(
        &[(&probe, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;
    h.dispatcher.dispatch(message(3, 1));
    assert!(h.dispatcher.shutdown(Duration::from_secs(5)).await);

    h.dispatcher.dispatch(message(4, 2));
    h.dispatcher.dispatch(command("ping", None));
    assert_eq!(
        h.dispatcher.active_guilds(),
        0,
        "a late event must not create lanes"
    );
    assert_eq!(h.dispatcher.pending(), 0);
}

#[tokio::test]
async fn a_panicking_module_does_not_affect_others_or_later_events() {
    let bad = messages_only("bad");
    bad.set(Behavior::Panic);
    let good = messages_only("good");
    let h = harness(
        &[(&bad, true), (&good, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.dispatch(message(3, 2));
    h.dispatcher.flush().await;

    assert_eq!(good.log(), ["load", "msg:1", "msg:2"]);
    assert_eq!(bad.log(), ["load", "msg:1", "msg:2"]);
}

#[tokio::test(start_paused = true)]
async fn a_hanging_module_is_abandoned_after_the_timeout() {
    let hung = messages_only("hung");
    hung.set(Behavior::Hang);
    let h = harness(&[(&hung, true)], limits(64, 1), DispatcherConfig::default()).await;

    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.dispatch(message(3, 2));
    h.dispatcher.flush().await;

    assert_eq!(
        hung.log(),
        ["load", "msg:1", "msg:2"],
        "the lane moved on after each timeout"
    );
}

#[tokio::test(start_paused = true)]
async fn a_failing_module_is_paused_then_given_a_trial_after_the_cooldown() {
    let flaky = messages_only("flaky");
    flaky.set(Behavior::Fail);
    let config = DispatcherConfig {
        breaker: BreakerConfig {
            threshold: 3,
            cooldown: Duration::from_secs(30),
        },
        ..DispatcherConfig::default()
    };
    let h = harness(&[(&flaky, true)], limits(64, 1), config).await;

    for id in 1..=6 {
        h.dispatcher.dispatch(message(3, id));
        h.dispatcher.flush().await;
    }
    assert_eq!(
        flaky.log().len(),
        1 + 3,
        "after three failures calls are skipped"
    );

    tokio::time::sleep(Duration::from_secs(31)).await;
    flaky.set(Behavior::Ok);
    h.dispatcher.dispatch(message(3, 7));
    h.dispatcher.flush().await;
    h.dispatcher.dispatch(message(3, 8));
    h.dispatcher.flush().await;
    assert_eq!(
        &flaky.log()[4..],
        ["msg:7", "msg:8"],
        "the trial succeeded, so calls resume"
    );
}

#[tokio::test]
async fn errors_from_discord_do_not_count_against_a_module() {
    let moderator = messages_only("moderator");
    moderator.set(Behavior::Forbidden);
    let config = DispatcherConfig {
        breaker: BreakerConfig {
            threshold: 2,
            cooldown: Duration::from_secs(30),
        },
        ..DispatcherConfig::default()
    };
    let h = harness(&[(&moderator, true)], limits(64, 1), config).await;

    for id in 1..=10 {
        h.dispatcher.dispatch(message(3, id));
        h.dispatcher.flush().await;
    }
    assert_eq!(moderator.log().len(), 1 + 10);
}

#[tokio::test]
async fn modules_are_given_the_guilds_policy() {
    let probe = messages_only("policy");
    probe.set(Behavior::ReadPolicy);
    let registry =
        Arc::new(ModuleRegistry::new(vec![Arc::clone(&probe) as Arc<dyn Module>]).unwrap());
    let mut settings = StaticSettings::new([(
        probe.manifest.id.clone(),
        ModuleSettings {
            enabled: true,
            config: Arc::new(json!({})),
            granted: CapabilitySet::new(),
        },
    )]);
    settings.policy = Arc::new(GuildPolicy {
        log_channel: Some(Id::new(9)),
        moderator_roles: vec![Id::new(5)],
        ..GuildPolicy::default()
    });
    let dispatcher = Dispatcher::start(
        registry,
        Arc::new(settings),
        Arc::new(MockApi::default()),
        Arc::new(TranslatorBuilder::new().unwrap().build()),
        DispatcherConfig::default(),
    )
    .await
    .unwrap();

    dispatcher.dispatch(message(3, 1));
    dispatcher.flush().await;

    assert_eq!(probe.log(), ["load", "msg:1", "policy:Some(9):true"]);
}

#[tokio::test]
async fn the_bot_id_reaches_the_events_commands_and_jobs_of_a_module() {
    let mut module = Probe::new(
        "tools",
        &[EventKind::MessageCreated],
        &[Capability::Schedule],
    );
    Arc::get_mut(&mut module)
        .unwrap()
        .manifest
        .commands
        .push(CommandSpec {
            name: "ping".into(),
            options: vec![],
            subcommands: vec![],
            default_member_permissions: None,
        });
    module.set(Behavior::ReadBot);
    let config = DispatcherConfig {
        bot_id: Some(Id::new(60)),
        ..DispatcherConfig::default()
    };
    let h = harness(&[(&module, true)], limits(64, 4), config).await;

    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.flush().await;
    h.dispatcher.dispatch(command("ping", None));
    h.dispatcher.flush().await;
    assert_eq!(
        h.dispatcher.run_job(due_job("tools")).await,
        JobOutcome::Done
    );

    assert_eq!(
        module.log(),
        [
            "load",
            "msg:1",
            "bot:Some(60)",
            "command",
            "bot:Some(60)",
            "scheduled",
            "bot:Some(60)",
        ]
    );
}

#[tokio::test]
async fn a_module_sees_the_gateway_latency_the_dispatcher_was_given() {
    let mut module = Probe::new("tools", &[], &[]);
    Arc::get_mut(&mut module)
        .unwrap()
        .manifest
        .commands
        .push(CommandSpec {
            name: "ping".into(),
            options: vec![],
            subcommands: vec![],
            default_member_permissions: None,
        });
    module.set(Behavior::ReadGatewayLatency);
    let latency = Arc::new(GatewayLatency::default());
    latency.record(0, Duration::from_millis(20));
    latency.record(1, Duration::from_millis(40));
    let config = DispatcherConfig {
        gateway_latency: Arc::clone(&latency),
        ..DispatcherConfig::default()
    };
    let h = harness(&[(&module, true)], limits(64, 4), config).await;

    h.dispatcher.dispatch(command("ping", None));
    h.dispatcher.flush().await;

    assert_eq!(module.log(), ["load", "command", "latency:Some((2, 30))"]);
}

#[tokio::test]
async fn a_module_can_only_do_what_it_was_granted() {
    let without = messages_only("without");
    without.set(Behavior::TryBan);
    let with = Probe::new(
        "with",
        &[EventKind::MessageCreated],
        &[Capability::BanMembers],
    );
    with.set(Behavior::TryBan);
    let h = harness(
        &[(&without, true), (&with, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.flush().await;

    assert_eq!(without.log()[2], "ban:denied");
    assert_eq!(with.log()[2], "ban:sent");
    let actions = h.api.actions();
    assert_eq!(actions.len(), 1, "only the granted module reached Discord");
    assert_eq!(actions[0].name(), "ban");
}

fn reply_text(action: &Action) -> (String, bool) {
    // A notice about a text command is posted in its channel, so it is not private.
    if let Action::SendMessage { embeds, .. } = action {
        let text = embeds
            .first()
            .and_then(|embed| embed.description.clone())
            .unwrap();
        return (text, false);
    }
    let Action::Respond {
        response: InteractionResponse::Message { reply },
        ..
    } = action
    else {
        panic!("expected a message response, got {action:?}");
    };
    let text = reply
        .content
        .clone()
        .or_else(|| {
            reply
                .embeds
                .first()
                .and_then(|embed| embed.description.clone())
        })
        .unwrap();
    (text, reply.ephemeral)
}

#[tokio::test]
async fn commands_of_a_disabled_module_get_a_private_reply_in_the_invokers_language() {
    let module = Probe::with_command("warn", "warn");
    let h = harness(
        &[(&module, false)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(command("warn", Some(Locale::Ja)));
    h.dispatcher.dispatch(command("warn", Some(Locale::En)));
    h.dispatcher.flush().await;

    let mut replies: Vec<_> = h.api.actions().iter().map(reply_text).collect();
    replies.sort();
    assert_eq!(
        replies,
        [
            (
                "That feature is off on this server. A server admin can turn it on in the settings."
                    .to_owned(),
                true
            ),
            (
                "この機能はこのサーバーでは無効です。サーバー管理者が設定で有効にできます。".to_owned(),
                true
            ),
        ]
    );
    assert_eq!(module.log(), ["load"], "the module never saw the command");
}

#[tokio::test]
async fn a_failing_command_tells_the_user_without_leaking_details() {
    let module = Probe::with_command("warn", "warn");
    module.set(Behavior::Fail);
    let h = harness(
        &[(&module, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(command("warn", Some(Locale::En)));
    h.dispatcher.flush().await;

    let actions = h.api.actions();
    let (text, ephemeral) = reply_text(&actions[0]);
    assert!(text.contains("Something went wrong while running that command"));
    assert!(!text.contains("boom"));
    assert!(ephemeral);
}

#[tokio::test]
async fn a_wrong_setting_tells_the_user_to_ask_an_admin_not_to_try_again() {
    let module = Probe::with_command("warn", "warn");
    module.set(Behavior::Misconfigured);
    let h = harness(
        &[(&module, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(command("warn", Some(Locale::En)));
    h.dispatcher.flush().await;

    let actions = h.api.actions();
    let (text, ephemeral) = reply_text(&actions[0]);
    assert!(text.contains("not set up correctly"), "{text}");
    assert!(!text.contains("not a channel"));
    assert!(ephemeral);
}

#[tokio::test]
async fn a_discord_refusal_is_explained_to_the_user() {
    let module = Probe::with_command("warn", "warn");
    module.set(Behavior::Forbidden);
    let h = harness(
        &[(&module, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(command("warn", Some(Locale::Ja)));
    h.dispatcher.flush().await;

    let (text, _) = reply_text(&h.api.actions()[0]);
    assert_eq!(text, "その操作を行う権限がありません。");
}

#[tokio::test]
async fn unknown_commands_are_answered_instead_of_ignored() {
    let module = Probe::with_command("warn", "warn");
    let h = harness(
        &[(&module, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(command("ghost", None));
    h.dispatcher.flush().await;

    assert_eq!(h.api.actions().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_command_still_waiting_in_its_lane_at_the_deadline_is_answered_busy_and_not_run() {
    let module = Probe::with_command("warn", "warn");
    let gate = Arc::new(Semaphore::new(0));
    module.set(Behavior::Gate(Arc::clone(&gate)));
    let mut patient = limits(64, 4);
    patient.handler_timeout = Duration::from_secs(30);
    let h = harness(&[(&module, true)], patient, DispatcherConfig::default()).await;
    let loaded = module.log().len();

    h.dispatcher.dispatch(command("warn", Some(Locale::En)));
    h.dispatcher.dispatch(command("warn", Some(Locale::En)));
    tokio::time::sleep(Duration::from_secs(3)).await;

    let actions = h.api.actions();
    assert_eq!(actions.len(), 1, "{actions:?}");
    let (text, ephemeral) = reply_text(&actions[0]);
    assert!(text.contains("busy"), "{text}");
    assert!(ephemeral);

    gate.add_permits(10);
    h.dispatcher.flush().await;
    assert_eq!(module.log().len(), loaded + 1, "only the first command ran");
    assert_eq!(
        h.api.actions().len(),
        1,
        "the late command is not answered twice"
    );
}

#[tokio::test(start_paused = true)]
async fn a_command_that_starts_before_the_deadline_is_not_answered_busy() {
    let module = Probe::with_command("warn", "warn");
    let gate = Arc::new(Semaphore::new(0));
    module.set(Behavior::Gate(Arc::clone(&gate)));
    let mut patient = limits(64, 4);
    patient.handler_timeout = Duration::from_secs(30);
    let h = harness(&[(&module, true)], patient, DispatcherConfig::default()).await;
    let loaded = module.log().len();

    h.dispatcher.dispatch(command("warn", Some(Locale::En)));
    h.dispatcher.dispatch(command("warn", Some(Locale::En)));
    tokio::time::sleep(Duration::from_secs(1)).await;
    gate.add_permits(10);
    h.dispatcher.flush().await;

    assert_eq!(module.log().len(), loaded + 2, "both commands ran");
    assert!(h.api.actions().is_empty(), "{:?}", h.api.actions());
}

fn autocomplete(command: &str) -> Event {
    Event::Autocomplete(closure_core::event::AutocompleteInvocation {
        interaction_id: Id::new(52),
        application_id: Id::new(60),
        token: InteractionToken::new("auto-token"),
        guild_id: Id::new(GUILD),
        channel_id: Id::new(3),
        user: user(7),
        roles: vec![],
        invoker_permissions: Permissions::empty(),
        locale: None,
        command: command.into(),
        subcommand: None,
        focused_option: "reason".into(),
        focused: "sp".into(),
        options: vec![],
    })
}

#[tokio::test]
async fn an_autocomplete_nobody_may_answer_gets_no_choices_instead_of_nothing() {
    // A command no module owns, and one whose module is off: Discord has no error to show there.
    let module = Probe::with_command("warn", "warn");
    for (command, enabled) in [("ghost", true), ("warn", false)] {
        let h = harness(
            &[(&module, enabled)],
            limits(64, 4),
            DispatcherConfig::default(),
        )
        .await;
        h.dispatcher.dispatch(autocomplete(command));
        h.dispatcher.flush().await;
        let actions = h.api.actions();
        assert_eq!(actions.len(), 1, "{command}");
        assert!(
            matches!(
                &actions[0],
                Action::Respond {
                    response: InteractionResponse::Autocomplete { choices },
                    ..
                } if choices.is_empty()
            ),
            "{command}: {actions:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn an_autocomplete_that_overruns_its_deadline_is_stopped_and_returns_its_trial() {
    let slow = Probe::with_command("slow", "warn");
    slow.set(Behavior::Fail);
    let config = DispatcherConfig {
        breaker: BreakerConfig {
            threshold: 1,
            cooldown: Duration::from_secs(30),
        },
        ..DispatcherConfig::default()
    };
    // Longer than the autocomplete deadline, so only that deadline can end the call.
    let limits = RuntimeLimits {
        handler_timeout: Duration::from_secs(10),
        queue_capacity: 64,
        concurrency: 4,
    };
    let h = harness(&[(&slow, true)], limits, config).await;

    let scenario = async {
        // A failure opens the breaker; the call after its cooldown is the trial.
        h.dispatcher.dispatch(autocomplete("warn"));
        h.dispatcher.flush().await;
        tokio::time::sleep(Duration::from_secs(31)).await;
        slow.set(Behavior::Hang);
        h.dispatcher.dispatch(autocomplete("warn"));
        h.dispatcher.flush().await;
        assert_eq!(
            slow.running.load(Ordering::SeqCst),
            0,
            "the handler that overran the deadline is stopped"
        );

        // The overrun counts as a failure, so the breaker is open again; after its cooldown the next call must be let through, which needs the trial to have been given back.
        tokio::time::sleep(Duration::from_secs(31)).await;
        slow.set(Behavior::Ok);
        let before = slow.log().len();
        h.dispatcher.dispatch(autocomplete("warn"));
        h.dispatcher.flush().await;
        assert_eq!(
            slow.log().len(),
            before + 1,
            "the call after the cooldown is not refused"
        );
    };
    tokio::time::timeout(Duration::from_secs(120), scenario)
        .await
        .expect("the scenario ends; it does not hang");
}

fn click(custom_id: &str) -> Event {
    Event::Component(closure_core::event::ComponentInvocation {
        interaction_id: Id::new(51),
        application_id: Id::new(60),
        token: InteractionToken::new("click-token"),
        guild_id: Id::new(GUILD),
        channel_id: Id::new(3),
        message_id: Id::new(900),
        user: user(7),
        roles: vec![],
        invoker_permissions: Permissions::empty(),
        locale: Some(Locale::Ja),
        custom_id: custom_id.into(),
        values: vec![],
    })
}

#[tokio::test]
async fn a_click_goes_to_the_module_named_in_its_custom_id_and_to_nobody_else() {
    let warn = Probe::new("warn", &[], &[]);
    let mute = Probe::new("mute", &[], &[]);
    let h = harness(
        &[(&warn, true), (&mute, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(click("warn:confirm:*:42"));
    h.dispatcher.flush().await;

    assert_eq!(warn.log(), ["load", "component"]);
    assert_eq!(mute.log(), ["load"]);
    assert!(
        h.api.actions().is_empty(),
        "the module answered nothing, nothing was said"
    );
}

#[tokio::test]
async fn a_click_nobody_owns_or_whose_module_is_off_is_answered_in_the_users_language() {
    let warn = Probe::new("warn", &[], &[]);
    let off = Probe::new("off", &[], &[]);
    let h = harness(
        &[(&warn, true), (&off, false)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(click("ghost:x:*:"));
    h.dispatcher.dispatch(click("off:x:*:"));
    h.dispatcher.flush().await;

    let actions = h.api.actions();
    assert_eq!(actions.len(), 2);
    for action in &actions {
        let (_, ephemeral) = reply_text(action);
        assert!(ephemeral);
    }
    assert_eq!(warn.log(), ["load"]);
    assert_eq!(off.log(), ["load"]);
}

#[tokio::test]
async fn a_module_can_answer_the_click_it_was_given_and_no_other() {
    // The click is recorded under its guild before any module sees it, like a command.
    let warn = Probe::new("warn", &[], &[Capability::RespondToInteractions]);
    warn.set(Behavior::RespondToClick);
    let h = harness(&[(&warn, true)], limits(64, 4), DispatcherConfig::default()).await;

    h.dispatcher.dispatch(click("warn:confirm:*:"));
    h.dispatcher.flush().await;

    assert_eq!(
        warn.log(),
        ["load", "component", "answered:true forged:true"]
    );
    assert_eq!(h.api.actions().len(), 1, "only the genuine answer was sent");
}

#[tokio::test(start_paused = true)]
async fn idle_guilds_release_their_lanes_and_come_back_on_demand() {
    let probe = messages_only("idle");
    let config = DispatcherConfig {
        idle_after: Duration::from_secs(60),
        reap_every: Duration::from_secs(10),
        ..DispatcherConfig::default()
    };
    let h = harness(&[(&probe, true)], limits(64, 4), config).await;

    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.flush().await;
    assert_eq!(h.dispatcher.active_guilds(), 1);

    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(h.dispatcher.active_guilds(), 0);

    h.dispatcher.dispatch(message(3, 2));
    h.dispatcher.flush().await;
    assert_eq!(probe.log(), ["load", "msg:1", "msg:2"]);
}

#[tokio::test(start_paused = true)]
async fn shutdown_finishes_queued_events_and_unloads_modules_in_reverse_order() {
    let base = messages_only("base");
    let mut dependent = Probe::new("dependent", &[EventKind::MessageCreated], &[]);
    Arc::get_mut(&mut dependent)
        .unwrap()
        .manifest
        .dependencies
        .push(ModuleId::new("base").unwrap());
    let h = harness(
        &[(&dependent, true), (&base, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;

    for id in 1..=3 {
        h.dispatcher.dispatch(message(3, id));
    }
    let drained = h.dispatcher.shutdown(Duration::from_secs(5)).await;
    assert!(drained);

    h.dispatcher.dispatch(message(3, 99));
    h.dispatcher.flush().await;

    for probe in [&base, &dependent] {
        let log = probe.log();
        assert_eq!(&log[..4], ["load", "msg:1", "msg:2", "msg:3"], "{log:?}");
        assert_eq!(log.last().unwrap(), "unload");
        assert!(
            !log.contains(&"msg:99".to_owned()),
            "events after shutdown are refused"
        );
    }
}

#[tokio::test]
async fn after_the_grace_period_nothing_keeps_running_while_modules_are_unloaded() {
    let slow = messages_only("slow");
    slow.set(Behavior::Hang);
    let mut long = limits(64, 1);
    long.handler_timeout = Duration::from_secs(3600);
    let h = harness(&[(&slow, true)], long, DispatcherConfig::default()).await;

    // The first event hangs; the second waits behind it in the same lane.
    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.dispatch(message(3, 2));
    while slow.running() == 0 {
        tokio::task::yield_now().await;
    }

    let drained = h.dispatcher.shutdown(Duration::from_millis(100)).await;

    assert!(!drained, "the hung call could not drain");
    assert_eq!(
        slow.running(),
        0,
        "the running call must be gone before on_unload"
    );
    assert_eq!(
        slow.log(),
        ["load", "msg:1", "unload"],
        "the queued event never started"
    );
    assert_eq!(
        h.dispatcher.pending(),
        0,
        "the discarded event is counted off"
    );
    tokio::time::timeout(Duration::from_secs(1), h.dispatcher.flush())
        .await
        .expect("flush must not wait for events that were thrown away");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_unload_starts_only_after_an_aborted_handler_is_completely_gone() {
    let slow = messages_only("slow");
    slow.set(Behavior::SlowToStop);
    let mut long = limits(64, 1);
    long.handler_timeout = Duration::from_secs(3600);
    let h = harness(&[(&slow, true)], long, DispatcherConfig::default()).await;

    h.dispatcher.dispatch(message(3, 1));
    while slow.running() == 0 {
        tokio::task::yield_now().await;
    }

    let drained = h.dispatcher.shutdown(Duration::from_millis(50)).await;

    assert!(!drained);
    assert_eq!(
        slow.running_at_unload.load(Ordering::SeqCst),
        0,
        "the handler's destructors were still running when on_unload started"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_module_that_blocks_a_thread_gets_no_further_calls_until_it_is_back() {
    let blocker = messages_only("blocker");
    let healthy = messages_only("healthy");
    // Blocks for longer than the time an aborted task is given to stop.
    blocker.set(Behavior::BlockThread(
        TASK_STOP_WAIT + Duration::from_millis(1200),
    ));
    let mut short = limits(64, 4);
    short.handler_timeout = Duration::from_millis(50);
    let h = harness(
        &[(&blocker, true), (&healthy, true)],
        short,
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(message(3, 1));
    // The call overruns its timeout, cannot be stopped, and is given up on.
    tokio::time::timeout(Duration::from_secs(10), async {
        while !h.dispatcher.is_wedged(&blocker.manifest.id) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the module is noticed to be blocking");
    assert!(!h.dispatcher.is_wedged(&healthy.manifest.id));

    // Other events go on, to the others, and the blocked module is not asked again.
    h.dispatcher.dispatch(message(4, 2));
    h.dispatcher.dispatch(message(5, 3));
    h.dispatcher.flush().await;
    // Two channels, so two lanes: in no particular order.
    let mut seen = healthy.log();
    seen.sort();
    assert_eq!(seen, ["load", "msg:1", "msg:2", "msg:3"]);
    assert_eq!(blocker.log(), ["load", "msg:1"]);

    tokio::time::timeout(Duration::from_secs(10), async {
        while h.dispatcher.is_wedged(&blocker.manifest.id) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the module is let back in");
    blocker.set(Behavior::Ok);
    h.dispatcher.dispatch(message(6, 4));
    h.dispatcher.flush().await;
    assert_eq!(blocker.log(), ["load", "msg:1", "msg:4"]);
}

#[test]
fn a_full_queue_is_one_line_of_log_however_many_events_it_drops() {
    let state = GuildState::new();
    let logged = (0..1000)
        .filter(|_| log_queue_full(&state, Id::new(GUILD), "message_created"))
        .count();
    assert_eq!(logged, 1);
}

#[tokio::test]
async fn modules_keep_data_through_the_dispatcher_and_only_with_the_capability() {
    let keeper = Probe::new(
        "keeper",
        &[EventKind::MessageCreated],
        &[Capability::Storage],
    );
    keeper.set(Behavior::CountEvents);
    let without = messages_only("without");
    without.set(Behavior::CountEvents);
    let h = harness(
        &[(&keeper, true), (&without, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.dispatch(message(3, 2));
    h.dispatcher.flush().await;

    assert_eq!(
        keeper.log(),
        ["load", "msg:1", "count:1", "msg:2", "count:2"]
    );
    // Not granted `storage`: the call fails and nothing is logged.
    assert_eq!(without.log(), ["load", "msg:1", "msg:2"]);
}

#[tokio::test]
async fn modules_record_cases_numbered_per_guild_and_only_with_the_capability() {
    let recorder = Probe::new(
        "recorder",
        &[EventKind::MessageCreated],
        &[Capability::Cases],
    );
    recorder.set(Behavior::RecordCase);
    let without = messages_only("without");
    without.set(Behavior::RecordCase);
    let h = harness(
        &[(&recorder, true), (&without, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.dispatch(message(3, 2));
    h.dispatcher.dispatch(message_in(4, 3, 3));
    h.dispatcher.flush().await;

    // Each guild numbers its own cases from 1; the order across guilds is not fixed.
    let log = recorder.log();
    let cases_of = |guild: u64| -> Vec<String> {
        log.iter()
            .filter(|line| line.starts_with(&format!("case:{guild}:")))
            .cloned()
            .collect()
    };
    assert_eq!(
        cases_of(GUILD),
        [format!("case:{GUILD}:1"), format!("case:{GUILD}:2")]
    );
    assert_eq!(cases_of(4), ["case:4:1"]);
    // Not granted `cases`: the call fails and nothing is logged.
    let without_log = without.log();
    assert_eq!(without_log.len(), 4);
    assert!(without_log.iter().all(|line| !line.starts_with("case:")));
}

fn shared_log() -> Arc<Mutex<Vec<String>>> {
    Arc::new(Mutex::new(Vec::new()))
}

fn seen(log: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    log.lock()
        .unwrap()
        .iter()
        .filter(|entry| !entry.ends_with(":load"))
        .cloned()
        .collect()
}

#[tokio::test]
async fn higher_priorities_handle_an_event_first_and_equal_ones_together() {
    let log = shared_log();
    let kind = EventKind::MessageCreated;
    let low = Probe::subscribed("low", Subscription::new(kind).priority(-5), &log);
    let high = Probe::subscribed("high", Subscription::new(kind).priority(10), &log);
    let middle = Probe::subscribed("middle", Subscription::new(kind), &log);
    let also_middle = Probe::subscribed("also", Subscription::new(kind), &log);
    // The two in the middle meet at a barrier, so they only finish if they run at the same time.
    let barrier = Arc::new(Barrier::new(2));
    middle.set(Behavior::Rendezvous(Arc::clone(&barrier)));
    also_middle.set(Behavior::Rendezvous(barrier));
    let h = harness(
        &[
            (&low, true),
            (&high, true),
            (&middle, true),
            (&also_middle, true),
        ],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.flush().await;

    let order = seen(&log);
    assert_eq!(order.first().map(String::as_str), Some("high:msg:1"));
    assert_eq!(order.last().map(String::as_str), Some("low:msg:1"));
    assert_eq!(order.len(), 4, "{order:?}");
}

#[tokio::test]
async fn a_module_that_stops_an_event_keeps_it_from_the_lower_priorities_only() {
    let log = shared_log();
    let kind = EventKind::MessageCreated;
    let first = Probe::subscribed("first", Subscription::new(kind).priority(10), &log);
    let peer = Probe::subscribed("peer", Subscription::new(kind).priority(10), &log);
    let later = Probe::subscribed("later", Subscription::new(kind), &log);
    first.stop_events();
    let h = harness(
        &[(&first, true), (&peer, true), (&later, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.flush().await;

    let mut order = seen(&log);
    order.sort();
    // The peer of the same priority still gets it; the lower one does not.
    assert_eq!(order, ["first:msg:1", "peer:msg:1"]);

    first.set(Behavior::Fail);
    log.lock().unwrap().clear();
    h.dispatcher.dispatch(message(3, 2));
    h.dispatcher.flush().await;
    assert!(seen(&log).contains(&"later:msg:2".to_owned()));
}

#[tokio::test]
async fn filters_keep_out_events_the_module_did_not_ask_for() {
    let log = shared_log();
    let kind = EventKind::MessageCreated;
    let only_three = Probe::subscribed(
        "only3",
        Subscription::new(kind).in_channels([Id::new(3)]),
        &log,
    );
    let not_three = Probe::subscribed(
        "not3",
        Subscription::new(kind).not_in_channels([Id::new(3)]),
        &log,
    );
    let humans = Probe::subscribed("humans", Subscription::new(kind).ignore_bots(), &log);
    let no_staff = Probe::subscribed(
        "nostaff",
        Subscription::new(kind).ignore_roles([Id::new(50)]),
        &log,
    );
    let h = harness(
        &[
            (&only_three, true),
            (&not_three, true),
            (&humans, true),
            (&no_staff, true),
        ],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;
    let from = |channel, id, bot: bool, roles: &[u64]| {
        let Event::MessageCreated(mut info) = message(channel, id) else {
            unreachable!()
        };
        info.author.bot = bot;
        info.author_roles = roles.iter().map(|role| Id::new(*role)).collect();
        Event::MessageCreated(info)
    };

    h.dispatcher.dispatch(from(3, 1, false, &[]));
    h.dispatcher.dispatch(from(4, 2, false, &[]));
    h.dispatcher.dispatch(from(4, 3, true, &[]));
    h.dispatcher.dispatch(from(4, 4, false, &[50]));
    h.dispatcher.flush().await;

    let by_module = |name: &str| {
        let mut entries: Vec<String> = seen(&log)
            .into_iter()
            .filter_map(|entry| entry.strip_prefix(&format!("{name}:")).map(str::to_owned))
            .collect();
        entries.sort();
        entries
    };
    assert_eq!(by_module("only3"), ["msg:1"]);
    assert_eq!(by_module("not3"), ["msg:2", "msg:3", "msg:4"]);
    assert_eq!(by_module("humans"), ["msg:1", "msg:2", "msg:4"]);
    assert_eq!(by_module("nostaff"), ["msg:1", "msg:2", "msg:3"]);
}

/// A module that only counts, for measuring the dispatcher itself.
struct Counting {
    manifest: ModuleManifest,
    handled: AtomicUsize,
    work: Duration,
}

#[async_trait]
impl Module for Counting {
    fn manifest(&self) -> &ModuleManifest {
        &self.manifest
    }

    async fn on_event(&self, _: &EventContext, _: &Event) -> Result<(), ModuleError> {
        if !self.work.is_zero() {
            tokio::time::sleep(self.work).await;
        }
        self.handled.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

async fn counting_dispatcher(work: Duration, limits: RuntimeLimits) -> (Dispatcher, Arc<Counting>) {
    let manifest = ModuleManifest::new(ModuleId::new("counting").unwrap(), "counting", "0.1.0")
        .events([EventKind::MessageCreated]);
    let module = Arc::new(Counting {
        manifest,
        handled: AtomicUsize::new(0),
        work,
    });
    let registry =
        Arc::new(ModuleRegistry::new(vec![Arc::clone(&module) as Arc<dyn Module>]).unwrap());
    let mut settings = StaticSettings::new([(
        module.manifest.id.clone(),
        ModuleSettings {
            enabled: true,
            config: Arc::new(json!({})),
            granted: CapabilitySet::default(),
        },
    )]);
    settings.limits = limits;
    let dispatcher = Dispatcher::start(
        registry,
        Arc::new(settings),
        Arc::new(MockApi::default()),
        Arc::new(TranslatorBuilder::new().unwrap().build()),
        DispatcherConfig::default(),
    )
    .await
    .unwrap();
    (dispatcher, module)
}

/// How many of `count` per second, when it took `elapsed`.
fn per_second(count: usize, elapsed: Duration) -> u128 {
    u128::try_from(count).unwrap_or(0) * 1_000_000 / elapsed.as_micros().max(1)
}

/// Not a test of behaviour: prints what the dispatcher manages on this machine. Run with `cargo test --release -p closure-discord --lib measure -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "a measurement, not a test"]
async fn measure_throughput_of_events_that_need_no_work() {
    let (queue, module) = counting_dispatcher(Duration::ZERO, limits(10_000, 4)).await;
    let (guilds, per_guild) = (64_u64, 5_000_u64);
    let events = usize::try_from(guilds * per_guild).unwrap();

    let started = Instant::now();
    for id in 1..=per_guild {
        for guild in 1..=guilds {
            queue.dispatch(message_in(guild, 3, id));
        }
    }
    let sent_in = started.elapsed();
    queue.flush().await;
    let all_in = started.elapsed();

    let handled = module.handled.load(Ordering::Relaxed);
    println!(
        "{events} events over {guilds} guilds: accepted {handled}, dispatched in {sent_in:?} ({}/s), all handled in {all_in:?} ({}/s)",
        per_second(events, sent_in),
        per_second(handled, all_in),
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "a measurement, not a test"]
async fn measure_one_guild_flooding_a_module_that_takes_its_time() {
    // What a raid does: one guild, far more events than its queue holds, and a module that needs 2 ms for each.
    for (name, capacity, lanes) in [
        ("small", 200, 2),
        ("medium", 1_000, 4),
        ("large", 5_000, 16),
    ] {
        let (queue, module) =
            counting_dispatcher(Duration::from_millis(2), limits(capacity, lanes)).await;
        let events = 1_000_000_usize;

        let started = Instant::now();
        for id in 1..=events {
            let id = u64::try_from(id).unwrap();
            queue.dispatch(message_in(1, 3 + id % 64, id));
        }
        let sent_in = started.elapsed();
        let waiting = queue.pending();
        queue.flush().await;
        let all_in = started.elapsed();

        let handled = module.handled.load(Ordering::Relaxed);
        println!(
            "{name} (queue {capacity}, {lanes} lanes): {events} events dispatched in {sent_in:?} ({}/s); {waiting} were waiting, {handled} handled, {} dropped; drained after {all_in:?}",
            per_second(events, sent_in),
            events - handled,
        );
        assert!(waiting <= capacity, "the queue is bounded");
    }
}

#[tokio::test]
async fn a_module_that_fails_to_load_stops_startup() {
    struct Broken(ModuleManifest);

    #[async_trait]
    impl Module for Broken {
        fn manifest(&self) -> &ModuleManifest {
            &self.0
        }

        async fn on_load(&self) -> Result<(), ModuleError> {
            Err(ModuleError::other("no database"))
        }

        async fn on_event(&self, _: &EventContext, _: &Event) -> Result<(), ModuleError> {
            Ok(())
        }
    }

    let module: Arc<dyn Module> = Arc::new(Broken(ModuleManifest::new(
        ModuleId::new("broken").unwrap(),
        "broken",
        "0.1.0",
    )));
    let result = Dispatcher::start(
        Arc::new(ModuleRegistry::new(vec![module]).unwrap()),
        Arc::new(StaticSettings::new([])),
        Arc::new(MockApi::default()),
        Arc::new(TranslatorBuilder::new().unwrap().build()),
        DispatcherConfig::default(),
    )
    .await;
    assert!(matches!(result, Err(DispatchError::ModuleLoad { .. })));
}

#[test]
fn lanes_spread_consecutive_snowflakes_evenly() {
    let mut counts = [0usize; 8];
    for id in 0..8000 {
        counts[lane_index(id, 8)] += 1;
    }
    for count in counts {
        assert!((800..=1200).contains(&count), "{counts:?}");
    }
    assert_eq!(lane_index(42, 1), 0);
}

#[test]
fn a_message_and_its_deletion_share_an_ordering_key() {
    let created = message(3, 1);
    let deleted = Event::MessageDeleted {
        guild_id: Id::new(GUILD),
        channel_id: ChannelId::new(3),
        message_id: Id::new(1),
    };
    assert_eq!(ordering_key(&created), ordering_key(&deleted));
}

#[tokio::test]
async fn a_send_that_already_took_its_capacity_is_still_collected_after_close() {
    let (sender, mut receiver) = mpsc::channel::<u32>(4);
    // Capacity taken, message not pushed yet: what `try_send` is in the middle of doing.
    let permit = sender.try_reserve().unwrap();

    let mut collected = Vec::new();
    {
        let drain = drain_closed(&mut receiver, |message| collected.push(message));
        let mut drain = std::pin::pin!(drain);
        // One poll runs `close()` and then waits for the sender in progress.
        let first = std::future::poll_fn(|cx| std::task::Poll::Ready(drain.as_mut().poll(cx)));
        assert!(
            first.await.is_pending(),
            "must wait for the sender in progress"
        );

        permit.send(7);
        drain.await;
    }

    assert_eq!(collected, [7]);
}

#[tokio::test]
async fn a_module_can_answer_the_interaction_it_was_given_but_not_one_it_was_not() {
    let mut module = Probe::with_command("tools", "ping");
    Arc::get_mut(&mut module).unwrap().manifest.capabilities =
        [Capability::RespondToInteractions].into_iter().collect();
    module.set(Behavior::RespondThenForge);
    let h = harness(
        &[(&module, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(command("ping", None));
    h.dispatcher.flush().await;

    assert_eq!(module.log(), ["load", "command", "own:true forged:true"]);
    assert_eq!(
        h.api.actions().len(),
        1,
        "only the module's own answer was sent"
    );
}

#[tokio::test]
async fn a_client_kept_from_one_guild_cannot_answer_an_interaction_of_another() {
    // One module, shared by both guilds, keeps the client it got for a message in guild 1 and uses it, also with a record of its own making, on a command that arrives in guild 2.
    let mut module = Probe::new(
        "tools",
        &[EventKind::MessageCreated],
        &[Capability::RespondToInteractions],
    );
    Arc::get_mut(&mut module)
        .unwrap()
        .manifest
        .commands
        .push(CommandSpec {
            name: "ping".into(),
            options: vec![],
            subcommands: vec![],
            default_member_permissions: None,
        });
    module.set(Behavior::HoldThenReplay);
    let h = harness(
        &[(&module, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.flush().await;
    let Event::Command(mut invocation) = command("ping", None) else {
        unreachable!()
    };
    invocation.guild_id = Id::new(2);
    h.dispatcher.dispatch(Event::Command(invocation));
    h.dispatcher.flush().await;

    assert_eq!(
        module.log(),
        ["load", "msg:1", "command", "plain:true forged:true"]
    );
    assert_eq!(h.api.actions(), [], "nothing was sent to Discord");
}

/// A message of the guild in channel 3 by user 7, with `content`.
fn text_message(id: u64, content: &str) -> Event {
    let Event::MessageCreated(mut info) = message(3, id) else {
        unreachable!("`message` makes a message");
    };
    info.content = content.into();
    Event::MessageCreated(info)
}

/// A module that listens to messages and owns the `warn` command: a user, then a reason.
fn warn_module(behavior: Behavior) -> Arc<Probe> {
    let mut module = Probe::new(
        "warn",
        &[EventKind::MessageCreated],
        &[Capability::RespondToInteractions],
    );
    Arc::get_mut(&mut module)
        .unwrap()
        .manifest
        .commands
        .push(CommandSpec {
            name: "warn".into(),
            options: vec![
                OptionSpec::new("user", OptionKind::User).required(),
                OptionSpec::new("reason", OptionKind::String),
            ],
            subcommands: vec![],
            default_member_permissions: None,
        });
    module.set(behavior);
    module
}

/// [`harness`] for text commands: the guild's prefix (`None` turns them off), its language, and the bot's id, which text commands run as.
async fn text_harness(
    probes: &[(&Arc<Probe>, bool)],
    prefix: Option<&str>,
    locale: Locale,
) -> Harness {
    let policy = GuildPolicy {
        prefix: prefix.map(str::to_owned),
        ..GuildPolicy::default()
    };
    text_harness_with(probes, policy, locale).await
}

async fn text_harness_with(
    probes: &[(&Arc<Probe>, bool)],
    policy: GuildPolicy,
    locale: Locale,
) -> Harness {
    let registry = Arc::new(
        ModuleRegistry::new(
            probes
                .iter()
                .map(|(probe, _)| Arc::clone(*probe) as Arc<dyn Module>)
                .collect(),
        )
        .unwrap(),
    );
    let mut settings = StaticSettings::new(probes.iter().map(|(probe, enabled)| {
        (
            probe.manifest.id.clone(),
            ModuleSettings {
                enabled: *enabled,
                config: Arc::new(json!({})),
                granted: probe.manifest.capabilities.clone(),
            },
        )
    }));
    settings.policy = Arc::new(policy);
    settings.locale = locale;
    settings.limits = limits(64, 4);
    let api = Arc::new(MockApi::default());
    api.add_channel(Id::new(3), Some(Id::new(GUILD)));
    let config = DispatcherConfig {
        bot_id: Some(Id::new(9)),
        ..DispatcherConfig::default()
    };
    let storage = Arc::new(MemoryStorage::default());
    let dispatcher = Dispatcher::start_with_storage(
        registry,
        Arc::new(settings),
        Arc::clone(&api) as Arc<dyn DiscordApi>,
        Arc::new(TranslatorBuilder::new().unwrap().build()),
        config,
        Arc::clone(&storage) as Arc<dyn StorageBackend>,
    )
    .await
    .unwrap();
    Harness {
        dispatcher,
        api,
        storage,
    }
}

/// The log entries of the commands a module got.
fn commands_seen(module: &Probe) -> Vec<String> {
    module
        .log()
        .into_iter()
        .filter(|entry| entry.starts_with("command:"))
        .collect()
}

#[tokio::test]
async fn a_text_command_runs_with_the_options_its_slash_form_gets() {
    let module = warn_module(Behavior::LogCommand);
    let h = text_harness(&[(&module, true)], Some("!"), Locale::En).await;

    h.dispatcher
        .dispatch_message(text_message(44, "!warn <@5>   being rude"), |_| {
            Permissions::empty()
        });
    h.dispatcher.flush().await;

    let slash = CommandInvocation {
        options: vec![
            CommandOption {
                name: "user".into(),
                value: CommandOptionValue::User(Id::new(5)),
            },
            CommandOption {
                name: "reason".into(),
                value: CommandOptionValue::String("being rude".into()),
            },
        ],
        ..match command("warn", None) {
            Event::Command(invocation) => invocation,
            _ => unreachable!("`command` makes a command"),
        }
    };
    h.dispatcher.dispatch(Event::Command(slash));
    h.dispatcher.flush().await;

    let seen = commands_seen(&module);
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(seen[0], seen[1]);
}

#[tokio::test]
async fn a_burst_of_incomplete_text_commands_is_answered_up_to_a_limit() {
    let module = warn_module(Behavior::LogCommand);
    let h = text_harness(&[(&module, true)], Some("!"), Locale::Ja).await;

    for message in 0..MAX_USAGE_REPLIES as u64 {
        h.dispatcher
            .dispatch_message(text_message(100 + message, "!warn"), |_| {
                Permissions::empty()
            });
    }
    let admitted_tasks = h.dispatcher.shared.tracker.len();
    for message in MAX_USAGE_REPLIES as u64..(MAX_USAGE_REPLIES as u64 * 4) {
        h.dispatcher
            .dispatch_message(text_message(100 + message, "!warn"), |_| {
                Permissions::empty()
            });
    }
    assert_eq!(h.dispatcher.shared.tracker.len(), admitted_tasks);
    h.dispatcher.flush().await;
    for _ in 0..500 {
        if h.api.actions().len() >= MAX_USAGE_REPLIES {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    tokio::time::sleep(Duration::from_millis(20)).await;

    assert_eq!(
        h.api.actions().len(),
        MAX_USAGE_REPLIES,
        "the answers past the limit are dropped"
    );
}

#[tokio::test]
async fn a_text_command_with_missing_words_is_answered_with_its_usage_and_runs_nothing() {
    let module = warn_module(Behavior::LogCommand);
    let h = text_harness(&[(&module, true)], Some("!"), Locale::Ja).await;

    h.dispatcher
        .dispatch_message(text_message(44, "!warn"), |_| Permissions::empty());
    h.dispatcher.flush().await;
    // The usage answer is sent on its own task, which `flush` does not wait for.
    for _ in 0..500 {
        if !h.api.actions().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    assert!(commands_seen(&module).is_empty(), "nothing ran");
    let actions = h.api.actions();
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert_eq!(
        reply_text(&actions[0]),
        ("使い方: !warn <user> [reason]".to_owned(), false)
    );
}

#[tokio::test]
async fn without_a_prefix_a_message_is_never_a_text_command() {
    let module = warn_module(Behavior::LogCommand);
    let h = text_harness(&[(&module, true)], None, Locale::En).await;

    h.dispatcher
        .dispatch_message(text_message(44, "!warn <@5>"), |_| Permissions::empty());
    h.dispatcher.flush().await;

    assert_eq!(module.log(), ["load", "msg:44"]);
    assert!(h.api.actions().is_empty());
}

#[tokio::test]
async fn a_text_command_of_a_module_that_is_off_is_ignored() {
    let module = warn_module(Behavior::LogCommand);
    let h = text_harness(&[(&module, false)], Some("!"), Locale::En).await;

    h.dispatcher
        .dispatch_message(text_message(44, "!warn <@5>"), |_| Permissions::empty());
    h.dispatcher.flush().await;

    assert_eq!(module.log(), ["load"]);
    assert!(h.api.actions().is_empty());
}

#[tokio::test]
async fn the_messages_of_bots_never_run_a_text_command() {
    let module = warn_module(Behavior::LogCommand);
    let h = text_harness(&[(&module, true)], Some("!"), Locale::En).await;
    let Event::MessageCreated(mut bot) = text_message(44, "!warn <@5>") else {
        unreachable!("`text_message` makes a message");
    };
    bot.author.bot = true;

    h.dispatcher
        .dispatch_message(Event::MessageCreated(bot), |_| Permissions::empty());
    h.dispatcher.flush().await;

    assert_eq!(module.log(), ["load", "msg:44"]);
    assert!(h.api.actions().is_empty());
}

#[tokio::test]
async fn a_refused_text_command_is_explained_in_the_guilds_language() {
    let module = warn_module(Behavior::Forbidden);
    let h = text_harness(&[(&module, true)], Some("!"), Locale::En).await;

    h.dispatcher
        .dispatch_message(text_message(44, "!warn <@5> spam"), |_| {
            Permissions::empty()
        });
    h.dispatcher.flush().await;

    let actions = h.api.actions();
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert_eq!(
        reply_text(&actions[0]),
        ("I don't have permission to do that.".to_owned(), false)
    );
}

#[tokio::test]
async fn a_form_asked_for_by_a_text_command_becomes_a_notice_in_the_guilds_language() {
    let module = warn_module(Behavior::AskForForm);
    let h = text_harness(&[(&module, true)], Some("!"), Locale::Ja).await;

    h.dispatcher
        .dispatch_message(text_message(44, "!warn <@5>"), |_| Permissions::empty());
    h.dispatcher.flush().await;

    let actions = h.api.actions();
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert_eq!(
        reply_text(&actions[0]),
        (
            "テキストコマンドではフォームを使えません。スラッシュコマンドを使ってください。"
                .to_owned(),
            false
        )
    );
}

#[tokio::test]
async fn a_message_reaches_the_modules_only_once_it_is_recorded() {
    let probe = messages_only("late");
    let h = harness(
        &[(&probe, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;
    let (recorded, done) = tokio::sync::oneshot::channel::<Event>();

    h.dispatcher
        .dispatch_message_after(message(3, 1), done, |_| Permissions::empty());
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        probe.log().iter().all(|line| !line.starts_with("msg")),
        "the module must not see the message before it is recorded: {:?}",
        probe.log()
    );

    recorded.send(message(3, 1)).unwrap();
    h.dispatcher.flush().await;
    assert!(
        probe.log().iter().any(|line| line == "msg:1"),
        "{:?}",
        probe.log()
    );
}

#[tokio::test]
async fn a_module_gets_the_event_the_history_hands_back() {
    let probe = messages_only("late");
    let h = harness(
        &[(&probe, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;
    let (recorded, done) = tokio::sync::oneshot::channel::<Event>();

    h.dispatcher
        .dispatch_message_after(message(3, 1), done, |_| Permissions::empty());
    // The history changed the message while keeping it, and hands the changed event back.
    recorded.send(message(3, 2)).unwrap();
    h.dispatcher.flush().await;

    assert!(
        probe.log().iter().any(|line| line == "msg:2"),
        "{:?}",
        probe.log()
    );
    assert!(
        probe.log().iter().all(|line| line != "msg:1"),
        "the module must get the handed back event, not the one it arrived as: {:?}",
        probe.log()
    );
}

#[tokio::test(start_paused = true)]
async fn a_record_within_the_wait_comes_before_the_modules() {
    let probe = messages_only("late");
    let h = harness(
        &[(&probe, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;
    let (recorded, done) = tokio::sync::oneshot::channel::<Event>();

    h.dispatcher
        .dispatch_message_after(message(3, 1), done, |_| Permissions::empty());
    // The history keeps the message 10 seconds after it arrives, well inside the wait.
    tokio::time::sleep(Duration::from_secs(9)).await;
    assert!(
        probe.log().iter().all(|line| !line.starts_with("msg")),
        "the module must not see the message before it is recorded: {:?}",
        probe.log()
    );

    tokio::time::sleep(Duration::from_secs(1)).await;
    recorded.send(message(3, 1)).unwrap();
    h.dispatcher.flush().await;
    assert!(
        probe.log().iter().any(|line| line == "msg:1"),
        "{:?}",
        probe.log()
    );
}

#[tokio::test(start_paused = true)]
async fn a_record_past_the_wait_releases_the_lane_at_the_wait() {
    let probe = messages_only("late");
    let h = harness(
        &[(&probe, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;
    // The sender stays alive, so the history never finishes this record.
    let (_history, done) = tokio::sync::oneshot::channel::<Event>();
    let arrived = tokio::time::Instant::now();

    h.dispatcher
        .dispatch_message_after(message(3, 1), done, |_| Permissions::empty());
    assert!(
        wait_until_logged(&probe, "msg:1").await,
        "the module never saw the message: {:?}",
        probe.log()
    );
    let waited = arrived.elapsed();
    assert!(
        waited >= Duration::from_secs(25) && waited < Duration::from_secs(26),
        "the module saw the message after {waited:?}, not at the 25 second wait"
    );
}

#[tokio::test(start_paused = true)]
async fn the_wait_counts_from_arrival_not_from_the_lane() {
    let probe = messages_only("late");
    let h = harness(
        &[(&probe, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;
    let (first_recorded, first_done) = tokio::sync::oneshot::channel::<Event>();
    let (second_recorded, second_done) = tokio::sync::oneshot::channel::<Event>();
    let arrived = tokio::time::Instant::now();

    h.dispatcher
        .dispatch_message_after(message(3, 1), first_done, |_| Permissions::empty());
    h.dispatcher
        .dispatch_message_after(message(3, 2), second_done, |_| Permissions::empty());
    // The first message is kept at 20 seconds, so the lane is busy until then; the second is kept only at 30 seconds after arrival and must reach the modules at its own wait, 25 seconds after arrival, not when the lane frees up.
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(20)).await;
        let _ = first_recorded.send(message(3, 1));
    });
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(30)).await;
        let _ = second_recorded.send(message(3, 2));
    });

    assert!(
        wait_until_logged(&probe, "msg:2").await,
        "the module never saw the second message: {:?}",
        probe.log()
    );
    let waited = arrived.elapsed();
    assert!(
        waited >= Duration::from_secs(25) && waited < Duration::from_secs(26),
        "the second message reached the modules after {waited:?}, not at its 25 second wait"
    );
}

/// Polls the probe every 100 ms of virtual time. False when `line` is not logged within a minute.
async fn wait_until_logged(probe: &Probe, line: &str) -> bool {
    tokio::time::timeout(Duration::from_secs(60), async {
        while !probe.log().iter().any(|logged| logged == line) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .is_ok()
}

#[tokio::test(start_paused = true)]
async fn the_deletions_waiting_for_a_guilds_delay_are_capped() {
    let module = warn_module(Behavior::AnswerCommand);
    let policy = GuildPolicy {
        prefix: Some("!".to_owned()),
        prefix_delete_command_after: Some(Duration::from_secs(3_600)),
        ..GuildPolicy::default()
    };
    let h = text_harness_with(&[(&module, true)], policy, Locale::En).await;

    // The lanes take a few messages at a time, so the burst is flushed in parts.
    for message in 0..(crate::text_commands::MAX_PENDING_DELETIONS as u64 + 10) {
        h.dispatcher
            .dispatch_message(text_message(10_000 + message, "!warn <@5>"), |_| {
                Permissions::empty()
            });
        if message % 32 == 31 {
            h.dispatcher.flush().await;
        }
    }
    h.dispatcher.flush().await;
    tokio::time::sleep(Duration::from_secs(3_601)).await;

    let deleted = h
        .api
        .actions()
        .iter()
        .filter(|action| matches!(action, Action::DeleteMessage { .. }))
        .count();
    assert_eq!(
        deleted,
        crate::text_commands::MAX_PENDING_DELETIONS,
        "the messages past the cap stay"
    );
}

#[tokio::test(start_paused = true)]
async fn a_text_command_and_its_reply_are_deleted_after_the_guilds_delays() {
    let module = warn_module(Behavior::AnswerCommand);
    let policy = GuildPolicy {
        prefix: Some("!".to_owned()),
        prefix_delete_command_after: Some(Duration::from_secs(1)),
        prefix_delete_reply_after: Some(Duration::from_secs(3)),
        ..GuildPolicy::default()
    };
    let h = text_harness_with(&[(&module, true)], policy, Locale::En).await;

    h.dispatcher
        .dispatch_message(text_message(44, "!warn <@5>"), |_| Permissions::empty());
    h.dispatcher.flush().await;

    let deleted = || -> Vec<(u64, u64)> {
        h.api
            .actions()
            .iter()
            .filter_map(|action| match action {
                Action::DeleteMessage {
                    channel_id,
                    message_id,
                    ..
                } => Some((channel_id.get(), message_id.get())),
                _ => None,
            })
            .collect()
    };
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(deleted(), [(3, 44)], "the command goes first");
    tokio::time::sleep(Duration::from_secs(2)).await;
    let deleted = deleted();
    assert_eq!(deleted.len(), 2, "{deleted:?}");
    assert_ne!(deleted[1].1, 44, "the reply is a message of its own");
}

#[tokio::test]
async fn a_text_command_is_answered_as_a_reply_to_its_message() {
    let module = warn_module(Behavior::AnswerCommand);
    let h = text_harness(&[(&module, true)], Some("!"), Locale::En).await;

    h.dispatcher
        .dispatch_message(text_message(44, "!warn <@5>"), |_| Permissions::empty());
    h.dispatcher.flush().await;

    assert_eq!(module.log().last().map(String::as_str), Some("answered:ok"));
    let actions = h.api.actions();
    assert_eq!(actions.len(), 1, "{actions:?}");
    let Action::Respond { token, .. } = &actions[0] else {
        panic!("expected a response, got {:?}", actions[0]);
    };
    assert_eq!(token.expose(), "message:3:44");
}

#[tokio::test]
async fn a_text_command_cannot_answer_in_a_channel_of_another_guild() {
    let module = warn_module(Behavior::AnswerCommand);
    let h = text_harness(&[(&module, true)], Some("!"), Locale::En).await;
    // The channel the command was sent in now belongs to another guild.
    h.api.add_channel(Id::new(3), Some(Id::new(2)));

    h.dispatcher
        .dispatch_message(text_message(44, "!warn <@5>"), |_| Permissions::empty());
    h.dispatcher.flush().await;

    assert_eq!(
        module.log().last().map(String::as_str),
        Some("answered:forbidden")
    );
    assert!(h.api.actions().is_empty(), "nothing was sent");
}

/// A command of `guild` that carries its own interaction token.
fn command_with(guild: u64, token: &str) -> Event {
    let Event::Command(mut invocation) = command("ping", None) else {
        unreachable!()
    };
    invocation.guild_id = Id::new(guild);
    invocation.token = InteractionToken::new(token);
    Event::Command(invocation)
}

#[tokio::test]
async fn a_command_already_claimed_as_busy_takes_no_guild_reservation() {
    let module = Probe::with_command("tools", "ping");
    let h = harness(
        &[(&module, true)],
        limits(1, 4),
        DispatcherConfig::default(),
    )
    .await;

    let claimed = Arc::new(AtomicBool::new(true));
    let accepted = h.dispatcher.enqueue_recorded_at(
        command_with(1, "late"),
        None,
        None,
        Instant::now(),
        claimed,
        false,
    );

    assert!(!accepted);
    assert_eq!(h.dispatcher.pending(), 0);
    let pending = h
        .dispatcher
        .shared
        .guilds
        .get(&Id::new(1))
        .map_or(0, |lanes| lanes.state.pending.load(Ordering::Acquire));
    assert_eq!(pending, 0, "a refused command must not keep its guild busy");
}

#[tokio::test]
async fn a_command_whose_interaction_cannot_be_recorded_is_not_handed_to_a_module() {
    let module = Probe::with_command("tools", "ping");
    let config = DispatcherConfig {
        interaction_limits: InteractionLimits {
            total: 100,
            per_guild: 1,
        },
        ..DispatcherConfig::default()
    };
    // A queue budget of one command: a reservation that is not given back shows up as a drop.
    let h = harness(&[(&module, true)], limits(1, 4), config).await;

    h.dispatcher.dispatch(command_with(1, "first"));
    h.dispatcher.flush().await;
    h.dispatcher.dispatch(command_with(1, "second")); // over the limit of guild 1
    h.dispatcher.flush().await;
    // The very same interaction again is accepted (it is recorded), but only if the refused command above gave its place back.
    h.dispatcher.dispatch(command_with(1, "first"));
    h.dispatcher.flush().await;
    h.dispatcher.dispatch(command_with(2, "other-guild"));
    h.dispatcher.flush().await;

    let handled = module.log().iter().filter(|l| *l == "command").count();
    assert_eq!(
        handled, 3,
        "first, first again and the other guild; not second"
    );
    assert_eq!(h.dispatcher.pending(), 0);
    // What is kept per guild must be back at zero too: it decides when lanes are released.
    for guild in [1, 2] {
        let lanes = h.dispatcher.shared.guilds.get(&Id::new(guild)).unwrap();
        assert_eq!(
            lanes.state.pending.load(Ordering::Acquire),
            0,
            "guild {guild}"
        );
        assert_eq!(
            lanes.state.queued_commands.load(Ordering::Acquire),
            0,
            "guild {guild}"
        );
    }
}

fn due_job(module: &str) -> ScheduledJob {
    ScheduledJob {
        id: 1,
        guild_id: Id::new(GUILD),
        module: ModuleId::new(module).unwrap(),
        name: "expire".into(),
        payload: json!({}),
        attempt: 1,
        token: 1,
    }
}

#[tokio::test]
async fn a_due_job_goes_to_its_module_and_to_nobody_else() {
    let warn = Probe::new("warn", &[], &[Capability::Schedule]);
    // Subscribing to the kind does not get a module other modules' jobs.
    let spy = Probe::new("spy", &[EventKind::Scheduled], &[]);
    let h = harness(
        &[(&warn, true), (&spy, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    assert_eq!(
        h.dispatcher.run_job(due_job("warn")).await,
        JobOutcome::Done
    );

    assert_eq!(warn.log(), ["load", "scheduled"]);
    assert_eq!(spy.log(), ["load"]);
}

#[tokio::test(start_paused = true)]
async fn how_a_job_went_is_told_to_whoever_keeps_it() {
    let warn = Probe::new("warn", &[], &[]);
    let off = Probe::new("off", &[], &[]);
    let h = harness(
        &[(&warn, true), (&off, false)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;

    warn.set(Behavior::Fail);
    assert_eq!(
        h.dispatcher.run_job(due_job("warn")).await,
        JobOutcome::Failed("boom".into())
    );
    warn.set(Behavior::Panic);
    assert!(matches!(
        h.dispatcher.run_job(due_job("warn")).await,
        JobOutcome::Failed(_)
    ));
    warn.set(Behavior::Hang);
    assert!(matches!(
        h.dispatcher.run_job(due_job("warn")).await,
        JobOutcome::Failed(_)
    ));
    // Not the job's fault: switched off, or no module of that name.
    assert_eq!(h.dispatcher.run_job(due_job("off")).await, JobOutcome::Idle);
    assert_eq!(
        h.dispatcher.run_job(due_job("ghost")).await,
        JobOutcome::Gone
    );
    assert_eq!(off.log(), ["load"]);
}

#[tokio::test]
async fn a_job_of_a_module_that_could_not_be_loaded_waits_for_it() {
    let module = Probe::new("warn", &[], &[]);
    let config = DispatcherConfig {
        unavailable_modules: Arc::new(std::collections::HashSet::from([
            ModuleId::new("broken").unwrap()
        ])),
        ..DispatcherConfig::default()
    };
    let h = harness(&[(&module, true)], limits(64, 4), config).await;

    assert_eq!(
        h.dispatcher.run_job(due_job("broken")).await,
        JobOutcome::Idle
    );
    assert_eq!(
        h.dispatcher.run_job(due_job("ghost")).await,
        JobOutcome::Gone
    );
}

#[tokio::test]
async fn a_job_for_a_guild_that_is_not_allowed_waits_and_does_not_run() {
    let module = Probe::new("warn", &[], &[]);
    let config = DispatcherConfig {
        allowed_guilds: Some(Arc::new(std::collections::HashSet::from([Id::new(
            GUILD + 1,
        )]))),
        ..DispatcherConfig::default()
    };
    let h = harness(&[(&module, true)], limits(64, 4), config).await;

    assert_eq!(
        h.dispatcher.run_job(due_job("warn")).await,
        JobOutcome::Idle
    );
    assert_eq!(module.log(), ["load"]);
}

#[tokio::test]
async fn a_job_is_postponed_when_the_guild_is_full_or_the_bot_is_stopping() {
    let warn = Probe::new("warn", &[], &[]);
    let h = harness(&[(&warn, true)], limits(0, 1), DispatcherConfig::default()).await;
    assert_eq!(
        h.dispatcher.run_job(due_job("warn")).await,
        JobOutcome::Postponed
    );

    let calm = harness(&[(&warn, true)], limits(8, 1), DispatcherConfig::default()).await;
    calm.dispatcher.shutdown(Duration::from_secs(1)).await;
    assert_eq!(
        calm.dispatcher.run_job(due_job("warn")).await,
        JobOutcome::Postponed
    );
    assert_eq!(warn.log().iter().filter(|e| *e == "scheduled").count(), 0);
}

/// A dispatcher on a scheduler the test can look into.
async fn with_scheduler(probes: &[(&Arc<Probe>, bool)]) -> (Dispatcher, Arc<MemoryScheduler>) {
    let registry = Arc::new(
        ModuleRegistry::new(
            probes
                .iter()
                .map(|(probe, _)| Arc::clone(*probe) as Arc<dyn Module>)
                .collect(),
        )
        .unwrap(),
    );
    let mut settings = StaticSettings::new(probes.iter().map(|(probe, enabled)| {
        (
            probe.manifest.id.clone(),
            ModuleSettings {
                enabled: *enabled,
                config: Arc::new(json!({})),
                granted: probe.manifest.capabilities.clone(),
            },
        )
    }));
    settings.limits = limits(64, 4);
    let scheduler = Arc::new(MemoryScheduler::default());
    let dispatcher = Dispatcher::start_with_services(
        registry,
        Arc::new(settings),
        Arc::new(MockApi::default()) as Arc<dyn DiscordApi>,
        Arc::new(TranslatorBuilder::new().unwrap().build()),
        DispatcherConfig::default(),
        Arc::new(closure_core::storage::MemoryStorage::default()),
        Arc::clone(&scheduler) as Arc<dyn SchedulerBackend>,
        Arc::new(closure_core::cases::MemoryCases::default()),
        Arc::new(MemoryHistory::default()),
    )
    .await
    .unwrap();
    (dispatcher, scheduler)
}

async fn schedule_now(scheduler: &Arc<MemoryScheduler>, module: &str, name: &str) {
    let granted: CapabilitySet = [Capability::Schedule].into_iter().collect();
    Scheduler::new(
        Arc::clone(scheduler) as Arc<dyn SchedulerBackend>,
        &granted,
        ModuleId::new(module).unwrap(),
        Id::new(GUILD),
    )
    .job(name, &json!({}))
    .unwrap()
    .after(Duration::ZERO)
    .await
    .unwrap();
}

#[tokio::test]
async fn the_runner_removes_what_is_done_and_the_module_can_schedule_more() {
    let warn = Probe::new("warn", &[], &[Capability::Schedule]);
    warn.set(Behavior::ScheduleAnother);
    let (dispatcher, scheduler) = with_scheduler(&[(&warn, true)]).await;
    schedule_now(&scheduler, "warn", "expire").await;

    assert_eq!(
        crate::jobs::run_due(scheduler.as_ref(), &dispatcher).await,
        1
    );

    assert_eq!(warn.log(), ["load", "scheduled"]);
    // The job that ran is gone; the one it scheduled waits for its time.
    assert_eq!(scheduler.len(), 1);
    assert_eq!(
        crate::jobs::run_due(scheduler.as_ref(), &dispatcher).await,
        0
    );
}

#[tokio::test]
async fn the_runner_retries_a_failed_job_later_and_drops_one_of_a_module_that_is_gone() {
    let warn = Probe::new("warn", &[], &[Capability::Schedule]);
    warn.set(Behavior::Fail);
    let (dispatcher, scheduler) = with_scheduler(&[(&warn, true)]).await;
    schedule_now(&scheduler, "warn", "expire").await;
    schedule_now(&scheduler, "ghost", "expire").await;

    assert_eq!(
        crate::jobs::run_due(scheduler.as_ref(), &dispatcher).await,
        2
    );

    // The failed job is kept and waits; the ghost's is gone.
    assert_eq!(scheduler.len(), 1);
    assert_eq!(
        crate::jobs::run_due(scheduler.as_ref(), &dispatcher).await,
        0
    );
    assert!(scheduler.failed().is_empty());
}

#[tokio::test]
async fn the_runner_keeps_the_job_of_a_module_that_is_switched_off() {
    let off = Probe::new("off", &[], &[Capability::Schedule]);
    let (dispatcher, scheduler) = with_scheduler(&[(&off, false)]).await;
    schedule_now(&scheduler, "off", "expire").await;

    assert_eq!(
        crate::jobs::run_due(scheduler.as_ref(), &dispatcher).await,
        1
    );

    assert_eq!(scheduler.len(), 1);
    assert_eq!(off.log(), ["load"]);
}

#[tokio::test(start_paused = true)]
async fn the_runner_loop_runs_jobs_until_it_is_told_to_stop() {
    let warn = Probe::new("warn", &[], &[Capability::Schedule]);
    let (dispatcher, scheduler) = with_scheduler(&[(&warn, true)]).await;
    let stop = CancellationToken::new();
    let runner = tokio::spawn(crate::jobs::run_jobs(
        Arc::clone(&scheduler) as Arc<dyn SchedulerBackend>,
        dispatcher,
        stop.clone(),
    ));

    schedule_now(&scheduler, "warn", "expire").await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(warn.log(), ["load", "scheduled"]);
    assert!(scheduler.is_empty());

    stop.cancel();
    tokio::time::timeout(Duration::from_secs(1), runner)
        .await
        .expect("the runner stops")
        .unwrap();
}

#[tokio::test]
async fn a_job_the_module_cannot_handle_is_dropped_even_when_it_repeats() {
    let warn = Probe::new("warn", &[], &[Capability::Schedule]);
    warn.stop_events();
    let (dispatcher, scheduler) = with_scheduler(&[(&warn, true)]).await;
    assert_eq!(
        dispatcher.run_job(due_job("warn")).await,
        JobOutcome::Dropped
    );

    let granted: CapabilitySet = [Capability::Schedule].into_iter().collect();
    Scheduler::new(
        Arc::clone(&scheduler) as Arc<dyn SchedulerBackend>,
        &granted,
        ModuleId::new("warn").unwrap(),
        Id::new(GUILD),
    )
    .job("old", &json!({}))
    .unwrap()
    .every(Duration::from_secs(60), Duration::ZERO)
    .await
    .unwrap();
    assert_eq!(
        crate::jobs::run_due(scheduler.as_ref(), &dispatcher).await,
        1
    );
    assert!(scheduler.is_empty(), "a repeating job does not live on");
}

fn role_change() -> Event {
    Event::RolesChanged(closure_core::event::RolesChange {
        guild_id: Id::new(GUILD),
        user: user(7),
        added: vec![Id::new(5)],
        removed: vec![],
    })
}

fn thread(id: u64, parent: Option<u64>) -> closure_core::event::ThreadInfo {
    closure_core::event::ThreadInfo {
        id: Id::new(id),
        guild_id: Id::new(GUILD),
        parent_id: parent.map(Id::new),
        name: "thread".into(),
        owner_id: Some(Id::new(7)),
        archived: false,
        locked: false,
        created_at: None,
    }
}

fn case_announced() -> Event {
    Event::CaseCreated(closure_core::cases::Case {
        number: 1,
        guild_id: Id::new(GUILD),
        module: ModuleId::new("recorder").unwrap(),
        kind: closure_core::cases::CaseKind::new("warn").unwrap(),
        target: Id::new(9),
        moderator: Id::new(8),
        reason: None,
        created_at: 0,
        expires_at: None,
        revoked: None,
        source: closure_core::cases::CaseSource::Command,
        hidden: false,
    })
}

/// One event of every kind this file adds, in the order `kinds` lists them.
fn new_kind_events() -> Vec<(EventKind, Event)> {
    vec![
        (EventKind::RolesChanged, role_change()),
        (
            EventKind::ThreadCreated,
            Event::ThreadCreated(thread(20, Some(3))),
        ),
        (
            EventKind::ThreadArchived,
            Event::ThreadArchived(thread(20, Some(3))),
        ),
        (
            EventKind::ThreadUnarchived,
            Event::ThreadUnarchived(thread(20, Some(3))),
        ),
        (
            EventKind::ThreadDeleted,
            Event::ThreadDeleted {
                guild_id: Id::new(GUILD),
                thread_id: Id::new(20),
                parent_id: Id::new(3),
            },
        ),
        (EventKind::CaseCreated, case_announced()),
    ]
}

#[tokio::test]
async fn each_new_kind_reaches_the_modules_subscribed_to_it_and_no_other() {
    let events = new_kind_events();
    let probes: Vec<Arc<Probe>> = events
        .iter()
        .enumerate()
        .map(|(index, (kind, _))| Probe::new(&format!("m{index}"), &[*kind], &[]))
        .collect();
    let refs: Vec<(&Arc<Probe>, bool)> = probes.iter().map(|probe| (probe, true)).collect();
    let h = harness(&refs, limits(64, 1), DispatcherConfig::default()).await;

    for (_, event) in events.iter().cloned() {
        h.dispatcher.dispatch(event);
    }
    h.dispatcher.flush().await;

    for (probe, (kind, _)) in probes.iter().zip(&events) {
        assert_eq!(probe.log(), ["load", kind.as_str()], "{}", kind.as_str());
    }
}

#[tokio::test]
async fn a_module_filtering_on_the_parent_channel_gets_only_the_threads_in_it() {
    let log = shared_log();
    let watcher = Probe::subscribed(
        "watcher",
        Subscription::new(EventKind::ThreadCreated).in_channels([Id::new(3)]),
        &log,
    );
    let h = harness(
        &[(&watcher, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher
        .dispatch(Event::ThreadCreated(thread(20, Some(3))));
    h.dispatcher
        .dispatch(Event::ThreadCreated(thread(21, Some(4))));
    h.dispatcher.flush().await;

    assert_eq!(seen(&log), ["watcher:thread_created"]);
}

#[tokio::test]
async fn a_recorded_case_reaches_every_subscriber_once_the_creator_included() {
    let recorder = Probe::new(
        "recorder",
        &[EventKind::MessageCreated, EventKind::CaseCreated],
        &[Capability::Cases],
    );
    recorder.set(Behavior::RecordCaseOnMessage);
    let listener = Probe::new("listener", &[EventKind::CaseCreated], &[]);
    let bystander = messages_only("bystander");
    let h = harness(
        &[(&recorder, true), (&listener, true), (&bystander, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.flush().await;

    assert_eq!(
        recorder.log(),
        ["load", "msg:1", "case:1:1", "case_created"]
    );
    assert_eq!(listener.log(), ["load", "case_created"]);
    assert_eq!(bystander.log(), ["load", "msg:1"]);
}

#[tokio::test]
async fn a_failing_subscriber_does_not_fail_the_recording() {
    let recorder = Probe::new(
        "recorder",
        &[EventKind::MessageCreated],
        &[Capability::Cases],
    );
    recorder.set(Behavior::RecordCaseOnMessage);
    let failing = Probe::new("failing", &[EventKind::CaseCreated], &[]);
    failing.set(Behavior::Fail);
    let h = harness(
        &[(&recorder, true), (&failing, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.flush().await;

    assert!(recorder.log().contains(&"case:1:1".to_owned()));
    assert_eq!(failing.log(), ["load", "case_created"]);
}

#[tokio::test]
async fn a_case_that_was_not_recorded_is_not_announced() {
    // Not granted `cases`: the recording is refused, so nobody hears of a case.
    let refused = Probe::new("refused", &[EventKind::MessageCreated], &[]);
    refused.set(Behavior::RecordCaseOnMessage);
    let listener = Probe::new("listener", &[EventKind::CaseCreated], &[]);
    let h = harness(
        &[(&refused, true), (&listener, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(message(3, 1));
    h.dispatcher.flush().await;

    assert!(refused.log().iter().all(|line| !line.starts_with("case:")));
    assert_eq!(listener.log(), ["load"]);
}

#[tokio::test]
async fn a_case_made_while_its_announcement_is_handled_is_not_announced_again() {
    let recorder = Probe::new(
        "recorder",
        &[EventKind::MessageCreated, EventKind::CaseCreated],
        &[Capability::Cases],
    );
    // Records for every event it gets, the case announcements included.
    recorder.set(Behavior::RecordCase);
    let h = harness(
        &[(&recorder, true)],
        limits(64, 1),
        DispatcherConfig::default(),
    )
    .await;

    h.dispatcher.dispatch(message(3, 1));
    // Without the guard each announcement records another case, and the chain never ends.
    tokio::time::timeout(Duration::from_secs(5), h.dispatcher.flush())
        .await
        .expect("the announcements of the cases do not end");

    let log = recorder.log();
    assert_eq!(
        log.iter().filter(|line| *line == "case_created").count(),
        1,
        "{log:?}"
    );
    assert_eq!(
        log.iter().filter(|line| line.starts_with("case:")).count(),
        2,
        "{log:?}"
    );
}

#[tokio::test]
async fn a_module_reads_a_kept_message_only_with_the_capability() {
    let history = Arc::new(MemoryHistory::default());
    let reader = Probe::new(
        "reader",
        &[EventKind::MessageCreated],
        &[Capability::ReadMessageHistory],
    );
    reader.set(Behavior::ReadHistoryOfMessage);
    let plain = Probe::new("plain", &[EventKind::MessageCreated], &[]);
    plain.set(Behavior::ReadHistoryOfMessage);
    let h = harness_with_history(
        &[(&reader, true), (&plain, true)],
        limits(64, 1),
        DispatcherConfig::default(),
        Arc::clone(&history) as Arc<dyn HistoryBackend>,
    )
    .await;

    // The host keeps the message before the modules hear of it, as the gateway hook does.
    let mut event = message(3, 1);
    if let Event::MessageCreated(info) = &mut event {
        info.content = "hello".into();
        history.save(&SavedMessage::from_info(info)).await.unwrap();
    }
    h.dispatcher.dispatch(event);
    h.dispatcher.flush().await;

    assert_eq!(reader.log(), ["load", "msg:1", "history:hello"]);
    assert_eq!(
        plain.log()[2],
        "history:error:the module is not granted the capability `message_history`"
    );
}

/// Counts the calls a backend gets; it answers a standing search with nothing, so only the count shows which method was called.
#[derive(Default)]
struct StandingCounter {
    standing: std::sync::atomic::AtomicUsize,
    listed: std::sync::atomic::AtomicUsize,
}

#[async_trait]
impl CaseBackend for StandingCounter {
    async fn create(&self, _: &ModuleId, _: GuildId, _: NewCase) -> Result<Case, CaseError> {
        Err(CaseError::Unavailable)
    }

    async fn get(&self, _: GuildId, _: i64) -> Result<Option<Case>, CaseError> {
        Err(CaseError::Unavailable)
    }

    async fn list_for_target(
        &self,
        _: GuildId,
        _: UserId,
        _: Option<i64>,
        _: usize,
    ) -> Result<Vec<Case>, CaseError> {
        self.listed
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(Vec::new())
    }

    async fn list_recent(
        &self,
        _: GuildId,
        _: Option<i64>,
        _: usize,
    ) -> Result<Vec<Case>, CaseError> {
        Err(CaseError::Unavailable)
    }

    async fn revoke(
        &self,
        _: GuildId,
        _: i64,
        _: UserId,
        _: Option<String>,
    ) -> Result<Case, CaseError> {
        Err(CaseError::Unavailable)
    }

    async fn list_standing(
        &self,
        _: GuildId,
        _: UserId,
        _: &str,
        _: i64,
        _: usize,
    ) -> Result<Vec<Case>, CaseError> {
        self.standing
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(Vec::new())
    }
}

#[tokio::test]
async fn a_standing_search_is_answered_by_the_backend_itself() {
    let backend = Arc::new(StandingCounter::default());
    let cases = NotifyingCases {
        inner: Arc::clone(&backend) as Arc<dyn CaseBackend>,
        shared: Weak::new(),
    };

    let found = cases
        .list_standing(Id::new(GUILD), Id::new(5), "ban", 0, 10)
        .await;

    assert_eq!(found, Ok(Vec::new()));
    assert_eq!(
        backend.standing.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the search reaches the backend's own query"
    );
    assert_eq!(
        backend.listed.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "the search is not paged through the listings"
    );
}

#[tokio::test]
async fn a_dm_component_uses_the_saved_message_route_not_its_placeholder_guild() {
    let module = Probe::new(
        "tools",
        &[EventKind::Component],
        &[Capability::RespondToInteractions],
    );
    module.set(Behavior::RespondToClick);
    let h = harness(
        &[(&module, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;
    assert_eq!(module.log(), ["load"]);
    module.log.lock().unwrap().clear();
    let custom_id = "tools:rate:7:ticket-1";
    DirectMessageComponentRoutes::new(Arc::clone(&h.storage) as Arc<dyn StorageBackend>)
        .record(&DirectMessageComponentRoute {
            message_id: Id::new(900),
            channel_id: Id::new(300),
            guild_id: Id::new(1),
            module_id: ModuleId::new("tools").unwrap(),
            user_id: Id::new(7),
            custom_ids: vec![custom_id.into()],
        })
        .await
        .unwrap();

    let make_click = |custom_id: &str, guild: u64, token: &str, user_id: u64| {
        Event::DirectMessageComponent(ComponentInvocation {
            interaction_id: Id::new(51),
            application_id: Id::new(60),
            token: InteractionToken::new(token),
            guild_id: Id::new(guild),
            channel_id: Id::new(300),
            message_id: Id::new(900),
            user: user(user_id),
            roles: Vec::new(),
            invoker_permissions: Permissions::empty(),
            locale: Some(Locale::Ja),
            custom_id: custom_id.into(),
            values: Vec::new(),
        })
    };

    assert!(
        h.dispatcher
            .try_dispatch(make_click(custom_id, 999, "dm-token", 7))
    );
    h.dispatcher.flush().await;
    assert_eq!(
        module.log(),
        ["dm_component:1", "answered:true forged:true"]
    );
    assert_eq!(
        h.api.actions().len(),
        1,
        "only the module's own answer was sent"
    );

    assert!(
        h.dispatcher
            .try_dispatch(make_click("tools:rate:7:forged", 2, "forged-token", 7))
    );
    h.dispatcher.flush().await;
    assert_eq!(
        module.log(),
        ["dm_component:1", "answered:true forged:true"]
    );
    assert_eq!(
        h.api.actions().len(),
        2,
        "the forged click only gets a host refusal"
    );

    assert!(
        h.dispatcher
            .try_dispatch(make_click(custom_id, 2, "wrong-user", 8))
    );
    h.dispatcher.flush().await;
    assert_eq!(
        module.log(),
        ["dm_component:1", "answered:true forged:true"]
    );
    assert_eq!(
        h.api.actions().len(),
        3,
        "another recipient gets only a host refusal"
    );
}

#[tokio::test]
async fn a_dm_component_does_not_bypass_the_configured_guild_allowlist() {
    let module = Probe::new(
        "tools",
        &[EventKind::Component],
        &[Capability::RespondToInteractions],
    );
    let h = harness(
        &[(&module, true)],
        limits(64, 4),
        DispatcherConfig {
            allowed_guilds: Some(Arc::new(HashSet::from([Id::new(2)]))),
            ..DispatcherConfig::default()
        },
    )
    .await;
    assert_eq!(module.log(), ["load"]);
    module.log.lock().unwrap().clear();
    let custom_id = "tools:rate:7:ticket-1";
    DirectMessageComponentRoutes::new(Arc::clone(&h.storage) as Arc<dyn StorageBackend>)
        .record(&DirectMessageComponentRoute {
            message_id: Id::new(900),
            channel_id: Id::new(300),
            guild_id: Id::new(1),
            module_id: ModuleId::new("tools").unwrap(),
            user_id: Id::new(7),
            custom_ids: vec![custom_id.into()],
        })
        .await
        .unwrap();

    h.dispatcher
        .dispatch(Event::DirectMessageComponent(ComponentInvocation {
            interaction_id: Id::new(52),
            application_id: Id::new(60),
            token: InteractionToken::new("not-allowlisted"),
            guild_id: Id::new(2),
            channel_id: Id::new(300),
            message_id: Id::new(900),
            user: user(7),
            roles: Vec::new(),
            invoker_permissions: Permissions::empty(),
            locale: Some(Locale::Ja),
            custom_id: custom_id.into(),
            values: Vec::new(),
        }));
    h.dispatcher.flush().await;

    assert!(module.log().is_empty());
    assert_eq!(
        h.api.actions().len(),
        1,
        "the host refuses before module dispatch"
    );
}

fn direct_modal(message_id: u64, channel_id: u64, user_id: u64, custom_id: &str) -> Event {
    Event::DirectMessageModal {
        message_id: Id::new(message_id),
        submission: ModalSubmission {
            interaction_id: Id::new(53),
            application_id: Id::new(60),
            token: InteractionToken::new("dm-modal-token"),
            guild_id: Id::new(999),
            channel_id: Id::new(channel_id),
            user: user(user_id),
            roles: Vec::new(),
            invoker_permissions: Permissions::empty(),
            locale: Some(Locale::Ja),
            custom_id: custom_id.into(),
            fields: vec![("why".into(), "spam".into())],
            values: Vec::new(),
        },
    }
}

async fn save_dm_modal_route(storage: &Arc<MemoryStorage>, message_id: u64, user_id: u64) {
    DirectMessageComponentRoutes::new(Arc::clone(storage) as Arc<dyn StorageBackend>)
        .record(&DirectMessageComponentRoute {
            message_id: Id::new(message_id),
            channel_id: Id::new(300),
            guild_id: Id::new(1),
            module_id: ModuleId::new("tools").unwrap(),
            user_id: Id::new(user_id),
            custom_ids: vec!["tools:rate:7:ticket-1".into()],
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_dm_modal_reaches_the_module_of_its_saved_route_in_that_guild() {
    let module = Probe::new(
        "tools",
        &[EventKind::Modal],
        &[Capability::RespondToInteractions],
    );
    module.set(Behavior::LogModal);
    let h = harness(
        &[(&module, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;
    module.log.lock().unwrap().clear();
    save_dm_modal_route(&h.storage, 900, 7).await;

    h.dispatcher
        .dispatch(direct_modal(900, 300, 7, "tools:survey:7"));
    h.dispatcher.flush().await;

    assert_eq!(module.log(), ["modal", "modal:1:tools:survey:7:7"]);
    assert!(h.api.actions().is_empty());
}

#[tokio::test]
async fn a_dm_modal_from_another_recipient_channel_message_or_module_is_refused() {
    let module = Probe::new(
        "tools",
        &[EventKind::Modal],
        &[Capability::RespondToInteractions],
    );
    module.set(Behavior::LogModal);
    let h = harness(
        &[(&module, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;
    module.log.lock().unwrap().clear();
    save_dm_modal_route(&h.storage, 900, 7).await;

    let refused = [
        direct_modal(900, 300, 8, "tools:survey:7"),
        direct_modal(900, 301, 7, "tools:survey:7"),
        direct_modal(901, 300, 7, "tools:survey:7"),
        direct_modal(900, 300, 7, "other:survey:7"),
    ];
    for (count, event) in refused.into_iter().enumerate() {
        h.dispatcher.dispatch(event);
        h.dispatcher.flush().await;
        assert!(
            module.log().is_empty(),
            "refused modal {count} reached the module"
        );
        assert_eq!(
            h.api.actions().len(),
            count + 1,
            "refused modal {count} gets only a host refusal"
        );
    }
}

#[tokio::test]
async fn a_dm_modal_whose_route_has_expired_is_refused() {
    let module = Probe::new(
        "tools",
        &[EventKind::Modal],
        &[Capability::RespondToInteractions],
    );
    module.set(Behavior::LogModal);
    let h = harness(
        &[(&module, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;
    module.log.lock().unwrap().clear();
    let route = DirectMessageComponentRoute {
        message_id: Id::new(900),
        channel_id: Id::new(300),
        guild_id: Id::new(1),
        module_id: ModuleId::new("tools").unwrap(),
        user_id: Id::new(7),
        custom_ids: vec!["tools:rate:7:ticket-1".into()],
    };
    h.storage
        .insert_direct_message_component_route(
            Id::new(900),
            serde_json::to_value(&route).unwrap(),
            // The store keeps a route for at least a second.
            Duration::from_secs(1),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(2100)).await;

    h.dispatcher
        .dispatch(direct_modal(900, 300, 7, "tools:survey:7"));
    h.dispatcher.flush().await;

    assert!(module.log().is_empty());
    assert_eq!(
        h.api.actions().len(),
        1,
        "an expired route gets only a host refusal"
    );
}

#[tokio::test]
async fn a_guild_modal_is_delivered_without_a_dm_route() {
    let module = Probe::new(
        "tools",
        &[EventKind::Modal],
        &[Capability::RespondToInteractions],
    );
    module.set(Behavior::LogModal);
    let h = harness(
        &[(&module, true)],
        limits(64, 4),
        DispatcherConfig::default(),
    )
    .await;
    module.log.lock().unwrap().clear();

    h.dispatcher.dispatch(Event::Modal(ModalSubmission {
        interaction_id: Id::new(54),
        application_id: Id::new(60),
        token: InteractionToken::new("guild-modal-token"),
        guild_id: Id::new(GUILD),
        channel_id: Id::new(3),
        user: user(7),
        roles: Vec::new(),
        invoker_permissions: Permissions::empty(),
        locale: Some(Locale::Ja),
        custom_id: "tools:survey:7".into(),
        fields: Vec::new(),
        values: Vec::new(),
    }));
    h.dispatcher.flush().await;

    assert_eq!(
        module.log(),
        ["modal", &format!("modal:{GUILD}:tools:survey:7:7")]
    );
    assert!(h.api.actions().is_empty());
}
