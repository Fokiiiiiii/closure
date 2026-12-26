use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use twilight_model::gateway::Intents;
use twilight_model::guild::Permissions;
use twilight_model::id::Id;
use twilight_model::id::marker::{
    ApplicationMarker, ChannelMarker, EmojiMarker, GuildMarker, InteractionMarker, MessageMarker,
    RoleMarker, StageMarker, StickerMarker, UserMarker,
};

use crate::action::Emoji;
use crate::cases::Case;
use crate::locale::Locale;
use crate::schedule::ScheduledJob;

pub type GuildId = Id<GuildMarker>;
pub type ChannelId = Id<ChannelMarker>;
pub type UserId = Id<UserMarker>;
pub type RoleId = Id<RoleMarker>;
pub type MessageId = Id<MessageMarker>;
pub type InteractionId = Id<InteractionMarker>;
pub type ApplicationId = Id<ApplicationMarker>;
pub type EmojiId = Id<EmojiMarker>;
pub type StickerId = Id<StickerMarker>;
pub type StageId = Id<StageMarker>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserInfo {
    pub id: UserId,
    pub name: String,
    pub bot: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberInfo {
    pub guild_id: GuildId,
    pub user: UserInfo,
    pub roles: Vec<RoleId>,
    pub nick: Option<String>,
    /// Unix seconds.
    pub joined_at: Option<i64>,
    /// Unix seconds; present while the member is timed out.
    pub timed_out_until: Option<i64>,
}

/// A file attached to a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentInfo {
    pub id: u64,
    pub filename: String,
    /// Size in bytes.
    pub size: u64,
    /// `None` when Discord does not know the type.
    pub content_type: Option<String>,
    /// Where Discord serves the file; a message that lost it has an empty one.
    #[serde(default)]
    pub url: String,
}

/// A message in a guild. `created_at` is when it was sent, also on a `MessageUpdated` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageInfo {
    pub id: MessageId,
    pub channel_id: ChannelId,
    pub guild_id: GuildId,
    pub author: UserInfo,
    /// Roles of the author. Empty when the gateway did not include member data.
    pub author_roles: Vec<RoleId>,
    /// Empty when the bot lacks the message content intent or the update did not carry it.
    pub content: String,
    pub mentioned_users: Vec<UserId>,
    #[serde(default)]
    pub mentioned_roles: Vec<RoleId>,
    pub mentions_everyone: bool,
    #[serde(default)]
    pub attachments: Vec<AttachmentInfo>,
    /// The attachments this edit took away: those the message had before the edit and no longer has.
    /// Only an edit gets them, and only where the history keeps messages; empty otherwise.
    #[serde(default)]
    pub removed_attachments: Vec<AttachmentInfo>,
    /// The text the message had before this edit. Only an edit gets it, and only where the history
    /// keeps messages; `None` otherwise.
    #[serde(default)]
    pub previous_content: Option<String>,
    /// Number of embeds (link previews included).
    #[serde(default)]
    pub embed_count: u32,
    /// The text of the embeds, one part to a line: titles, descriptions, fields, authors and
    /// footers. Empty when there are none.
    #[serde(default)]
    pub embeds_text: String,
    #[serde(default)]
    pub sticker_count: u32,
    /// The message this one replies to. `None` for anything that is not a reply.
    #[serde(default)]
    pub reply_to: Option<MessageId>,
    /// Posted by a webhook rather than a user (`author` is then the webhook's user).
    #[serde(default)]
    pub from_webhook: bool,
    /// Unix seconds, when the message was sent.
    #[serde(default)]
    pub created_at: i64,
    /// Unix seconds of the last edit; `None` when it was never edited.
    #[serde(default)]
    pub edited_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactionInfo {
    pub guild_id: GuildId,
    pub channel_id: ChannelId,
    pub message_id: MessageId,
    pub user_id: UserId,
    pub emoji: Emoji,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelInfo {
    pub id: ChannelId,
    pub guild_id: GuildId,
    pub name: Option<String>,
    pub parent_id: Option<ChannelId>,
    /// The topic of a text channel or a forum, when it has one.
    #[serde(default)]
    pub topic: Option<String>,
    #[serde(default)]
    pub nsfw: bool,
    /// The permission overwrites of the channel, one per role or member they name.
    #[serde(default)]
    pub overwrites: Vec<OverwriteInfo>,
}

/// What a permission overwrite of a channel allows and denies for one role or member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverwriteInfo {
    pub target: OverwriteTarget,
    pub allow: Permissions,
    pub deny: Permissions,
}

/// The role or member a permission overwrite applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum OverwriteTarget {
    Role(RoleId),
    Member(UserId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleInfo {
    pub id: RoleId,
    pub guild_id: GuildId,
    pub name: String,
    pub position: i64,
    pub permissions: Permissions,
    /// The colour as Discord has it: `0` for none.
    #[serde(default)]
    pub color: u32,
    #[serde(default)]
    pub hoist: bool,
    #[serde(default)]
    pub mentionable: bool,
}

/// An emoji of a guild.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmojiInfo {
    pub id: EmojiId,
    pub guild_id: GuildId,
    pub name: String,
    pub animated: bool,
    pub available: bool,
}

/// A sticker of a guild.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StickerInfo {
    pub id: StickerId,
    pub guild_id: GuildId,
    pub name: String,
    /// The description the sticker was given; empty when it has none.
    pub description: String,
    pub available: bool,
}

/// A stage instance: a stage channel that is live, with its topic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageInfo {
    pub id: StageId,
    pub guild_id: GuildId,
    pub channel_id: ChannelId,
    pub topic: String,
}

/// A member gained or lost roles. Only sent when the bot knew the roles the member had before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RolesChange {
    pub guild_id: GuildId,
    pub user: UserInfo,
    pub added: Vec<RoleId>,
    pub removed: Vec<RoleId>,
}

/// A thread: a channel started from a message or made in a channel that has `parent_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadInfo {
    pub id: ChannelId,
    pub guild_id: GuildId,
    pub parent_id: Option<ChannelId>,
    pub name: String,
    pub owner_id: Option<UserId>,
    pub archived: bool,
    pub locked: bool,
    /// Unix seconds, when Discord reports when the thread was made.
    pub created_at: Option<i64>,
}

/// The token of an interaction. It authorises replies for fifteen minutes, so it is
/// redacted from `Debug` output and must never reach logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct InteractionToken(String);

impl InteractionToken {
    #[must_use]
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// The token of a text command. Discord never issued it: the reply goes to the invoking
    /// message instead. Discord tokens contain no `:`, so the two cannot be confused.
    #[must_use]
    pub fn for_text_command(channel: ChannelId, message: MessageId) -> Self {
        Self(format!(
            "{TEXT_COMMAND_PREFIX}{}:{}",
            channel.get(),
            message.get()
        ))
    }

    /// The channel and the invoking message, when this is the token of a text command.
    #[must_use]
    pub fn text_command_message(&self) -> Option<(ChannelId, MessageId)> {
        let (channel, message) = self.0.strip_prefix(TEXT_COMMAND_PREFIX)?.split_once(':')?;
        Some((
            Id::new_checked(channel.parse().ok()?)?,
            Id::new_checked(message.parse().ok()?)?,
        ))
    }
}

const TEXT_COMMAND_PREFIX: &str = "message:";

impl fmt::Debug for InteractionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("InteractionToken(<redacted>)")
    }
}

/// What a `mentionable` option picked: a member or a role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mentionable {
    User(UserId),
    Role(RoleId),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum CommandOptionValue {
    String(String),
    Integer(i64),
    Number(f64),
    Boolean(bool),
    User(UserId),
    Channel(ChannelId),
    Role(RoleId),
    Attachment(AttachmentInfo),
    Mentionable(Mentionable),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandOption {
    pub name: String,
    pub value: CommandOptionValue,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandInvocation {
    pub interaction_id: InteractionId,
    pub application_id: ApplicationId,
    pub token: InteractionToken,
    pub guild_id: GuildId,
    pub channel_id: ChannelId,
    pub user: UserInfo,
    /// The roles the invoker holds in the guild.
    pub roles: Vec<RoleId>,
    /// Permissions of the invoker in the channel, as computed by Discord.
    pub invoker_permissions: Permissions,
    /// Locale of the invoking user, when Discord reports one this bot supports.
    pub locale: Option<Locale>,
    pub command: String,
    /// The subcommand, or `group sub` for a subcommand of a group (a space keeps the levels apart).
    pub subcommand: Option<String>,
    pub options: Vec<CommandOption>,
}

/// A click on a button or a choice in a select menu, on a message of the bot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentInvocation {
    pub interaction_id: InteractionId,
    pub application_id: ApplicationId,
    pub token: InteractionToken,
    pub guild_id: GuildId,
    pub channel_id: ChannelId,
    /// The message the component is on.
    pub message_id: MessageId,
    pub user: UserInfo,
    pub roles: Vec<RoleId>,
    pub invoker_permissions: Permissions,
    pub locale: Option<Locale>,
    /// The id the module gave the component; it starts with the id of the module (`module:..`).
    pub custom_id: String,
    /// What was chosen in a select menu; empty for a button.
    pub values: Vec<String>,
}

/// A submitted value from a supported modal component.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ModalValue {
    Text(String),
    StringSelect(Vec<String>),
    UserSelect(Vec<String>),
    RoleSelect(Vec<String>),
    MentionableSelect(Vec<String>),
    ChannelSelect(Vec<String>),
    RadioGroup(Option<String>),
    CheckboxGroup(Vec<String>),
}

/// A modal value paired with the custom id used to request it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModalValueField {
    pub custom_id: String,
    pub value: ModalValue,
}

/// A modal that the user filled in and sent.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ModalSubmission {
    pub interaction_id: InteractionId,
    pub application_id: ApplicationId,
    pub token: InteractionToken,
    pub guild_id: GuildId,
    pub channel_id: ChannelId,
    pub user: UserInfo,
    pub roles: Vec<RoleId>,
    pub invoker_permissions: Permissions,
    pub locale: Option<Locale>,
    /// The id the module gave the modal; it starts with the id of the module.
    pub custom_id: String,
    /// The text of each `TextInput`, by the input's id, in the order of the modal.
    pub fields: Vec<(String, String)>,
    /// Typed values of the supported interactive modal components.
    #[serde(default)]
    pub values: Vec<ModalValueField>,
}

impl ModalSubmission {
    /// Finds a submitted value by the component's custom id.
    #[must_use]
    pub fn value(&self, custom_id: &str) -> Option<&ModalValue> {
        self.values
            .iter()
            .find(|field| field.custom_id == custom_id)
            .map(|field| &field.value)
    }
}

impl ModalSubmission {
    /// What the user wrote in the input `custom_id`.
    #[must_use]
    pub fn field(&self, custom_id: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(id, _)| id == custom_id)
            .map(|(_, value)| value.as_str())
    }
}

/// What a context-menu command was used on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(
    clippy::large_enum_variant,
    reason = "a context command gets one target and hands it on at once; boxing it would allocate per command"
)]
pub enum ContextTarget {
    /// A member or a user (the user's id, name and bot flag).
    User(UserInfo),
    /// A message of the guild.
    Message(MessageInfo),
}

/// A context-menu command (on a user or on a message) used by a member.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextInvocation {
    pub interaction_id: InteractionId,
    pub application_id: ApplicationId,
    pub token: InteractionToken,
    pub guild_id: GuildId,
    pub channel_id: ChannelId,
    pub user: UserInfo,
    pub roles: Vec<RoleId>,
    pub invoker_permissions: Permissions,
    pub locale: Option<Locale>,
    pub command: String,
    pub target: ContextTarget,
}

/// A user typing in an option of a command: Discord asks the module for choices to offer. It
/// is answered with [`crate::action::InteractionResponse::Autocomplete`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutocompleteInvocation {
    pub interaction_id: InteractionId,
    pub application_id: ApplicationId,
    pub token: InteractionToken,
    pub guild_id: GuildId,
    pub channel_id: ChannelId,
    pub user: UserInfo,
    pub roles: Vec<RoleId>,
    pub invoker_permissions: Permissions,
    pub locale: Option<Locale>,
    pub command: String,
    /// The subcommand, or `group sub` (see [`CommandInvocation::subcommand`]).
    pub subcommand: Option<String>,
    /// The option the user is typing in.
    pub focused_option: String,
    /// What the user typed so far.
    pub focused: String,
    /// The other options the user already filled in; the focused one is not among them.
    pub options: Vec<CommandOption>,
}

impl AutocompleteInvocation {
    #[must_use]
    pub fn option(&self, name: &str) -> Option<&CommandOptionValue> {
        self.options
            .iter()
            .find(|option| option.name == name)
            .map(|option| &option.value)
    }
}

/// What every interaction (a command, a click, a submitted modal) has in common: where it came
/// from, who sent it, and what to answer it with.
pub trait InteractionRef: Send + Sync {
    fn interaction_id(&self) -> InteractionId;
    fn token(&self) -> &InteractionToken;
    fn guild_id(&self) -> GuildId;
    fn channel_id(&self) -> ChannelId;
    fn user(&self) -> &UserInfo;
    fn roles(&self) -> &[RoleId];
    fn invoker_permissions(&self) -> Permissions;
    fn locale(&self) -> Option<Locale>;
}

macro_rules! interaction_ref {
    ($ty:ty) => {
        impl InteractionRef for $ty {
            fn interaction_id(&self) -> InteractionId {
                self.interaction_id
            }

            fn token(&self) -> &InteractionToken {
                &self.token
            }

            fn guild_id(&self) -> GuildId {
                self.guild_id
            }

            fn channel_id(&self) -> ChannelId {
                self.channel_id
            }

            fn user(&self) -> &UserInfo {
                &self.user
            }

            fn roles(&self) -> &[RoleId] {
                &self.roles
            }

            fn invoker_permissions(&self) -> Permissions {
                self.invoker_permissions
            }

            fn locale(&self) -> Option<Locale> {
                self.locale
            }
        }
    };
}

interaction_ref!(CommandInvocation);
interaction_ref!(ComponentInvocation);
interaction_ref!(ModalSubmission);
interaction_ref!(AutocompleteInvocation);
interaction_ref!(ContextInvocation);

impl CommandInvocation {
    #[must_use]
    pub fn option(&self, name: &str) -> Option<&CommandOptionValue> {
        self.options
            .iter()
            .find(|option| option.name == name)
            .map(|option| &option.value)
    }
}

/// The stable event model handed to modules. It is deliberately independent of Twilight's payload types
/// so that gateway library upgrades and non-native modules do not leak into module code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Event {
    GuildAvailable {
        guild_id: GuildId,
        name: String,
        /// The community locale the guild chose in Discord, when supported by this bot.
        preferred_locale: Option<Locale>,
    },
    GuildRemoved {
        guild_id: GuildId,
    },
    MemberJoined(MemberInfo),
    MemberUpdated(MemberInfo),
    MemberLeft {
        guild_id: GuildId,
        user: UserInfo,
    },
    /// The member who just left, as the bot last knew them: with their roles and nickname, which
    /// Discord no longer tells. Follows [`Event::MemberLeft`], and only when the bot knew them.
    MemberDeparted(MemberInfo),
    MessageCreated(MessageInfo),
    MessageUpdated(MessageInfo),
    MessageDeleted {
        guild_id: GuildId,
        channel_id: ChannelId,
        message_id: MessageId,
    },
    MessagesBulkDeleted {
        guild_id: GuildId,
        channel_id: ChannelId,
        message_ids: Vec<MessageId>,
    },
    ReactionAdded(ReactionInfo),
    ReactionRemoved(ReactionInfo),
    BanAdded {
        guild_id: GuildId,
        user: UserInfo,
    },
    BanRemoved {
        guild_id: GuildId,
        user: UserInfo,
    },
    ChannelCreated(ChannelInfo),
    ChannelUpdated(ChannelInfo),
    ChannelDeleted(ChannelInfo),
    RoleCreated(RoleInfo),
    RoleUpdated(RoleInfo),
    RoleDeleted {
        guild_id: GuildId,
        role_id: RoleId,
    },
    RolesChanged(RolesChange),
    /// A channel was changed. Sent with `ChannelUpdated`, and only when the bot knew the channel
    /// before the change.
    ChannelChanged {
        before: ChannelInfo,
        after: ChannelInfo,
    },
    /// A role was changed. Sent with `RoleUpdated`, and only when the bot knew the role before.
    RoleChanged {
        before: RoleInfo,
        after: RoleInfo,
    },
    /// A member's nickname was changed, against the nickname the bot knew before.
    NicknameChanged {
        guild_id: GuildId,
        user: UserInfo,
        before: Option<String>,
        after: Option<String>,
    },
    /// A member was timed out, or the timeout was lifted, against the timeout the bot knew before.
    TimeoutChanged {
        guild_id: GuildId,
        user: UserInfo,
        before: Option<i64>,
        after: Option<i64>,
    },
    /// A member joined a voice channel, left one, or moved to another. `before` and `after` are
    /// the channels, `None` when the member was in none.
    VoiceStateChanged {
        guild_id: GuildId,
        user: UserInfo,
        before: Option<ChannelId>,
        after: Option<ChannelId>,
    },
    EmojiCreated(EmojiInfo),
    EmojiDeleted(EmojiInfo),
    EmojiUpdated {
        before: EmojiInfo,
        after: EmojiInfo,
    },
    StickerCreated(StickerInfo),
    StickerDeleted(StickerInfo),
    StickerUpdated {
        before: StickerInfo,
        after: StickerInfo,
    },
    StageCreated(StageInfo),
    StageDeleted(StageInfo),
    StageUpdated {
        before: StageInfo,
        after: StageInfo,
    },
    ThreadCreated(ThreadInfo),
    ThreadArchived(ThreadInfo),
    ThreadUnarchived(ThreadInfo),
    ThreadDeleted {
        guild_id: GuildId,
        thread_id: ChannelId,
        parent_id: ChannelId,
    },
    /// A case was recorded in the guild, by any module (see [`crate::cases`]). The module that
    /// recorded it gets it too.
    CaseCreated(Case),
    Command(CommandInvocation),
    /// A click or a choice on a component of one of the module's guild messages.
    Component(ComponentInvocation),
    /// A DM click awaiting host validation against the saved send record. The dispatcher replaces
    /// its placeholder guild id before any module sees it.
    DirectMessageComponent(ComponentInvocation),
    /// A modal submitted in a DM, awaiting host validation against the saved route of the message it
    /// came from. The dispatcher replaces its placeholder guild id, then sends it on as a `Modal`.
    DirectMessageModal {
        message_id: MessageId,
        submission: ModalSubmission,
    },
    /// A modal of the module that the user sent.
    Modal(ModalSubmission),
    /// The user is typing in an option of a command of the module; answer with the choices.
    Autocomplete(AutocompleteInvocation),
    /// A context-menu command of the module was used on a user or a message.
    ContextCommand(ContextInvocation),
    /// A job the module scheduled is due (see [`crate::schedule`]). Only that module gets it.
    Scheduled(ScheduledJob),
    /// The configuration of the guild was reloaded and changed, or the guild came up at start-up.
    /// Every enabled module of the guild gets it; it needs no Discord intent.
    ConfigChanged {
        guild_id: GuildId,
    },
}

/// Payload-free discriminant of [`Event`], used for subscriptions and metrics labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    GuildAvailable,
    GuildRemoved,
    MemberJoined,
    MemberUpdated,
    MemberLeft,
    MemberDeparted,
    MessageCreated,
    MessageUpdated,
    MessageDeleted,
    MessagesBulkDeleted,
    ReactionAdded,
    ReactionRemoved,
    BanAdded,
    BanRemoved,
    ChannelCreated,
    ChannelUpdated,
    ChannelDeleted,
    RoleCreated,
    RoleUpdated,
    RoleDeleted,
    RolesChanged,
    ChannelChanged,
    RoleChanged,
    NicknameChanged,
    TimeoutChanged,
    VoiceStateChanged,
    EmojiCreated,
    EmojiDeleted,
    EmojiUpdated,
    StickerCreated,
    StickerDeleted,
    StickerUpdated,
    StageCreated,
    StageDeleted,
    StageUpdated,
    ThreadCreated,
    ThreadArchived,
    ThreadUnarchived,
    ThreadDeleted,
    CaseCreated,
    Command,
    Component,
    Modal,
    Autocomplete,
    ContextCommand,
    Scheduled,
    ConfigChanged,
}

impl EventKind {
    /// The Gateway intents Discord needs to send events of this kind (besides `GUILDS`, which the bot
    /// always asks for).
    #[must_use]
    pub fn required_intents(self) -> Intents {
        match self {
            Self::MemberJoined
            | Self::MemberUpdated
            | Self::MemberLeft
            | Self::MemberDeparted
            | Self::RolesChanged
            | Self::NicknameChanged
            | Self::TimeoutChanged => {
                Intents::GUILD_MEMBERS
            }
            Self::MessageCreated
            | Self::MessageUpdated
            | Self::MessageDeleted
            | Self::MessagesBulkDeleted => Intents::GUILD_MESSAGES,
            Self::ReactionAdded | Self::ReactionRemoved => Intents::GUILD_MESSAGE_REACTIONS,
            Self::BanAdded | Self::BanRemoved => Intents::GUILD_MODERATION,
            Self::VoiceStateChanged => Intents::GUILD_VOICE_STATES,
            Self::EmojiCreated
            | Self::EmojiDeleted
            | Self::EmojiUpdated
            | Self::StickerCreated
            | Self::StickerDeleted
            | Self::StickerUpdated => Intents::GUILD_EMOJIS_AND_STICKERS,
            Self::GuildAvailable
            | Self::GuildRemoved
            | Self::ChannelCreated
            | Self::ChannelUpdated
            | Self::ChannelDeleted
            | Self::RoleCreated
            | Self::RoleUpdated
            | Self::RoleDeleted
            | Self::ChannelChanged
            | Self::RoleChanged
            | Self::StageCreated
            | Self::StageDeleted
            | Self::StageUpdated
            // Threads and cases need no intent beyond `GUILDS`, which the bot always asks for.
            | Self::ThreadCreated
            | Self::ThreadArchived
            | Self::ThreadUnarchived
            | Self::ThreadDeleted
            | Self::CaseCreated
            | Self::Command
            | Self::Component
            | Self::Modal
            | Self::Autocomplete
            | Self::ContextCommand
            | Self::ConfigChanged
            | Self::Scheduled => Intents::empty(),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GuildAvailable => "guild_available",
            Self::GuildRemoved => "guild_removed",
            Self::MemberJoined => "member_joined",
            Self::MemberUpdated => "member_updated",
            Self::MemberLeft => "member_left",
            Self::MemberDeparted => "member_departed",
            Self::MessageCreated => "message_created",
            Self::MessageUpdated => "message_updated",
            Self::MessageDeleted => "message_deleted",
            Self::MessagesBulkDeleted => "messages_bulk_deleted",
            Self::ReactionAdded => "reaction_added",
            Self::ReactionRemoved => "reaction_removed",
            Self::BanAdded => "ban_added",
            Self::BanRemoved => "ban_removed",
            Self::ChannelCreated => "channel_created",
            Self::ChannelUpdated => "channel_updated",
            Self::ChannelDeleted => "channel_deleted",
            Self::RoleCreated => "role_created",
            Self::RoleUpdated => "role_updated",
            Self::RoleDeleted => "role_deleted",
            Self::RolesChanged => "roles_changed",
            Self::ChannelChanged => "channel_changed",
            Self::RoleChanged => "role_changed",
            Self::NicknameChanged => "nickname_changed",
            Self::TimeoutChanged => "timeout_changed",
            Self::VoiceStateChanged => "voice_state_changed",
            Self::EmojiCreated => "emoji_created",
            Self::EmojiDeleted => "emoji_deleted",
            Self::EmojiUpdated => "emoji_updated",
            Self::StickerCreated => "sticker_created",
            Self::StickerDeleted => "sticker_deleted",
            Self::StickerUpdated => "sticker_updated",
            Self::StageCreated => "stage_created",
            Self::StageDeleted => "stage_deleted",
            Self::StageUpdated => "stage_updated",
            Self::ThreadCreated => "thread_created",
            Self::ThreadArchived => "thread_archived",
            Self::ThreadUnarchived => "thread_unarchived",
            Self::ThreadDeleted => "thread_deleted",
            Self::CaseCreated => "case_created",
            Self::Command => "command",
            Self::Component => "component",
            Self::Modal => "modal",
            Self::Autocomplete => "autocomplete",
            Self::ContextCommand => "context_command",
            Self::Scheduled => "scheduled",
            Self::ConfigChanged => "config_changed",
        }
    }
}

impl Event {
    #[must_use]
    pub fn kind(&self) -> EventKind {
        match self {
            Self::GuildAvailable { .. } => EventKind::GuildAvailable,
            Self::GuildRemoved { .. } => EventKind::GuildRemoved,
            Self::MemberJoined(_) => EventKind::MemberJoined,
            Self::MemberUpdated(_) => EventKind::MemberUpdated,
            Self::MemberLeft { .. } => EventKind::MemberLeft,
            Self::MemberDeparted(_) => EventKind::MemberDeparted,
            Self::MessageCreated(_) => EventKind::MessageCreated,
            Self::MessageUpdated(_) => EventKind::MessageUpdated,
            Self::MessageDeleted { .. } => EventKind::MessageDeleted,
            Self::MessagesBulkDeleted { .. } => EventKind::MessagesBulkDeleted,
            Self::ReactionAdded(_) => EventKind::ReactionAdded,
            Self::ReactionRemoved(_) => EventKind::ReactionRemoved,
            Self::BanAdded { .. } => EventKind::BanAdded,
            Self::BanRemoved { .. } => EventKind::BanRemoved,
            Self::ChannelCreated(_) => EventKind::ChannelCreated,
            Self::ChannelUpdated(_) => EventKind::ChannelUpdated,
            Self::ChannelDeleted(_) => EventKind::ChannelDeleted,
            Self::RoleCreated(_) => EventKind::RoleCreated,
            Self::RoleUpdated(_) => EventKind::RoleUpdated,
            Self::ChannelChanged { .. } => EventKind::ChannelChanged,
            Self::RoleChanged { .. } => EventKind::RoleChanged,
            Self::NicknameChanged { .. } => EventKind::NicknameChanged,
            Self::TimeoutChanged { .. } => EventKind::TimeoutChanged,
            Self::VoiceStateChanged { .. } => EventKind::VoiceStateChanged,
            Self::EmojiCreated(_) => EventKind::EmojiCreated,
            Self::EmojiDeleted(_) => EventKind::EmojiDeleted,
            Self::EmojiUpdated { .. } => EventKind::EmojiUpdated,
            Self::StickerCreated(_) => EventKind::StickerCreated,
            Self::StickerDeleted(_) => EventKind::StickerDeleted,
            Self::StickerUpdated { .. } => EventKind::StickerUpdated,
            Self::StageCreated(_) => EventKind::StageCreated,
            Self::StageDeleted(_) => EventKind::StageDeleted,
            Self::StageUpdated { .. } => EventKind::StageUpdated,
            Self::RoleDeleted { .. } => EventKind::RoleDeleted,
            Self::RolesChanged(_) => EventKind::RolesChanged,
            Self::ThreadCreated(_) => EventKind::ThreadCreated,
            Self::ThreadArchived(_) => EventKind::ThreadArchived,
            Self::ThreadUnarchived(_) => EventKind::ThreadUnarchived,
            Self::ThreadDeleted { .. } => EventKind::ThreadDeleted,
            Self::CaseCreated(_) => EventKind::CaseCreated,
            Self::Command(_) => EventKind::Command,
            Self::Component(_) | Self::DirectMessageComponent(_) => EventKind::Component,
            Self::Modal(_) | Self::DirectMessageModal { .. } => EventKind::Modal,
            Self::Autocomplete(_) => EventKind::Autocomplete,
            Self::ContextCommand(_) => EventKind::ContextCommand,
            Self::Scheduled(_) => EventKind::Scheduled,
            Self::ConfigChanged { .. } => EventKind::ConfigChanged,
        }
    }

    /// The channel the event happened in, when it is about one.
    #[must_use]
    pub fn channel_id(&self) -> Option<ChannelId> {
        match self {
            Self::MessageCreated(message) | Self::MessageUpdated(message) => {
                Some(message.channel_id)
            }
            Self::MessageDeleted { channel_id, .. }
            | Self::MessagesBulkDeleted { channel_id, .. } => Some(*channel_id),
            Self::ReactionAdded(reaction) | Self::ReactionRemoved(reaction) => {
                Some(reaction.channel_id)
            }
            Self::ChannelCreated(channel)
            | Self::ChannelUpdated(channel)
            | Self::ChannelDeleted(channel) => Some(channel.id),
            Self::Command(invocation) => Some(invocation.channel_id),
            Self::Component(click) | Self::DirectMessageComponent(click) => Some(click.channel_id),
            Self::Modal(submission) | Self::DirectMessageModal { submission, .. } => {
                Some(submission.channel_id)
            }
            Self::Autocomplete(query) => Some(query.channel_id),
            Self::ContextCommand(invocation) => Some(invocation.channel_id),
            // A thread counts as part of its parent channel, the way a filter reads it.
            Self::ThreadCreated(thread)
            | Self::ThreadArchived(thread)
            | Self::ThreadUnarchived(thread) => Some(thread.parent_id.unwrap_or(thread.id)),
            Self::ThreadDeleted { parent_id, .. } => Some(*parent_id),
            _ => None,
        }
    }

    /// Whether the user the event is about (who wrote the message, joined, was banned, ran the
    /// command) is a bot.
    #[must_use]
    pub fn caused_by_bot(&self) -> bool {
        match self {
            Self::MessageCreated(message) | Self::MessageUpdated(message) => message.author.bot,
            Self::MemberJoined(member)
            | Self::MemberUpdated(member)
            | Self::MemberDeparted(member) => member.user.bot,
            Self::MemberLeft { user, .. }
            | Self::BanAdded { user, .. }
            | Self::BanRemoved { user, .. } => user.bot,
            Self::Command(invocation) => invocation.user.bot,
            Self::Component(click) | Self::DirectMessageComponent(click) => click.user.bot,
            Self::Modal(submission) | Self::DirectMessageModal { submission, .. } => {
                submission.user.bot
            }
            Self::Autocomplete(query) => query.user.bot,
            Self::ContextCommand(invocation) => invocation.user.bot,
            Self::RolesChanged(change) => change.user.bot,
            _ => false,
        }
    }

    /// The roles of the member the event is about, when the event carries them.
    #[must_use]
    pub fn member_roles(&self) -> &[RoleId] {
        match self {
            Self::MessageCreated(message) | Self::MessageUpdated(message) => &message.author_roles,
            Self::MemberJoined(member) | Self::MemberUpdated(member) => &member.roles,
            Self::Command(invocation) => &invocation.roles,
            Self::Component(click) | Self::DirectMessageComponent(click) => &click.roles,
            Self::Modal(submission) | Self::DirectMessageModal { submission, .. } => {
                &submission.roles
            }
            Self::Autocomplete(query) => &query.roles,
            Self::ContextCommand(invocation) => &invocation.roles,
            _ => &[],
        }
    }

    /// Events are scoped to a guild after the DM component router replaces its untrusted placeholder.
    #[must_use]
    pub fn guild_id(&self) -> GuildId {
        match self {
            Self::GuildAvailable { guild_id, .. }
            | Self::GuildRemoved { guild_id }
            | Self::ConfigChanged { guild_id }
            | Self::MemberLeft { guild_id, .. }
            | Self::MessageDeleted { guild_id, .. }
            | Self::MessagesBulkDeleted { guild_id, .. }
            | Self::BanAdded { guild_id, .. }
            | Self::BanRemoved { guild_id, .. }
            | Self::RoleDeleted { guild_id, .. }
            | Self::ThreadDeleted { guild_id, .. }
            | Self::RolesChanged(RolesChange { guild_id, .. })
            | Self::NicknameChanged { guild_id, .. }
            | Self::TimeoutChanged { guild_id, .. }
            | Self::VoiceStateChanged { guild_id, .. } => *guild_id,
            Self::ThreadCreated(thread)
            | Self::ThreadArchived(thread)
            | Self::ThreadUnarchived(thread) => thread.guild_id,
            Self::CaseCreated(case) => case.guild_id,
            Self::MemberJoined(info) | Self::MemberUpdated(info) | Self::MemberDeparted(info) => {
                info.guild_id
            }
            Self::MessageCreated(info) | Self::MessageUpdated(info) => info.guild_id,
            Self::ReactionAdded(info) | Self::ReactionRemoved(info) => info.guild_id,
            Self::ChannelCreated(info)
            | Self::ChannelUpdated(info)
            | Self::ChannelDeleted(info) => info.guild_id,
            Self::RoleCreated(info) | Self::RoleUpdated(info) => info.guild_id,
            Self::ChannelChanged { after, .. } => after.guild_id,
            Self::RoleChanged { after, .. } => after.guild_id,
            Self::EmojiCreated(info) | Self::EmojiDeleted(info) => info.guild_id,
            Self::EmojiUpdated { after, .. } => after.guild_id,
            Self::StickerCreated(info) | Self::StickerDeleted(info) => info.guild_id,
            Self::StickerUpdated { after, .. } => after.guild_id,
            Self::StageCreated(info) | Self::StageDeleted(info) => info.guild_id,
            Self::StageUpdated { after, .. } => after.guild_id,
            Self::Command(invocation) => invocation.guild_id,
            Self::Component(click) | Self::DirectMessageComponent(click) => click.guild_id,
            Self::Modal(submission) | Self::DirectMessageModal { submission, .. } => {
                submission.guild_id
            }
            Self::Autocomplete(query) => query.guild_id,
            Self::ContextCommand(invocation) => invocation.guild_id,
            Self::Scheduled(job) => job.guild_id,
        }
    }

    /// The token to answer the event with, if it is an interaction (a command, a click or a
    /// submitted modal). Discord wants an answer within three seconds.
    #[must_use]
    pub fn interaction_token(&self) -> Option<&InteractionToken> {
        match self {
            Self::Command(invocation) => Some(&invocation.token),
            Self::Component(click) | Self::DirectMessageComponent(click) => Some(&click.token),
            Self::Modal(submission) | Self::DirectMessageModal { submission, .. } => {
                Some(&submission.token)
            }
            Self::Autocomplete(query) => Some(&query.token),
            Self::ContextCommand(invocation) => Some(&invocation.token),
            _ => None,
        }
    }
}

pub type EventKinds = BTreeSet<EventKind>;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn user() -> UserInfo {
        UserInfo {
            id: Id::new(7),
            name: "u".into(),
            bot: false,
        }
    }

    #[test]
    fn kind_and_guild_id_follow_the_payload() {
        let event = Event::BanAdded {
            guild_id: Id::new(1),
            user: user(),
        };
        assert_eq!(event.kind(), EventKind::BanAdded);
        assert_eq!(event.guild_id(), Id::new(1));
    }

    #[test]
    fn event_round_trips_through_json() {
        let event = Event::MessageDeleted {
            guild_id: Id::new(1),
            channel_id: Id::new(2),
            message_id: Id::new(3),
        };
        let json = serde_json::to_string(&event).unwrap();
        assert!(json.contains("\"type\":\"message_deleted\""));
        assert_eq!(serde_json::from_str::<Event>(&json).unwrap(), event);
    }

    #[test]
    fn messages_serialised_before_the_richer_kit_still_parse() {
        let old = json!({
            "id": "1", "channel_id": "2", "guild_id": "3",
            "author": { "id": "4", "name": "u", "bot": false },
            "author_roles": [], "content": "hi", "mentioned_users": [],
            "mentions_everyone": false, "attachment_count": 2
        });
        let info: MessageInfo = serde_json::from_value(old).unwrap();
        assert!(info.attachments.is_empty());
        assert!(info.mentioned_roles.is_empty());
        assert_eq!(info.created_at, 0);
        assert_eq!(info.edited_at, None);
    }

    #[test]
    fn interaction_token_is_redacted_in_debug() {
        let token = InteractionToken::new("secret-token");
        assert!(!format!("{token:?}").contains("secret-token"));
        assert_eq!(token.expose(), "secret-token");
    }

    fn thread(parent: Option<u64>) -> ThreadInfo {
        ThreadInfo {
            id: Id::new(20),
            guild_id: Id::new(1),
            parent_id: parent.map(Id::new),
            name: "t".into(),
            owner_id: Some(Id::new(7)),
            archived: false,
            locked: false,
            created_at: Some(0),
        }
    }

    #[test]
    fn a_thread_event_is_about_its_parent_channel() {
        assert_eq!(
            Event::ThreadCreated(thread(Some(2))).channel_id(),
            Some(Id::new(2))
        );
        assert_eq!(
            Event::ThreadArchived(thread(None)).channel_id(),
            Some(Id::new(20))
        );
        let deleted = Event::ThreadDeleted {
            guild_id: Id::new(1),
            thread_id: Id::new(20),
            parent_id: Id::new(2),
        };
        assert_eq!(deleted.channel_id(), Some(Id::new(2)));
        assert_eq!(deleted.guild_id(), Id::new(1));
    }

    #[test]
    fn a_role_change_says_who_and_which_roles() {
        let change = Event::RolesChanged(RolesChange {
            guild_id: Id::new(1),
            user: user(),
            added: vec![Id::new(5)],
            removed: vec![],
        });
        assert_eq!(change.kind(), EventKind::RolesChanged);
        assert_eq!(change.guild_id(), Id::new(1));
        assert!(!change.caused_by_bot());
        assert!(change.member_roles().is_empty());
        assert_eq!(
            EventKind::RolesChanged.required_intents(),
            Intents::GUILD_MEMBERS
        );
    }

    #[test]
    fn a_case_belongs_to_its_guild_and_to_no_channel() {
        let case = Case {
            number: 1,
            guild_id: Id::new(1),
            module: crate::module::ModuleId::new("m").unwrap(),
            kind: crate::cases::CaseKind::new("warn").unwrap(),
            target: Id::new(7),
            moderator: Id::new(8),
            reason: None,
            created_at: 0,
            expires_at: None,
            revoked: None,
            source: crate::cases::CaseSource::Command,
            hidden: false,
        };
        let event = Event::CaseCreated(case);
        assert_eq!(event.kind(), EventKind::CaseCreated);
        assert_eq!(event.guild_id(), Id::new(1));
        assert_eq!(event.channel_id(), None);
        assert_eq!(EventKind::CaseCreated.required_intents(), Intents::empty());
    }

    #[test]
    fn a_config_change_belongs_to_its_guild_and_needs_no_intent() {
        let event = Event::ConfigChanged {
            guild_id: GuildId::new(7),
        };
        assert_eq!(event.kind(), EventKind::ConfigChanged);
        assert_eq!(event.guild_id(), GuildId::new(7));
        assert_eq!(event.channel_id(), None);
        assert!(event.kind().required_intents().is_empty());
        assert_eq!(EventKind::ConfigChanged.as_str(), "config_changed");
    }

    #[test]
    fn a_text_command_token_names_its_message_and_nothing_else_does() {
        let token = InteractionToken::for_text_command(Id::new(3), Id::new(44));
        assert_eq!(
            token.text_command_message(),
            Some((Id::new(3), Id::new(44)))
        );
        for forged in [
            "message:0:44",
            "message:3",
            "message:x:4",
            "message:3:4:5",
            "tok",
        ] {
            assert_eq!(
                InteractionToken::new(forged).text_command_message(),
                None,
                "{forged}"
            );
        }
    }

    #[test]
    fn every_kind_is_named_on_the_wire_as_as_str_says() {
        for kind in [
            EventKind::RolesChanged,
            EventKind::ThreadCreated,
            EventKind::ThreadArchived,
            EventKind::ThreadUnarchived,
            EventKind::ThreadDeleted,
            EventKind::CaseCreated,
        ] {
            assert_eq!(
                serde_json::to_string(&kind).unwrap(),
                format!("\"{}\"", kind.as_str())
            );
        }
    }
}
