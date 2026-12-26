//! Turns gateway payloads into the stable [`Event`] model.
//!
//! Direct messages are dropped except component clicks, which remain unscoped until the host
//! matches them to a saved send record.

use closure_core::action::Emoji;
use closure_core::event::{
    AttachmentInfo, AutocompleteInvocation, ChannelId, ChannelInfo, CommandInvocation,
    CommandOption, CommandOptionValue, ComponentInvocation, ContextInvocation, ContextTarget,
    EmojiInfo, Event, GuildId, InteractionToken, MemberInfo, Mentionable, MessageInfo,
    ModalSubmission, ModalValue, ModalValueField, OverwriteInfo, OverwriteTarget, ReactionInfo,
    RoleId, RoleInfo, RolesChange, StageInfo, StickerInfo, ThreadInfo, UserInfo,
};
use closure_core::locale::Locale;
use serde_json::Value;
use std::collections::BTreeSet;
use twilight_cache_inmemory::model::{CachedEmoji, CachedSticker};
use twilight_gateway::Event as Gateway;
use twilight_model::application::command::CommandType;
use twilight_model::application::interaction::InteractionDataResolved;
use twilight_model::application::interaction::application_command::{
    CommandDataOption, CommandOptionValue as TwilightValue,
};
use twilight_model::application::interaction::{Interaction, InteractionData, InteractionType};
use twilight_model::channel::message::sticker::Sticker;
use twilight_model::channel::message::{EmojiReactionType, Message, MessageType};
use twilight_model::channel::permission_overwrite::{PermissionOverwrite, PermissionOverwriteType};
use twilight_model::channel::{Attachment, Channel, ChannelType, StageInstance};
use twilight_model::gateway::payload::incoming::{
    GuildCreate, GuildEmojisUpdate, GuildStickersUpdate, MemberUpdate, ThreadCreate, ThreadDelete,
};
use twilight_model::guild::{Member, Role};
use twilight_model::id::Id;
use twilight_model::id::marker::GenericMarker;
use twilight_model::user::User;
use twilight_model::util::Timestamp;
use twilight_model::voice::VoiceState;

fn user(user: &User) -> UserInfo {
    UserInfo {
        id: user.id,
        name: user.name.clone(),
        bot: user.bot,
    }
}

pub(crate) fn seconds(timestamp: Timestamp) -> i64 {
    timestamp.as_secs()
}

fn member(guild_id: GuildId, member: &Member) -> MemberInfo {
    MemberInfo {
        guild_id,
        user: user(&member.user),
        roles: member.roles.clone(),
        nick: member.nick.clone(),
        joined_at: member.joined_at.map(seconds),
        timed_out_until: member.communication_disabled_until.map(seconds),
    }
}

/// The text of the embeds of a message, one part to a line, at most `MAX_EMBEDS_TEXT` characters.
fn embeds_text(embeds: &[twilight_model::channel::message::Embed]) -> String {
    const MAX_EMBEDS_TEXT: usize = 6000;
    let mut parts: Vec<&str> = Vec::new();
    for embed in embeds {
        parts.extend(embed.author.as_ref().map(|author| author.name.as_str()));
        parts.extend(embed.title.as_deref());
        parts.extend(embed.description.as_deref());
        for field in &embed.fields {
            parts.push(&field.name);
            parts.push(&field.value);
        }
        parts.extend(embed.footer.as_ref().map(|footer| footer.text.as_str()));
    }
    parts.join("\n").chars().take(MAX_EMBEDS_TEXT).collect()
}

fn attachment(attachment: &Attachment) -> AttachmentInfo {
    AttachmentInfo {
        id: attachment.id.get(),
        filename: attachment.filename.clone(),
        size: attachment.size,
        content_type: attachment.content_type.clone(),
        url: attachment.url.clone(),
    }
}

fn message(message: &Message) -> Option<MessageInfo> {
    message_in(message, None)
}

/// The message as the bot sees it; a message resolved for a context-menu command has no `guild_id`, so it is in the interaction's guild (`fallback`).
fn message_in(message: &Message, fallback: Option<GuildId>) -> Option<MessageInfo> {
    Some(MessageInfo {
        removed_attachments: Vec::new(),
        previous_content: None,
        id: message.id,
        channel_id: message.channel_id,
        guild_id: message.guild_id.or(fallback)?,
        author: user(&message.author),
        author_roles: message
            .member
            .as_ref()
            .map(|member| member.roles.clone())
            .unwrap_or_default(),
        content: message.content.clone(),
        mentioned_users: message.mentions.iter().map(|mention| mention.id).collect(),
        mentioned_roles: message.mention_roles.clone(),
        mentions_everyone: message.mention_everyone,
        attachments: message.attachments.iter().map(attachment).collect(),
        embed_count: u32::try_from(message.embeds.len()).unwrap_or(u32::MAX),
        embeds_text: embeds_text(&message.embeds),
        sticker_count: u32::try_from(message.sticker_items.len()).unwrap_or(u32::MAX),
        // Only a reply answers its reference; pins and crossposts point at a message too.
        reply_to: match (message.kind, &message.reference) {
            (MessageType::Reply, Some(reference)) => reference.message_id,
            _ => None,
        },
        from_webhook: message.webhook_id.is_some(),
        created_at: seconds(message.timestamp),
        edited_at: message.edited_timestamp.map(seconds),
    })
}

pub(crate) fn channel(channel: &Channel) -> Option<ChannelInfo> {
    Some(ChannelInfo {
        id: channel.id,
        guild_id: channel.guild_id?,
        name: channel.name.clone(),
        parent_id: channel.parent_id,
        topic: channel.topic.clone(),
        nsfw: channel.nsfw.unwrap_or(false),
        overwrites: channel
            .permission_overwrites
            .iter()
            .flatten()
            .filter_map(overwrite_info)
            .collect(),
    })
}

fn overwrite_info(permission: &PermissionOverwrite) -> Option<OverwriteInfo> {
    let target = match permission.kind {
        PermissionOverwriteType::Role => OverwriteTarget::Role(permission.id.cast()),
        PermissionOverwriteType::Member => OverwriteTarget::Member(permission.id.cast()),
        _ => return None,
    };
    Some(OverwriteInfo {
        target,
        allow: permission.allow,
        deny: permission.deny,
    })
}

pub(crate) fn role(guild_id: GuildId, role: &Role) -> RoleInfo {
    RoleInfo {
        id: role.id,
        guild_id,
        name: role.name.clone(),
        position: role.position,
        permissions: role.permissions,
        color: role.colors.primary_color,
        hoist: role.hoist,
        mentionable: role.mentionable,
    }
}

fn emoji(emoji: &EmojiReactionType) -> Emoji {
    match emoji {
        EmojiReactionType::Custom { id, name, .. } => Emoji::Custom {
            id: *id,
            name: name.clone(),
        },
        EmojiReactionType::Unicode { name } => Emoji::Unicode {
            value: name.clone(),
        },
    }
}

/// A mentionable is a member or a role; Discord tells which one in the resolved data.
fn mentionable(resolved: &InteractionDataResolved, id: Id<GenericMarker>) -> Option<Mentionable> {
    let role: closure_core::event::RoleId = id.cast();
    if resolved.roles.contains_key(&role) {
        return Some(Mentionable::Role(role));
    }
    let user: closure_core::event::UserId = id.cast();
    (resolved.users.contains_key(&user) || resolved.members.contains_key(&user))
        .then_some(Mentionable::User(user))
}

/// `None` for a value the module model does not have (autocomplete state), or one Discord did not resolve, which is dropped rather than guessed at.
fn option_value(
    value: &TwilightValue,
    resolved: Option<&InteractionDataResolved>,
) -> Option<CommandOptionValue> {
    Some(match value {
        TwilightValue::String(text) => CommandOptionValue::String(text.clone()),
        TwilightValue::Integer(number) => CommandOptionValue::Integer(*number),
        TwilightValue::Number(number) => CommandOptionValue::Number(*number),
        TwilightValue::Boolean(flag) => CommandOptionValue::Boolean(*flag),
        TwilightValue::User(id) => CommandOptionValue::User(*id),
        TwilightValue::Channel(id) => CommandOptionValue::Channel(*id),
        TwilightValue::Role(id) => CommandOptionValue::Role(*id),
        TwilightValue::Attachment(id) => {
            CommandOptionValue::Attachment(attachment(resolved?.attachments.get(id)?))
        }
        TwilightValue::Mentionable(id) => {
            CommandOptionValue::Mentionable(mentionable(resolved?, *id)?)
        }
        _ => return None,
    })
}

fn options(
    options: &[CommandDataOption],
    resolved: Option<&InteractionDataResolved>,
) -> Vec<CommandOption> {
    options
        .iter()
        .filter_map(|option| {
            Some(CommandOption {
                name: option.name.clone(),
                value: option_value(&option.value, resolved)?,
            })
        })
        .collect()
}

/// Splits `/command sub opt:...` into the subcommand name and its options; `group sub` stays one name, so the two levels cannot blur.
fn split_subcommand(
    raw: &[CommandDataOption],
    resolved: Option<&InteractionDataResolved>,
) -> Option<(Option<String>, Vec<CommandOption>)> {
    match raw {
        [
            CommandDataOption {
                name,
                value: TwilightValue::SubCommand(inner),
            },
        ] => Some((Some(name.clone()), options(inner, resolved))),
        [
            CommandDataOption {
                name: group,
                value: TwilightValue::SubCommandGroup(inner),
            },
        ] => match inner.as_slice() {
            [
                CommandDataOption {
                    name,
                    value: TwilightValue::SubCommand(inner),
                },
            ] => Some((Some(format!("{group} {name}")), options(inner, resolved))),
            _ => None,
        },
        other => Some((None, options(other, resolved))),
    }
}

/// What every interaction of a guild member says about who sent it and where.
struct Origin {
    interaction_id: closure_core::event::InteractionId,
    application_id: closure_core::event::ApplicationId,
    token: InteractionToken,
    guild_id: GuildId,
    channel_id: closure_core::event::ChannelId,
    user: UserInfo,
    roles: Vec<closure_core::event::RoleId>,
    invoker_permissions: twilight_model::guild::Permissions,
    locale: Option<Locale>,
}

fn origin(interaction: &Interaction) -> Option<Origin> {
    Some(Origin {
        interaction_id: interaction.id,
        application_id: interaction.application_id,
        token: InteractionToken::new(interaction.token.clone()),
        guild_id: interaction.guild_id?,
        channel_id: interaction.channel.as_ref()?.id,
        user: user(interaction.author()?),
        roles: interaction
            .member
            .as_ref()
            .map(|member| member.roles.clone())
            .unwrap_or_default(),
        invoker_permissions: interaction
            .member
            .as_ref()
            .and_then(|member| member.permissions)
            .unwrap_or_else(twilight_model::guild::Permissions::empty),
        locale: interaction
            .locale
            .as_deref()
            .and_then(Locale::from_discord_tag),
    })
}

fn interaction_event(interaction: &Interaction) -> Option<Event> {
    interaction_event_with_modal_components(interaction, None)
}

/// A DM has no guild id, and its channel is a private one.
fn is_direct_message(interaction: &Interaction) -> bool {
    interaction.guild_id.is_none()
        && interaction
            .channel
            .as_ref()
            .is_some_and(|channel| channel.kind == ChannelType::Private)
}

fn interaction_event_with_modal_components(
    interaction: &Interaction,
    raw_modal_components: Option<&Value>,
) -> Option<Event> {
    match interaction.kind {
        InteractionType::ApplicationCommand => match &interaction.data {
            Some(InteractionData::ApplicationCommand(data))
                if data.kind != CommandType::ChatInput =>
            {
                context(interaction).map(Event::ContextCommand)
            }
            _ => command(interaction).map(Event::Command),
        },
        InteractionType::ApplicationCommandAutocomplete => {
            autocomplete(interaction).map(Event::Autocomplete)
        }
        InteractionType::MessageComponent => component(interaction),
        InteractionType::ModalSubmit if is_direct_message(interaction) => {
            direct_modal(interaction, raw_modal_components).map(|(message_id, submission)| {
                Event::DirectMessageModal {
                    message_id,
                    submission,
                }
            })
        }
        InteractionType::ModalSubmit => modal(interaction, raw_modal_components).map(Event::Modal),
        _ => None,
    }
}

/// The origin of a DM interaction. The guild is a placeholder: the dispatcher replaces it with the
/// guild of the saved route.
fn direct_origin(interaction: &Interaction) -> Option<Origin> {
    Some(Origin {
        interaction_id: interaction.id,
        application_id: interaction.application_id,
        token: InteractionToken::new(interaction.token.clone()),
        guild_id: Id::new(1),
        channel_id: interaction.channel.as_ref()?.id,
        user: user(interaction.author()?),
        roles: Vec::new(),
        invoker_permissions: twilight_model::guild::Permissions::empty(),
        locale: interaction
            .locale
            .as_deref()
            .and_then(Locale::from_discord_tag),
    })
}

fn component(interaction: &Interaction) -> Option<Event> {
    let Some(InteractionData::MessageComponent(data)) = &interaction.data else {
        return None;
    };
    let channel = interaction.channel.as_ref()?;
    let message_id = interaction.message.as_ref()?.id;
    if channel.kind == ChannelType::Private {
        return Some(Event::DirectMessageComponent(ComponentInvocation {
            interaction_id: interaction.id,
            application_id: interaction.application_id,
            token: InteractionToken::new(interaction.token.clone()),
            // The dispatcher replaces this nonzero placeholder before module dispatch.
            guild_id: Id::new(1),
            channel_id: channel.id,
            message_id,
            user: user(interaction.author()?),
            roles: Vec::new(),
            invoker_permissions: twilight_model::guild::Permissions::empty(),
            locale: interaction
                .locale
                .as_deref()
                .and_then(Locale::from_discord_tag),
            custom_id: data.custom_id.clone(),
            values: data.values.clone(),
        }));
    }
    let origin = origin(interaction)?;
    Some(Event::Component(ComponentInvocation {
        interaction_id: origin.interaction_id,
        application_id: origin.application_id,
        token: origin.token,
        guild_id: origin.guild_id,
        channel_id: origin.channel_id,
        message_id,
        user: origin.user,
        roles: origin.roles,
        invoker_permissions: origin.invoker_permissions,
        locale: origin.locale,
        custom_id: data.custom_id.clone(),
        values: data.values.clone(),
    }))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModalPlacement {
    TopLevel,
    LabelChild,
    LegacyRowChild,
}

struct ModalAnswers {
    fields: Vec<(String, String)>,
    values: Vec<ModalValueField>,
    custom_ids: BTreeSet<String>,
}

fn check_modal_string(value: &str, minimum: usize, maximum: usize) -> Result<(), &'static str> {
    let length = value.chars().count();
    if !(minimum..=maximum).contains(&length) {
        return Err("a modal field has an invalid length");
    }
    Ok(())
}

fn modal_custom_id(component: &Value, answers: &mut ModalAnswers) -> Result<String, &'static str> {
    let custom_id = component
        .get("custom_id")
        .and_then(Value::as_str)
        .ok_or("a modal input has no custom_id")?;
    check_modal_string(custom_id, 1, 100)?;
    if !answers.custom_ids.insert(custom_id.to_owned()) {
        return Err("modal input custom_ids are duplicated");
    }
    Ok(custom_id.to_owned())
}

fn modal_values(components: &Value) -> Result<ModalAnswers, &'static str> {
    let components = components
        .as_array()
        .ok_or("modal components are not an array")?;
    if components.is_empty() || components.len() > 5 {
        return Err("a modal must contain 1-5 top-level components");
    }
    let mut answers = ModalAnswers {
        fields: Vec::new(),
        values: Vec::new(),
        custom_ids: BTreeSet::new(),
    };
    for component in components {
        modal_component(component, ModalPlacement::TopLevel, &mut answers)?;
    }
    if answers.values.is_empty() {
        return Err("a modal submission has no supported input values");
    }
    Ok(answers)
}

#[allow(clippy::too_many_lines)]
fn modal_component(
    component: &Value,
    placement: ModalPlacement,
    answers: &mut ModalAnswers,
) -> Result<(), &'static str> {
    let kind = component
        .get("type")
        .and_then(Value::as_u64)
        .ok_or("a modal component has no numeric type")?;
    match kind {
        1 if placement == ModalPlacement::TopLevel => {
            let children = component
                .get("components")
                .and_then(Value::as_array)
                .ok_or("a modal action row has no components")?;
            if children.len() != 1 || children[0].get("type").and_then(Value::as_u64) != Some(4) {
                return Err("a legacy modal row must contain one text input");
            }
            modal_component(&children[0], ModalPlacement::LegacyRowChild, answers)
        }
        18 if placement == ModalPlacement::TopLevel => {
            // Discord does not send a Label's text back, so it is checked only when present.
            if let Some(label) = component.get("label") {
                let label = label.as_str().ok_or("a modal Label label is not text")?;
                check_modal_string(label, 1, 45)?;
            }
            if let Some(description) = component.get("description") {
                check_modal_string(
                    description
                        .as_str()
                        .ok_or("a modal Label description is not text")?,
                    0,
                    100,
                )?;
            }
            let child = component
                .get("component")
                .ok_or("a modal Label has no input")?;
            modal_component(child, ModalPlacement::LabelChild, answers)
        }
        10 if placement == ModalPlacement::TopLevel => {
            let content = component
                .get("content")
                .and_then(Value::as_str)
                .ok_or("a modal TextDisplay has no content")?;
            check_modal_string(content, 1, 4000)
        }
        4 if matches!(
            placement,
            ModalPlacement::LabelChild | ModalPlacement::LegacyRowChild
        ) =>
        {
            let custom_id = modal_custom_id(component, answers)?;
            let value = component
                .get("value")
                .and_then(Value::as_str)
                .ok_or("a text input answer is not text")?;
            check_modal_string(value, 0, 4000)?;
            if answers.values.len() == 5 {
                return Err("a modal has more than five input values");
            }
            answers.fields.push((custom_id.clone(), value.to_owned()));
            answers.values.push(ModalValueField {
                custom_id,
                value: ModalValue::Text(value.to_owned()),
            });
            Ok(())
        }
        kind @ (3 | 5 | 6 | 7 | 8) if placement == ModalPlacement::LabelChild => {
            let custom_id = modal_custom_id(component, answers)?;
            let selected = component
                .get("values")
                .and_then(Value::as_array)
                .ok_or("a select answer has no values array")?;
            if selected.len() > 25 {
                return Err("a select answer has more than 25 values");
            }
            let values = selected
                .iter()
                .map(|value| {
                    let value = value
                        .as_str()
                        .ok_or("a select answer contains a non-string value")?;
                    check_modal_string(value, 1, if kind == 3 { 100 } else { 20 })?;
                    if kind != 3 && !value.bytes().all(|byte| byte.is_ascii_digit()) {
                        return Err("an entity select answer is not a snowflake");
                    }
                    Ok(value.to_owned())
                })
                .collect::<Result<Vec<_>, _>>()?;
            if values.iter().collect::<BTreeSet<_>>().len() != values.len() {
                return Err("a select answer contains duplicate values");
            }
            if answers.values.len() == 5 {
                return Err("a modal has more than five input values");
            }
            let value = match kind {
                3 => ModalValue::StringSelect(values),
                5 => ModalValue::UserSelect(values),
                6 => ModalValue::RoleSelect(values),
                7 => ModalValue::MentionableSelect(values),
                _ => ModalValue::ChannelSelect(values),
            };
            answers.values.push(ModalValueField { custom_id, value });
            Ok(())
        }
        21 if placement == ModalPlacement::LabelChild => {
            let custom_id = modal_custom_id(component, answers)?;
            let value = component
                .get("value")
                .ok_or("a radio group answer has no value")?;
            let value = if value.is_null() {
                None
            } else {
                let value = value
                    .as_str()
                    .ok_or("a radio group answer is neither text nor null")?;
                check_modal_string(value, 1, 100)?;
                Some(value.to_owned())
            };
            if answers.values.len() == 5 {
                return Err("a modal has more than five input values");
            }
            answers.values.push(ModalValueField {
                custom_id,
                value: ModalValue::RadioGroup(value),
            });
            Ok(())
        }
        22 if placement == ModalPlacement::LabelChild => {
            let custom_id = modal_custom_id(component, answers)?;
            let values = component
                .get("values")
                .and_then(Value::as_array)
                .ok_or("a checkbox group answer has no values array")?;
            if values.len() > 10 {
                return Err("a checkbox group answer has more than ten values");
            }
            let values = values
                .iter()
                .map(|value| {
                    let value = value
                        .as_str()
                        .ok_or("a checkbox group answer contains a non-string value")?;
                    check_modal_string(value, 1, 100)?;
                    Ok(value.to_owned())
                })
                .collect::<Result<Vec<_>, &'static str>>()?;
            if values.iter().collect::<BTreeSet<_>>().len() != values.len() {
                return Err("a checkbox group answer contains duplicate values");
            }
            if answers.values.len() == 5 {
                return Err("a modal has more than five input values");
            }
            answers.values.push(ModalValueField {
                custom_id,
                value: ModalValue::CheckboxGroup(values),
            });
            Ok(())
        }
        _ => Err("a modal submission contains an unsupported component or nesting"),
    }
}

fn modal(interaction: &Interaction, raw_components: Option<&Value>) -> Option<ModalSubmission> {
    let origin = origin(interaction)?;
    modal_from(interaction, raw_components, origin)
}

/// A modal from a DM is only accepted with the message it was opened from: the dispatcher checks
/// that message's saved route before the module sees the submission.
fn direct_modal(
    interaction: &Interaction,
    raw_components: Option<&Value>,
) -> Option<(closure_core::event::MessageId, ModalSubmission)> {
    let message_id = interaction.message.as_ref()?.id;
    let origin = direct_origin(interaction)?;
    Some((message_id, modal_from(interaction, raw_components, origin)?))
}

fn modal_from(
    interaction: &Interaction,
    raw_components: Option<&Value>,
    origin: Origin,
) -> Option<ModalSubmission> {
    let Some(InteractionData::ModalSubmit(data)) = &interaction.data else {
        return None;
    };
    let components = match raw_components {
        Some(components) => components.clone(),
        None => serde_json::to_value(&data.components).ok()?,
    };
    let answers = match modal_values(&components) {
        Ok(answers) => answers,
        Err(reason) => {
            tracing::warn!(reason, "discarding malformed modal submission");
            return None;
        }
    };
    Some(ModalSubmission {
        interaction_id: origin.interaction_id,
        application_id: origin.application_id,
        token: origin.token,
        guild_id: origin.guild_id,
        channel_id: origin.channel_id,
        user: origin.user,
        roles: origin.roles,
        invoker_permissions: origin.invoker_permissions,
        locale: origin.locale,
        custom_id: data.custom_id.clone(),
        fields: answers.fields,
        values: answers.values,
    })
}

/// The option being typed in and the text so far, also when it is inside a subcommand.
fn focused_of(raw: &[CommandDataOption]) -> Option<(String, String)> {
    raw.iter().find_map(|option| match &option.value {
        TwilightValue::Focused(text, _) => Some((option.name.clone(), text.clone())),
        TwilightValue::SubCommand(inner) | TwilightValue::SubCommandGroup(inner) => {
            focused_of(inner)
        }
        _ => None,
    })
}

fn autocomplete(interaction: &Interaction) -> Option<AutocompleteInvocation> {
    let Some(InteractionData::ApplicationCommand(data)) = &interaction.data else {
        return None;
    };
    let (subcommand, options) = split_subcommand(&data.options, data.resolved.as_ref())?;
    let (focused_option, focused) = focused_of(&data.options)?;
    let origin = origin(interaction)?;
    Some(AutocompleteInvocation {
        interaction_id: origin.interaction_id,
        application_id: origin.application_id,
        token: origin.token,
        guild_id: origin.guild_id,
        channel_id: origin.channel_id,
        user: origin.user,
        roles: origin.roles,
        invoker_permissions: origin.invoker_permissions,
        locale: origin.locale,
        command: data.name.clone(),
        subcommand,
        focused_option,
        focused,
        options,
    })
}

/// A context-menu command: the user or message it was used on is in the resolved data; a target Discord did not resolve is dropped.
fn context(interaction: &Interaction) -> Option<ContextInvocation> {
    let Some(InteractionData::ApplicationCommand(data)) = &interaction.data else {
        return None;
    };
    let target_id = data.target_id?;
    let resolved = data.resolved.as_ref()?;
    let origin = origin(interaction)?;
    let target = match data.kind {
        CommandType::User => {
            let user_id: closure_core::event::UserId = target_id.cast();
            ContextTarget::User(user(resolved.users.get(&user_id)?))
        }
        CommandType::Message => {
            let message_id: closure_core::event::MessageId = target_id.cast();
            ContextTarget::Message(message_in(
                resolved.messages.get(&message_id)?,
                Some(origin.guild_id),
            )?)
        }
        _ => return None,
    };
    Some(ContextInvocation {
        interaction_id: origin.interaction_id,
        application_id: origin.application_id,
        token: origin.token,
        guild_id: origin.guild_id,
        channel_id: origin.channel_id,
        user: origin.user,
        roles: origin.roles,
        invoker_permissions: origin.invoker_permissions,
        locale: origin.locale,
        command: data.name.clone(),
        target,
    })
}

fn command(interaction: &Interaction) -> Option<CommandInvocation> {
    if interaction.kind != InteractionType::ApplicationCommand {
        return None;
    }
    let Some(InteractionData::ApplicationCommand(data)) = &interaction.data else {
        return None;
    };
    let (subcommand, options) = split_subcommand(&data.options, data.resolved.as_ref())?;
    let origin = origin(interaction)?;
    Some(CommandInvocation {
        interaction_id: origin.interaction_id,
        application_id: origin.application_id,
        token: origin.token,
        guild_id: origin.guild_id,
        channel_id: origin.channel_id,
        user: origin.user,
        roles: origin.roles,
        invoker_permissions: origin.invoker_permissions,
        locale: origin.locale,
        command: data.name.clone(),
        subcommand,
        options,
    })
}

/// The module-facing event for a gateway event, if it is one modules care about.
pub(crate) fn event(gateway: &Gateway) -> Option<Event> {
    Some(match gateway {
        Gateway::GuildCreate(created) => match &**created {
            GuildCreate::Available(guild) => Event::GuildAvailable {
                guild_id: guild.id,
                name: guild.name.clone(),
                preferred_locale: Locale::from_discord_tag(&guild.preferred_locale),
            },
            GuildCreate::Unavailable(_) => return None,
        },
        // `unavailable` means a Discord outage, not that the bot was removed.
        Gateway::GuildDelete(deleted) if deleted.unavailable != Some(true) => Event::GuildRemoved {
            guild_id: deleted.id,
        },
        Gateway::MemberAdd(added) => Event::MemberJoined(member(added.guild_id, &added.member)),
        Gateway::MemberUpdate(updated) => Event::MemberUpdated(MemberInfo {
            guild_id: updated.guild_id,
            user: user(&updated.user),
            roles: updated.roles.clone(),
            nick: updated.nick.clone(),
            joined_at: updated.joined_at.map(seconds),
            timed_out_until: updated.communication_disabled_until.map(seconds),
        }),
        Gateway::MemberRemove(removed) => Event::MemberLeft {
            guild_id: removed.guild_id,
            user: user(&removed.user),
        },
        Gateway::MessageCreate(created) => Event::MessageCreated(message(&created.message)?),
        Gateway::MessageUpdate(updated) => Event::MessageUpdated(message(&updated.0)?),
        Gateway::MessageDelete(deleted) => Event::MessageDeleted {
            guild_id: deleted.guild_id?,
            channel_id: deleted.channel_id,
            message_id: deleted.id,
        },
        Gateway::MessageDeleteBulk(deleted) => Event::MessagesBulkDeleted {
            guild_id: deleted.guild_id?,
            channel_id: deleted.channel_id,
            message_ids: deleted.ids.clone(),
        },
        Gateway::ReactionAdd(added) => Event::ReactionAdded(reaction(&added.0)?),
        Gateway::ReactionRemove(removed) => Event::ReactionRemoved(reaction(&removed.0)?),
        Gateway::BanAdd(ban) => Event::BanAdded {
            guild_id: ban.guild_id,
            user: user(&ban.user),
        },
        Gateway::BanRemove(ban) => Event::BanRemoved {
            guild_id: ban.guild_id,
            user: user(&ban.user),
        },
        Gateway::ChannelCreate(created) => Event::ChannelCreated(channel(&created.0)?),
        Gateway::ChannelUpdate(updated) => Event::ChannelUpdated(channel(&updated.0)?),
        Gateway::ChannelDelete(deleted) => Event::ChannelDeleted(channel(&deleted.0)?),
        Gateway::RoleCreate(created) => Event::RoleCreated(role(created.guild_id, &created.role)),
        Gateway::RoleUpdate(updated) => Event::RoleUpdated(role(updated.guild_id, &updated.role)),
        Gateway::StageInstanceCreate(created) => Event::StageCreated(stage_info(&created.0)),
        Gateway::StageInstanceDelete(deleted) => Event::StageDeleted(stage_info(&deleted.0)),
        Gateway::RoleDelete(deleted) => Event::RoleDeleted {
            guild_id: deleted.guild_id,
            role_id: deleted.role_id,
        },
        Gateway::InteractionCreate(interaction) => interaction_event(&interaction.0)?,
        _ => return None,
    })
}

/// What the cache held about the entity an event changes, read before the cache applied the event; without it, events comparing old and new state are not sent.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Before {
    /// The roles of the member, when the member was cached.
    pub(crate) roles: Option<Vec<RoleId>>,
    /// Whether the thread was archived, when the thread was cached.
    pub(crate) archived: Option<bool>,
    /// The nickname and the timeout of the member, when the member was cached.
    pub(crate) member: Option<(Option<String>, Option<i64>)>,
    /// The channel, when it was cached.
    pub(crate) channel: Option<ChannelInfo>,
    /// The role, when it was cached.
    pub(crate) role: Option<RoleInfo>,
    /// The channel the member was in, `None` when the member was in none.
    pub(crate) voice_channel: Option<ChannelId>,
    /// The emojis of the guild, when the guild was cached.
    pub(crate) emojis: Option<Vec<EmojiInfo>>,
    /// The stickers of the guild, when the guild was cached.
    pub(crate) stickers: Option<Vec<StickerInfo>>,
    /// The stage instance, when it was cached.
    pub(crate) stage: Option<StageInfo>,
}

#[cfg(test)]
pub(crate) fn events(gateway: &Gateway, before: &Before) -> Vec<Event> {
    events_with_modal_components(gateway, before, None)
}

pub(crate) fn events_with_modal_components(
    gateway: &Gateway,
    before: &Before,
    raw_modal_components: Option<&Value>,
) -> Vec<Event> {
    let converted = match (gateway, raw_modal_components) {
        (Gateway::InteractionCreate(interaction), Some(components)) => {
            interaction_event_with_modal_components(&interaction.0, Some(components))
        }
        _ => event(gateway),
    };
    converted
        .into_iter()
        .chain(state_change(gateway, before))
        .collect()
}

fn state_change(gateway: &Gateway, before: &Before) -> Vec<Event> {
    match gateway {
        Gateway::MemberUpdate(updated) => member_changes(updated, before),
        Gateway::MemberRemove(removed) => before
            .roles
            .clone()
            .map(|roles| {
                let (nick, timed_out_until) = before.member.clone().unwrap_or_default();
                Event::MemberDeparted(MemberInfo {
                    guild_id: removed.guild_id,
                    user: user(&removed.user),
                    roles,
                    nick,
                    joined_at: None,
                    timed_out_until,
                })
            })
            .into_iter()
            .collect(),
        Gateway::ChannelUpdate(updated) => before
            .channel
            .clone()
            .and_then(|previous| {
                channel(&updated.0).map(|after| Event::ChannelChanged {
                    before: previous,
                    after,
                })
            })
            .into_iter()
            .collect(),
        Gateway::RoleUpdate(updated) => before
            .role
            .clone()
            .map(|previous| Event::RoleChanged {
                before: previous,
                after: role(updated.guild_id, &updated.role),
            })
            .into_iter()
            .collect(),
        Gateway::StageInstanceUpdate(updated) => before
            .stage
            .clone()
            .map(|previous| Event::StageUpdated {
                before: previous,
                after: stage_info(&updated.0),
            })
            .into_iter()
            .collect(),
        Gateway::VoiceStateUpdate(update) => voice_change(&update.0, before).into_iter().collect(),
        Gateway::GuildEmojisUpdate(update) => emoji_changes(update, before.emojis.as_deref()),
        Gateway::GuildStickersUpdate(update) => sticker_changes(update, before.stickers.as_deref()),
        Gateway::ThreadCreate(created) => thread_created(created).into_iter().collect(),
        Gateway::ThreadUpdate(updated) => archive_change(&updated.0, before.archived)
            .into_iter()
            .collect(),
        Gateway::ThreadDelete(deleted) => vec![thread_deleted(deleted)],
        _ => Vec::new(),
    }
}

/// A member's roles, nickname and timeout, against what the bot knew about the member before.
fn member_changes(updated: &MemberUpdate, before: &Before) -> Vec<Event> {
    let mut changes: Vec<Event> = roles_changed(updated, before.roles.as_deref())
        .into_iter()
        .collect();
    if let Some((nick, timed_out_until)) = &before.member {
        let who = user(&updated.user);
        if *nick != updated.nick {
            changes.push(Event::NicknameChanged {
                guild_id: updated.guild_id,
                user: who.clone(),
                before: nick.clone(),
                after: updated.nick.clone(),
            });
        }
        let timed_out_after = updated.communication_disabled_until.map(seconds);
        if *timed_out_until != timed_out_after {
            changes.push(Event::TimeoutChanged {
                guild_id: updated.guild_id,
                user: who,
                before: *timed_out_until,
                after: timed_out_after,
            });
        }
    }
    changes
}

/// A member joined, left or moved voice channel, judged against the channel the bot knew the member to be in before.
fn voice_change(state: &VoiceState, before: &Before) -> Option<Event> {
    let guild_id = state.guild_id?;
    if before.voice_channel == state.channel_id {
        return None;
    }
    let who = user(&state.member.as_ref()?.user);
    Some(Event::VoiceStateChanged {
        guild_id,
        user: who,
        before: before.voice_channel,
        after: state.channel_id,
    })
}

/// The emojis that a guild update adds, removes and changes, against the emojis the bot knew.
fn emoji_changes(update: &GuildEmojisUpdate, before: Option<&[EmojiInfo]>) -> Vec<Event> {
    let Some(before) = before else {
        return Vec::new();
    };
    let after: Vec<EmojiInfo> = update
        .emojis
        .iter()
        .map(|emoji| emoji_info(update.guild_id, emoji))
        .collect();
    let diff = diff_by_id(before, &after, |emoji| emoji.id.get());
    diff.deleted
        .into_iter()
        .map(Event::EmojiDeleted)
        .chain(diff.created.into_iter().map(Event::EmojiCreated))
        .chain(
            diff.updated
                .into_iter()
                .map(|(before, after)| Event::EmojiUpdated { before, after }),
        )
        .collect()
}

/// The stickers that a guild update adds, removes and changes, against the stickers the bot knew.
fn sticker_changes(update: &GuildStickersUpdate, before: Option<&[StickerInfo]>) -> Vec<Event> {
    let Some(before) = before else {
        return Vec::new();
    };
    let after: Vec<StickerInfo> = update
        .stickers
        .iter()
        .map(|sticker| sticker_info(update.guild_id, sticker))
        .collect();
    let diff = diff_by_id(before, &after, |sticker| sticker.id.get());
    diff.deleted
        .into_iter()
        .map(Event::StickerDeleted)
        .chain(diff.created.into_iter().map(Event::StickerCreated))
        .chain(
            diff.updated
                .into_iter()
                .map(|(before, after)| Event::StickerUpdated { before, after }),
        )
        .collect()
}

/// What changed between two lists of the same things, by their ids.
struct Diff<T> {
    created: Vec<T>,
    deleted: Vec<T>,
    updated: Vec<(T, T)>,
}

fn diff_by_id<T: Clone + PartialEq>(before: &[T], after: &[T], id: impl Fn(&T) -> u64) -> Diff<T> {
    let created = after
        .iter()
        .filter(|new| !before.iter().any(|old| id(old) == id(new)))
        .cloned()
        .collect();
    let mut deleted = Vec::new();
    let mut updated = Vec::new();
    for old in before {
        match after.iter().find(|new| id(new) == id(old)) {
            None => deleted.push(old.clone()),
            Some(new) if new != old => updated.push((old.clone(), new.clone())),
            Some(_) => {}
        }
    }
    Diff {
        created,
        deleted,
        updated,
    }
}

/// An emoji of a guild, as the module sees it.
pub(crate) fn emoji_info(guild_id: GuildId, emoji: &twilight_model::guild::Emoji) -> EmojiInfo {
    EmojiInfo {
        id: emoji.id,
        guild_id,
        name: emoji.name.clone(),
        animated: emoji.animated,
        available: emoji.available,
    }
}

/// An emoji of a guild as the cache held it.
pub(crate) fn cached_emoji_info(guild_id: GuildId, emoji: &CachedEmoji) -> EmojiInfo {
    EmojiInfo {
        id: emoji.id(),
        guild_id,
        name: emoji.name().to_owned(),
        animated: emoji.animated(),
        available: emoji.available(),
    }
}

/// A sticker of a guild, as the module sees it.
pub(crate) fn sticker_info(guild_id: GuildId, sticker: &Sticker) -> StickerInfo {
    StickerInfo {
        id: sticker.id,
        guild_id,
        name: sticker.name.clone(),
        description: sticker.description.clone().unwrap_or_default(),
        available: sticker.available,
    }
}

/// A sticker of a guild as the cache held it.
pub(crate) fn cached_sticker_info(guild_id: GuildId, sticker: &CachedSticker) -> StickerInfo {
    StickerInfo {
        id: sticker.id(),
        guild_id,
        name: sticker.name().to_owned(),
        description: sticker.description().to_owned(),
        available: sticker.available(),
    }
}

/// A stage instance, as the module sees it.
pub(crate) fn stage_info(stage: &StageInstance) -> StageInfo {
    StageInfo {
        id: stage.id,
        guild_id: stage.guild_id,
        channel_id: stage.channel_id,
        topic: stage.topic.clone(),
    }
}

fn roles_changed(updated: &MemberUpdate, previous: Option<&[RoleId]>) -> Option<Event> {
    let previous = previous?;
    let added: Vec<RoleId> = updated
        .roles
        .iter()
        .filter(|role| !previous.contains(role))
        .copied()
        .collect();
    let removed: Vec<RoleId> = previous
        .iter()
        .filter(|role| !updated.roles.contains(role))
        .copied()
        .collect();
    if added.is_empty() && removed.is_empty() {
        return None;
    }
    Some(Event::RolesChanged(RolesChange {
        guild_id: updated.guild_id,
        user: user(&updated.user),
        added,
        removed,
    }))
}

fn thread(channel: &Channel) -> Option<ThreadInfo> {
    let metadata = channel.thread_metadata.as_ref();
    Some(ThreadInfo {
        id: channel.id,
        guild_id: channel.guild_id?,
        parent_id: channel.parent_id,
        name: channel.name.clone().unwrap_or_default(),
        owner_id: channel.owner_id,
        archived: metadata.is_some_and(|metadata| metadata.archived),
        locked: metadata.is_some_and(|metadata| metadata.locked),
        created_at: metadata
            .and_then(|metadata| metadata.create_timestamp)
            .map(seconds),
    })
}

/// Discord marks a thread that was just made; threads learned at start-up or when the bot is added come without the mark.
fn thread_created(created: &ThreadCreate) -> Option<Event> {
    if created.0.newly_created != Some(true) {
        return None;
    }
    Some(Event::ThreadCreated(thread(&created.0)?))
}

fn archive_change(channel: &Channel, previous: Option<bool>) -> Option<Event> {
    let previous = previous?;
    let archived = channel.thread_metadata.as_ref()?.archived;
    if previous == archived {
        return None;
    }
    let info = thread(channel)?;
    Some(if archived {
        Event::ThreadArchived(info)
    } else {
        Event::ThreadUnarchived(info)
    })
}

fn thread_deleted(deleted: &ThreadDelete) -> Event {
    Event::ThreadDeleted {
        guild_id: deleted.guild_id,
        thread_id: deleted.id,
        parent_id: deleted.parent_id,
    }
}

fn reaction(reaction: &twilight_model::gateway::GatewayReaction) -> Option<ReactionInfo> {
    Some(ReactionInfo {
        guild_id: reaction.guild_id?,
        channel_id: reaction.channel_id,
        message_id: reaction.message_id,
        user_id: reaction.user_id,
        emoji: emoji(&reaction.emoji),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_emoji_list_change_is_announced_by_what_it_added_removed_and_changed() {
        let emoji = |id: u64, name: &str| EmojiInfo {
            id: Id::new(id),
            guild_id: Id::new(1),
            name: name.into(),
            animated: false,
            available: true,
        };
        let before = vec![emoji(1, "a"), emoji(2, "b")];
        let after = vec![emoji(2, "renamed"), emoji(3, "c")];

        let diff = diff_by_id(&before, &after, |emoji| emoji.id.get());

        assert_eq!(diff.deleted, vec![emoji(1, "a")]);
        assert_eq!(diff.created, vec![emoji(3, "c")]);
        assert_eq!(diff.updated, vec![(emoji(2, "b"), emoji(2, "renamed"))]);
    }

    #[test]
    fn a_voice_join_is_announced_against_the_channel_known_before() {
        let state: VoiceState = serde_json::from_value(serde_json::json!({
            "channel_id": "3",
            "guild_id": "1",
            "user_id": "40",
            "member": { "user": user_json("40", false), "roles": [], "joined_at": "2026-10-24T00:00:00.000000+00:00", "deaf": false, "mute": false, "flags": 0 },
            "session_id": "session",
            "deaf": false,
            "mute": false,
            "self_deaf": false,
            "self_mute": false,
            "self_video": false,
            "suppress": false,
            "request_to_speak_timestamp": null
        }))
        .unwrap();

        let event = voice_change(&state, &Before::default());

        assert!(
            matches!(
                event,
                Some(Event::VoiceStateChanged {
                    before: None,
                    after: Some(_),
                    ..
                })
            ),
            "{event:?}"
        );
    }

    #[test]
    fn a_voice_update_without_member_is_not_dispatched() {
        let state: VoiceState = serde_json::from_value(serde_json::json!({
            "channel_id": "3", "guild_id": "1", "user_id": "40",
            "session_id": "session", "deaf": false, "mute": false,
            "self_deaf": false, "self_mute": false, "self_video": false,
            "suppress": false, "request_to_speak_timestamp": null
        }))
        .unwrap();

        assert!(voice_change(&state, &Before::default()).is_none());
    }

    use serde_json::{Value, json};
    use twilight_model::gateway::payload::incoming::{
        BanAdd, GuildDelete, InteractionCreate, MemberUpdate, MessageCreate, MessageDelete,
        MessageUpdate, ThreadCreate, ThreadDelete, ThreadUpdate,
    };

    use super::*;

    fn user_json(id: &str, bot: bool) -> Value {
        json!({ "id": id, "username": "alice", "discriminator": "0", "avatar": null, "bot": bot })
    }

    fn message_json(guild: Option<&str>) -> Value {
        let mut message = json!({
            "id": "100", "channel_id": "3", "content": "hello", "author": user_json("7", false),
            "attachments": [{ "id": "1", "filename": "a.png", "size": 1, "url": "u", "proxy_url": "p" }],
            "embeds": [], "mention_everyone": true, "mention_roles": [],
            "mentions": [{ "id": "8", "username": "bob", "discriminator": "0", "avatar": null, "public_flags": 0 }],
            "pinned": false, "timestamp": "2026-10-24T00:00:00.000000+00:00",
            "edited_timestamp": null, "tts": false, "type": 0,
            "member": { "roles": ["5", "6"], "joined_at": "2026-10-24T00:00:00.000000+00:00",
                        "deaf": false, "mute": false, "flags": 0 }
        });
        if let Some(guild) = guild {
            message["guild_id"] = json!(guild);
        }
        message
    }

    fn gateway_message(guild: Option<&str>) -> Gateway {
        let message: Message = serde_json::from_value(message_json(guild)).unwrap();
        Gateway::MessageCreate(Box::new(MessageCreate {
            channel_type: None,
            message,
        }))
    }

    #[test]
    fn guild_messages_become_message_events() {
        let Some(Event::MessageCreated(info)) = event(&gateway_message(Some("1"))) else {
            panic!("expected a message event");
        };
        assert_eq!(info.id.get(), 100);
        assert_eq!(info.guild_id.get(), 1);
        assert_eq!(info.channel_id.get(), 3);
        assert_eq!(info.author.id.get(), 7);
        assert_eq!(
            info.author_roles
                .iter()
                .map(|r| r.get())
                .collect::<Vec<_>>(),
            [5, 6]
        );
        assert_eq!(
            info.mentioned_users
                .iter()
                .map(|u| u.get())
                .collect::<Vec<_>>(),
            [8]
        );
        assert!(info.mentions_everyone);
        assert_eq!(info.attachments.len(), 1);
        assert_eq!(info.content, "hello");
        assert!(!info.from_webhook);
        assert_eq!(info.created_at, 1_792_800_000);
        assert_eq!(info.edited_at, None);
    }

    /// Converts a message payload, as the gateway hands it over.
    fn converted(json: Value) -> MessageInfo {
        let payload: Message = serde_json::from_value(json).unwrap();
        message(&payload).unwrap()
    }

    #[test]
    fn attachments_keep_their_size_and_content_type_when_discord_has_one() {
        let mut json = message_json(Some("1"));
        json["attachments"] = json!([
            { "id": "1", "filename": "a.png", "size": 1, "url": "u", "proxy_url": "p", "content_type": "image/png" },
            { "id": "2", "filename": "b.bin", "size": 2048, "url": "u", "proxy_url": "p" }
        ]);
        let info = converted(json);
        assert_eq!(
            info.attachments,
            [
                AttachmentInfo {
                    id: 1,
                    filename: "a.png".into(),
                    size: 1,
                    content_type: Some("image/png".into()),
                    url: "u".into(),
                },
                AttachmentInfo {
                    id: 2,
                    filename: "b.bin".into(),
                    size: 2048,
                    content_type: None,
                    url: "u".into(),
                },
            ]
        );
    }

    #[test]
    fn embeds_stickers_and_mentioned_roles_are_counted_or_listed() {
        let mut json = message_json(Some("1"));
        json["embeds"] =
            json!([{ "type": "rich", "title": "t" }, { "type": "rich", "description": "d" }]);
        json["sticker_items"] = json!([{ "id": "5", "format_type": 1, "name": "s" }]);
        json["mention_roles"] = json!(["12", "13"]);
        let info = converted(json);
        assert_eq!(info.embed_count, 2);
        assert_eq!(info.sticker_count, 1);
        assert_eq!(
            info.mentioned_roles
                .iter()
                .map(|r| r.get())
                .collect::<Vec<_>>(),
            [12, 13]
        );
    }

    #[test]
    fn a_reply_names_the_message_it_answers() {
        let mut json = message_json(Some("1"));
        json["type"] = json!(19);
        json["message_reference"] =
            json!({ "message_id": "55", "channel_id": "3", "guild_id": "1" });
        assert_eq!(
            converted(json).reply_to,
            Some(twilight_model::id::Id::new(55))
        );
    }

    #[test]
    fn a_message_that_only_points_at_another_one_is_not_a_reply() {
        // A pinned-message notice refers to the pinned message without replying to it.
        let mut json = message_json(Some("1"));
        json["type"] = json!(6);
        json["message_reference"] =
            json!({ "message_id": "55", "channel_id": "3", "guild_id": "1" });
        assert_eq!(converted(json).reply_to, None);
    }

    #[test]
    fn a_webhook_message_is_marked_and_has_no_member_roles() {
        let mut json = message_json(Some("1"));
        json.as_object_mut().unwrap().remove("member");
        json["webhook_id"] = json!("77");
        let info = converted(json);
        assert!(info.from_webhook);
        assert!(info.author_roles.is_empty());
    }

    #[test]
    fn an_update_leaves_empty_what_the_payload_did_not_carry() {
        // An update carries its text, empty included; without member data there are no roles.
        let mut json = message_json(Some("1"));
        json["content"] = json!("");
        json["attachments"] = json!([]);
        json["edited_timestamp"] = json!("2026-10-24T01:00:00.000000+00:00");
        json.as_object_mut().unwrap().remove("member");
        let update: MessageUpdate = serde_json::from_value(json).unwrap();
        let Some(Event::MessageUpdated(info)) = event(&Gateway::MessageUpdate(Box::new(update)))
        else {
            panic!("expected a message update event");
        };
        assert_eq!(info.content, "");
        assert!(info.author_roles.is_empty());
        assert!(info.attachments.is_empty());
        assert_eq!(info.created_at, 1_792_800_000);
        assert_eq!(info.edited_at, Some(1_792_803_600));
    }

    #[test]
    fn an_update_missing_required_fields_does_not_parse_at_all() {
        // Twilight reads an update as a whole message, so a partial one (an embed-only update) never reaches the converter; this pins that assumption.
        let partial = json!({ "id": "100", "channel_id": "3", "guild_id": "1", "embeds": [] });
        assert!(serde_json::from_value::<MessageUpdate>(partial).is_err());
    }

    fn member_update(roles: &[&str]) -> Gateway {
        let update: MemberUpdate = serde_json::from_value(json!({
            "guild_id": "1", "roles": roles, "pending": false, "user": user_json("7", false),
            "joined_at": "2026-10-24T00:00:00.000000+00:00"
        }))
        .unwrap();
        Gateway::MemberUpdate(Box::new(update))
    }

    fn before_roles(roles: &[u64]) -> Before {
        Before {
            roles: Some(roles.iter().map(|id| Id::new(*id)).collect()),
            ..Before::default()
        }
    }

    fn roles_of(events: &[Event]) -> Option<(Vec<u64>, Vec<u64>)> {
        events.iter().find_map(|event| match event {
            Event::RolesChanged(change) => Some((
                change.added.iter().map(|id| id.get()).collect(),
                change.removed.iter().map(|id| id.get()).collect(),
            )),
            _ => None,
        })
    }

    #[test]
    fn a_role_change_is_the_difference_to_the_cached_roles() {
        let events = events(&member_update(&["6", "8"]), &before_roles(&[5, 7]));
        assert!(matches!(events.first(), Some(Event::MemberUpdated(_))));
        assert_eq!(roles_of(&events), Some((vec![6, 8], vec![5, 7])));
        let Some(Event::RolesChanged(change)) = events.get(1) else {
            panic!("expected a role change after the member update");
        };
        assert_eq!(change.guild_id, Id::new(1));
        assert_eq!(change.user.id, Id::new(7));
    }

    #[test]
    fn a_member_who_leaves_is_told_with_what_the_bot_knew_of_them() {
        let removed =
            Gateway::MemberRemove(twilight_model::gateway::payload::incoming::MemberRemove {
                guild_id: Id::new(1),
                user: serde_json::from_value(serde_json::json!({
                    "id": "7", "username": "member", "discriminator": "0", "avatar": null
                }))
                .unwrap(),
            });
        let known = events_with_modal_components(&removed, &before_roles(&[10]), None);
        assert!(matches!(&known[0], Event::MemberLeft { user, .. } if user.id.get() == 7));
        assert!(
            matches!(&known[1], Event::MemberDeparted(member) if member.roles == [Id::new(10)])
        );
        let unknown = events_with_modal_components(&removed, &Before::default(), None);
        assert_eq!(unknown.len(), 1);
    }

    #[test]
    fn no_role_change_is_said_without_the_roles_the_bot_knew_before() {
        let events = events(&member_update(&["6"]), &Before::default());
        assert!(matches!(events.as_slice(), [Event::MemberUpdated(_)]));
    }

    #[test]
    fn an_update_that_keeps_the_roles_says_nothing_about_them() {
        let events = events(&member_update(&["5"]), &before_roles(&[5]));
        assert!(matches!(events.as_slice(), [Event::MemberUpdated(_)]));
    }

    fn nickname_update(nick: Option<&str>) -> Gateway {
        let update: MemberUpdate = serde_json::from_value(json!({
            "guild_id": "1", "roles": [], "pending": false, "user": user_json("7", false),
            "joined_at": "2026-10-24T00:00:00.000000+00:00", "nick": nick
        }))
        .unwrap();
        Gateway::MemberUpdate(Box::new(update))
    }

    fn nickname_changes(events: &[Event]) -> Vec<(Option<String>, Option<String>)> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::NicknameChanged { before, after, .. } => {
                    Some((before.clone(), after.clone()))
                }
                _ => None,
            })
            .collect()
    }

    fn before_nickname(nick: &str) -> Before {
        Before {
            member: Some((Some(nick.to_owned()), None)),
            ..Before::default()
        }
    }

    #[test]
    fn a_nickname_change_is_the_difference_to_the_cached_nickname() {
        let events = events(&nickname_update(Some("new")), &before_nickname("old"));
        assert_eq!(
            nickname_changes(&events),
            vec![(Some("old".to_owned()), Some("new".to_owned()))]
        );
    }

    #[test]
    fn a_nickname_removed_is_a_change_to_none() {
        let events = events(&nickname_update(None), &before_nickname("old"));
        assert_eq!(
            nickname_changes(&events),
            vec![(Some("old".to_owned()), None)]
        );
    }

    #[test]
    fn an_update_that_keeps_the_nickname_says_nothing_about_it() {
        let events = events(&nickname_update(Some("same")), &before_nickname("same"));
        assert!(nickname_changes(&events).is_empty());
    }

    #[test]
    fn no_nickname_change_is_said_without_the_member_the_bot_knew_before() {
        let events = events(&nickname_update(Some("new")), &Before::default());
        assert!(nickname_changes(&events).is_empty());
    }

    fn thread_json(id: &str, archived: bool, newly_created: Option<bool>) -> Value {
        json!({
            "id": id, "type": 11, "guild_id": "1", "name": "t", "parent_id": "2", "owner_id": "7",
            "thread_metadata": {
                "archived": archived, "auto_archive_duration": 1440, "locked": false,
                "archive_timestamp": "2026-10-24T00:00:00.000000+00:00",
                "create_timestamp": "2026-10-24T00:00:00.000000+00:00"
            },
            "newly_created": newly_created
        })
    }

    fn thread_created(newly_created: Option<bool>) -> Gateway {
        let channel: Channel =
            serde_json::from_value(thread_json("20", false, newly_created)).unwrap();
        Gateway::ThreadCreate(Box::new(ThreadCreate(channel)))
    }

    fn thread_updated(archived: bool) -> Gateway {
        let channel: Channel = serde_json::from_value(thread_json("20", archived, None)).unwrap();
        Gateway::ThreadUpdate(Box::new(ThreadUpdate(channel)))
    }

    fn before_archived(archived: Option<bool>) -> Before {
        Before {
            archived,
            ..Before::default()
        }
    }

    #[test]
    fn a_thread_made_now_is_announced_and_one_the_bot_learns_of_is_not() {
        let announced = events(&thread_created(Some(true)), &Before::default());
        let [Event::ThreadCreated(thread)] = announced.as_slice() else {
            panic!("expected one thread creation, got {announced:?}");
        };
        assert_eq!(thread.id, Id::new(20));
        assert_eq!(thread.parent_id, Some(Id::new(2)));
        assert_eq!(thread.owner_id, Some(Id::new(7)));
        assert!(!thread.archived && thread.created_at.is_some());

        assert!(events(&thread_created(None), &Before::default()).is_empty());
        assert!(events(&thread_created(Some(false)), &Before::default()).is_empty());
    }

    #[test]
    fn a_thread_archived_or_unarchived_compares_with_the_cached_state() {
        let archived = events(&thread_updated(true), &before_archived(Some(false)));
        assert!(matches!(archived.as_slice(), [Event::ThreadArchived(t)] if t.archived));

        let unarchived = events(&thread_updated(false), &before_archived(Some(true)));
        assert!(matches!(unarchived.as_slice(), [Event::ThreadUnarchived(t)] if !t.archived));

        assert!(events(&thread_updated(true), &before_archived(Some(true))).is_empty());
        assert!(events(&thread_updated(false), &before_archived(Some(false))).is_empty());
        // Not cached before: whether it was archived is unknown, so no event.
        assert!(events(&thread_updated(true), &Before::default()).is_empty());
        assert!(events(&thread_updated(false), &Before::default()).is_empty());
    }

    #[test]
    fn a_deleted_thread_names_its_guild_and_parent() {
        let deleted: ThreadDelete = serde_json::from_value(json!({
            "guild_id": "1", "id": "20", "type": 11, "parent_id": "2"
        }))
        .unwrap();
        let events = events(&Gateway::ThreadDelete(deleted), &Before::default());
        assert!(matches!(
            events.as_slice(),
            [Event::ThreadDeleted { guild_id, thread_id, parent_id }]
                if *guild_id == Id::new(1) && *thread_id == Id::new(20) && *parent_id == Id::new(2)
        ));
    }

    #[test]
    fn a_thread_outside_any_guild_is_dropped() {
        let mut channel: Channel =
            serde_json::from_value(thread_json("20", false, Some(true))).unwrap();
        channel.guild_id = None;
        let gateway = Gateway::ThreadCreate(Box::new(ThreadCreate(channel)));
        assert!(events(&gateway, &Before::default()).is_empty());
    }

    #[test]
    fn direct_messages_are_dropped() {
        assert_eq!(event(&gateway_message(None)), None);
    }

    #[test]
    fn a_guild_outage_is_not_a_removal() {
        let outage = Gateway::GuildDelete(GuildDelete {
            id: twilight_model::id::Id::new(1),
            unavailable: Some(true),
        });
        assert_eq!(event(&outage), None);

        let removed = Gateway::GuildDelete(GuildDelete {
            id: twilight_model::id::Id::new(1),
            unavailable: None,
        });
        assert!(matches!(event(&removed), Some(Event::GuildRemoved { .. })));
    }

    #[test]
    fn bans_and_deletions_carry_their_guild() {
        let ban: BanAdd =
            serde_json::from_value(json!({ "guild_id": "1", "user": user_json("9", false) }))
                .unwrap();
        assert!(matches!(
            event(&Gateway::BanAdd(ban)),
            Some(Event::BanAdded { user, .. }) if user.id.get() == 9
        ));

        let in_dm = MessageDelete {
            channel_id: twilight_model::id::Id::new(3),
            guild_id: None,
            id: twilight_model::id::Id::new(100),
        };
        assert_eq!(event(&Gateway::MessageDelete(in_dm)), None);
    }

    fn command_json(options: &Value) -> Value {
        json!({
            "app_permissions": "0", "application_id": "60", "attachment_size_limit": 10_485_760,
            "channel": { "id": "3", "type": 0 },
            "data": { "id": "70", "name": "warn", "type": 1, "options": options },
            "guild_id": "1", "id": "50", "locale": "ja-JP", "guild_locale": "en-US",
            "member": { "permissions": "8", "roles": [], "joined_at": "2026-10-24T00:00:00.000000+00:00",
                        "deaf": false, "mute": false, "flags": 0, "user": user_json("7", false) },
            "token": "tok", "type": 2, "version": 1, "entitlements": [],
            "authorizing_integration_owners": {}
        })
    }

    fn gateway_command(options: &Value) -> Gateway {
        let interaction: Interaction = serde_json::from_value(command_json(options)).unwrap();
        Gateway::InteractionCreate(Box::new(InteractionCreate(interaction)))
    }

    #[test]
    fn commands_carry_the_invokers_language_permissions_and_options() {
        let gateway = gateway_command(&json!([
            { "name": "user", "type": 6, "value": "9" },
            { "name": "reason", "type": 3, "value": "spam" },
            { "name": "count", "type": 4, "value": 3 }
        ]));
        let Some(Event::Command(invocation)) = event(&gateway) else {
            panic!("expected a command event");
        };
        assert_eq!(invocation.command, "warn");
        assert_eq!(invocation.subcommand, None);
        assert_eq!(invocation.locale, Some(Locale::Ja));
        assert_eq!(invocation.user.id.get(), 7);
        assert_eq!(
            invocation.invoker_permissions,
            twilight_model::guild::Permissions::ADMINISTRATOR
        );
        assert_eq!(invocation.token.expose(), "tok");
        assert_eq!(
            invocation.option("reason"),
            Some(&CommandOptionValue::String("spam".into()))
        );
        assert_eq!(
            invocation.option("count"),
            Some(&CommandOptionValue::Integer(3))
        );
        assert!(
            matches!(invocation.option("user"), Some(CommandOptionValue::User(id)) if id.get() == 9)
        );
    }

    #[test]
    fn attachment_and_mentionable_options_take_what_discord_resolved_for_them() {
        let mut json = command_json(&json!([
            { "name": "file", "type": 11, "value": "55" },
            { "name": "who", "type": 9, "value": "9" },
            { "name": "pick", "type": 9, "value": "10" },
            { "name": "gone", "type": 11, "value": "56" }
        ]));
        json["data"]["resolved"] = json!({
            "attachments": { "55": {
                "id": "55", "filename": "a.png", "size": 12, "content_type": "image/png",
                "url": "https://cdn.example/a.png", "proxy_url": "https://proxy.example/a.png"
            } },
            "users": { "9": user_json("9", false) },
            "roles": { "10": {
                "id": "10", "name": "mods", "color": 0, "colors": { "primary_color": 0 },
                "hoist": false, "managed": false, "mentionable": true, "position": 1,
                "permissions": "0", "flags": 0
            } }
        });
        let interaction: Interaction = serde_json::from_value(json).unwrap();
        let gateway = Gateway::InteractionCreate(Box::new(InteractionCreate(interaction)));
        let Some(Event::Command(invocation)) = event(&gateway) else {
            panic!("expected a command event");
        };
        assert_eq!(
            invocation.option("file"),
            Some(&CommandOptionValue::Attachment(AttachmentInfo {
                id: 55,
                filename: "a.png".into(),
                size: 12,
                content_type: Some("image/png".into()),
                url: "https://cdn.example/a.png".into(),
            }))
        );
        assert_eq!(
            invocation.option("who"),
            Some(&CommandOptionValue::Mentionable(Mentionable::User(
                twilight_model::id::Id::new(9)
            )))
        );
        assert_eq!(
            invocation.option("pick"),
            Some(&CommandOptionValue::Mentionable(Mentionable::Role(
                twilight_model::id::Id::new(10)
            )))
        );
        // An attachment Discord did not resolve is not guessed at.
        assert_eq!(invocation.option("gone"), None);
    }

    #[test]
    fn an_autocomplete_request_names_the_focused_option_and_keeps_the_others() {
        let mut json = command_json(&json!([
            { "name": "user", "type": 6, "value": "9" },
            { "name": "reason", "type": 3, "value": "sp", "focused": true }
        ]));
        json["type"] = json!(4);
        let interaction: Interaction = serde_json::from_value(json).unwrap();
        let gateway = Gateway::InteractionCreate(Box::new(InteractionCreate(interaction)));
        let Some(Event::Autocomplete(query)) = event(&gateway) else {
            panic!("expected an autocomplete event");
        };
        assert_eq!(query.command, "warn");
        assert_eq!(query.subcommand, None);
        assert_eq!(query.focused_option, "reason");
        assert_eq!(query.focused, "sp");
        assert_eq!(query.token.expose(), "tok");
        assert_eq!(
            query.options.len(),
            1,
            "the focused option is not among them"
        );
        assert_eq!(
            query.option("user"),
            Some(&CommandOptionValue::User(twilight_model::id::Id::new(9)))
        );
    }

    fn context_gateway(kind: u64, target: &str, resolved: Value) -> Gateway {
        let mut json = command_json(&json!([]));
        json["data"]["type"] = json!(kind);
        json["data"]["name"] = json!("report");
        json["data"]["target_id"] = json!(target);
        json["data"]["resolved"] = resolved;
        let interaction: Interaction = serde_json::from_value(json).unwrap();
        Gateway::InteractionCreate(Box::new(InteractionCreate(interaction)))
    }

    #[test]
    fn a_context_command_on_a_user_carries_the_user_it_was_used_on() {
        let gateway = context_gateway(2, "9", json!({ "users": { "9": user_json("9", false) } }));
        let Some(Event::ContextCommand(invocation)) = event(&gateway) else {
            panic!("expected a context command event");
        };
        assert_eq!(invocation.command, "report");
        assert_eq!(
            invocation.target,
            ContextTarget::User(UserInfo {
                id: twilight_model::id::Id::new(9),
                name: "alice".into(),
                bot: false,
            })
        );
    }

    #[test]
    fn a_context_command_on_a_message_carries_the_message_it_was_used_on() {
        let mut message = message_json(Some("1"));
        message["id"] = json!("80");
        let gateway = context_gateway(3, "80", json!({ "messages": { "80": message } }));
        let Some(Event::ContextCommand(invocation)) = event(&gateway) else {
            panic!("expected a context command event");
        };
        let ContextTarget::Message(target) = invocation.target else {
            panic!("expected a message target");
        };
        assert_eq!(target.id.get(), 80);
        assert_eq!(target.content, "hello");
    }

    #[test]
    fn a_message_resolved_without_its_own_guild_is_in_the_guild_of_the_interaction() {
        // The shape Discord documents: the resolved message has no `guild_id`, the interaction does.
        let mut message = message_json(None);
        message["id"] = json!("80");
        message.as_object_mut().unwrap().remove("guild_id");
        let gateway = context_gateway(3, "80", json!({ "messages": { "80": message } }));
        let Some(Event::ContextCommand(invocation)) = event(&gateway) else {
            panic!("the command is dropped");
        };
        let ContextTarget::Message(target) = invocation.target else {
            panic!("expected a message target");
        };
        assert_eq!(target.guild_id.get(), 1);
    }

    #[test]
    fn a_context_command_whose_target_discord_did_not_resolve_is_dropped() {
        let gateway = context_gateway(2, "9", json!({}));
        assert_eq!(event(&gateway), None);
    }

    fn user_interaction(kind: u8, data: &Value, extra: &Value) -> Gateway {
        let mut json = json!({
            "app_permissions": "0", "application_id": "60", "attachment_size_limit": 10_485_760,
            "channel": { "id": "3", "type": 0 },
            "data": data,
            "guild_id": "1", "id": "51", "locale": "en-US", "guild_locale": "en-US",
            "member": { "permissions": "0", "roles": ["10", "11"], "joined_at": "2026-10-24T00:00:00.000000+00:00",
                        "deaf": false, "mute": false, "flags": 0, "user": user_json("7", false) },
            "token": "tok2", "type": kind, "version": 1, "entitlements": [],
            "authorizing_integration_owners": {}
        });
        if let (Some(map), Some(extra)) = (json.as_object_mut(), extra.as_object()) {
            map.extend(extra.clone());
        }
        let interaction: Interaction = serde_json::from_value(json).unwrap();
        Gateway::InteractionCreate(Box::new(InteractionCreate(interaction)))
    }

    #[test]
    fn a_click_carries_its_id_values_message_and_who_clicked() {
        let message = json!({
            "id": "900", "channel_id": "3", "author": user_json("99", true), "content": "hi",
            "timestamp": "2026-10-24T00:00:00.000000+00:00", "edited_timestamp": null,
            "tts": false, "mention_everyone": false, "mentions": [], "mention_roles": [],
            "attachments": [], "embeds": [], "pinned": false, "type": 0
        });
        let gateway = user_interaction(
            3,
            &json!({ "custom_id": "warn:confirm:7", "component_type": 3, "values": ["a", "b"] }),
            &json!({ "message": message }),
        );
        let Some(Event::Component(click)) = event(&gateway) else {
            panic!("expected a click");
        };
        assert_eq!(click.custom_id, "warn:confirm:7");
        assert_eq!(click.values, ["a", "b"]);
        assert_eq!(click.message_id.get(), 900);
        assert_eq!(click.user.id.get(), 7);
        assert_eq!(
            click.roles.iter().map(|r| r.get()).collect::<Vec<_>>(),
            [10, 11]
        );
        assert_eq!(click.token.expose(), "tok2");
        assert_eq!(click.locale, Some(Locale::En));
    }

    #[test]
    fn a_dm_component_is_left_unscoped_until_the_host_validates_its_route() {
        let message = json!({
            "id": "900", "channel_id": "77", "author": user_json("99", true), "content": "rate",
            "timestamp": "2026-10-24T00:00:00.000000+00:00", "edited_timestamp": null,
            "tts": false, "mention_everyone": false, "mentions": [], "mention_roles": [],
            "attachments": [], "embeds": [], "pinned": false, "type": 0
        });
        let gateway = user_interaction(
            3,
            &json!({ "custom_id": "tickets:rate:100:1:5", "component_type": 2 }),
            &json!({
                "guild_id": "999",
                "member": null,
                "user": user_json("7", false),
                "channel": { "id": "77", "type": 1 },
                "message": message
            }),
        );
        let Some(Event::DirectMessageComponent(click)) = event(&gateway) else {
            panic!("expected a direct-message click");
        };
        assert_eq!(click.guild_id.get(), 1);
        assert_eq!(click.channel_id.get(), 77);
        assert_eq!(click.message_id.get(), 900);
        assert_eq!(click.user.id.get(), 7);
        assert!(click.roles.is_empty());
        assert!(click.invoker_permissions.is_empty());
    }

    #[test]
    fn a_submitted_modal_gives_the_text_of_every_input_wherever_it_is() {
        let raw_components = json!([
            { "type": 1, "id": 1, "components": [
                { "type": 4, "id": 2, "custom_id": "why", "value": "spam" } ] },
            { "type": 18, "id": 3, "label": "Note", "component": {
                "type": 4, "id": 4, "custom_id": "note", "value": "twice" } }
        ]);
        let gateway = user_interaction(
            5,
            &json!({"custom_id": "warn:reason", "components": raw_components.clone()}),
            &json!({}),
        );
        let events =
            events_with_modal_components(&gateway, &Before::default(), Some(&raw_components));
        let [Event::Modal(form)] = events.as_slice() else {
            panic!("expected a modal");
        };
        assert_eq!(form.custom_id, "warn:reason");
        assert_eq!(form.field("why"), Some("spam"));
        assert_eq!(form.field("note"), Some("twice"));
        assert_eq!(form.field("other"), None);
        assert_eq!(form.channel_id.get(), 3);
    }

    fn dm_message_json() -> Value {
        json!({
            "id": "900", "channel_id": "77", "author": user_json("99", true), "content": "survey",
            "timestamp": "2026-10-24T00:00:00.000000+00:00", "edited_timestamp": null,
            "tts": false, "mention_everyone": false, "mentions": [], "mention_roles": [],
            "attachments": [], "embeds": [], "pinned": false, "type": 0
        })
    }

    #[test]
    fn a_dm_modal_submission_carries_the_message_it_came_from() {
        let raw_components = json!([
            { "type": 1, "id": 1, "components": [
                { "type": 4, "id": 2, "custom_id": "why", "value": "spam" } ] }
        ]);
        let gateway = user_interaction(
            5,
            &json!({"custom_id": "survey:why", "components": raw_components.clone()}),
            &json!({
                "guild_id": null,
                "member": null,
                "user": user_json("7", false),
                "channel": { "id": "77", "type": 1 },
                "message": dm_message_json()
            }),
        );
        let events =
            events_with_modal_components(&gateway, &Before::default(), Some(&raw_components));
        let [
            Event::DirectMessageModal {
                message_id,
                submission,
            },
        ] = events.as_slice()
        else {
            panic!("expected a direct-message modal");
        };
        assert_eq!(message_id.get(), 900);
        assert_eq!(submission.custom_id, "survey:why");
        assert_eq!(submission.field("why"), Some("spam"));
        assert_eq!(submission.channel_id.get(), 77);
        assert_eq!(submission.user.id.get(), 7);
        assert!(submission.roles.is_empty());
    }

    #[test]
    fn a_dm_modal_submission_without_its_source_message_is_dropped() {
        let raw_components = json!([
            { "type": 1, "id": 1, "components": [
                { "type": 4, "id": 2, "custom_id": "why", "value": "spam" } ] }
        ]);
        let gateway = user_interaction(
            5,
            &json!({"custom_id": "survey:why", "components": raw_components.clone()}),
            &json!({
                "guild_id": null,
                "member": null,
                "user": user_json("7", false),
                "channel": { "id": "77", "type": 1 }
            }),
        );
        let events =
            events_with_modal_components(&gateway, &Before::default(), Some(&raw_components));
        assert!(events.is_empty());
    }

    #[test]
    fn a_label_answer_without_its_text_is_read_for_every_input_kind() {
        // Discord answers a Label with its id and component only; the text is not sent back.
        let raw_components = json!([
            { "type": 18, "id": 3, "component": {
                "type": 4, "id": 4, "custom_id": "note", "value": "twice" } },
            { "type": 18, "id": 5, "component": {
                "type": 3, "id": 6, "custom_id": "pick", "values": ["a"] } },
            { "type": 18, "id": 7, "component": {
                "type": 5, "id": 8, "custom_id": "who", "values": ["9"] } }
        ]);
        let gateway = user_interaction(
            5,
            &json!({"custom_id": "warn:reason", "components": raw_components.clone()}),
            &json!({}),
        );
        let events =
            events_with_modal_components(&gateway, &Before::default(), Some(&raw_components));
        let [Event::Modal(form)] = events.as_slice() else {
            panic!("expected a modal");
        };
        assert_eq!(form.field("note"), Some("twice"));
        assert!(matches!(
            form.value("pick"),
            Some(ModalValue::StringSelect(values)) if values == &["a".to_owned()]
        ));
        assert!(matches!(form.value("who"), Some(ModalValue::UserSelect(_))));
    }

    #[test]
    fn subcommands_are_split_from_their_options() {
        let gateway = gateway_command(&json!([
            { "name": "add", "type": 1, "options": [{ "name": "reason", "type": 3, "value": "spam" }] }
        ]));
        let Some(Event::Command(invocation)) = event(&gateway) else {
            panic!("expected a command event");
        };
        assert_eq!(invocation.subcommand.as_deref(), Some("add"));
        assert_eq!(invocation.options.len(), 1);
        assert_eq!(invocation.options[0].name, "reason");
    }

    #[test]
    fn a_subcommand_of_a_group_is_named_by_both_levels() {
        let gateway = gateway_command(&json!([
            { "name": "list", "type": 2, "options": [{
                "name": "add", "type": 1, "options": [{ "name": "user", "type": 6, "value": "9" }]
            }] }
        ]));
        let Some(Event::Command(invocation)) = event(&gateway) else {
            panic!("expected a command event");
        };
        assert_eq!(invocation.subcommand.as_deref(), Some("list add"));
        assert_eq!(
            invocation.option("user"),
            Some(&CommandOptionValue::User(twilight_model::id::Id::new(9)))
        );
    }

    #[test]
    fn a_plain_subcommand_and_a_grouped_one_of_one_command_are_both_named() {
        let plain = gateway_command(&json!([
            { "name": "status", "type": 1, "options": [] }
        ]));
        let Some(Event::Command(invocation)) = event(&plain) else {
            panic!("expected a command event");
        };
        assert_eq!(invocation.subcommand.as_deref(), Some("status"));

        let grouped = gateway_command(&json!([
            { "name": "counters", "type": 2, "options": [{
                "name": "view", "type": 1,
                "options": [{ "name": "counter", "type": 3, "value": "strikes" }]
            }] }
        ]));
        let Some(Event::Command(invocation)) = event(&grouped) else {
            panic!("expected a command event");
        };
        assert_eq!(invocation.subcommand.as_deref(), Some("counters view"));
        assert_eq!(
            invocation.option("counter"),
            Some(&CommandOptionValue::String("strikes".into()))
        );
    }

    #[test]
    fn unknown_locales_are_left_unset() {
        let mut interaction = command_json(&json!([]));
        interaction["locale"] = json!("ko");
        let interaction: Interaction = serde_json::from_value(interaction).unwrap();
        let gateway = Gateway::InteractionCreate(Box::new(InteractionCreate(interaction)));
        let Some(Event::Command(invocation)) = event(&gateway) else {
            panic!("expected a command event");
        };
        assert_eq!(invocation.locale, None);
    }
}
