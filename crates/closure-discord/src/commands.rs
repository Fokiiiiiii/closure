//! Publishing slash commands to Discord.
//!
//! Commands are declared as data in module manifests. Their names and descriptions in other
//! languages come from the module's message catalog by convention:
//!
//! ```ftl
//! command-warn = warn
//!     .description = Warn a member
//! option-warn-reason = reason
//!     .description = Why the member is warned
//! subcommand-warn-add = add
//! option-warn-add-user = user
//! ```
//!
//! A translation that is missing, or that Discord would refuse (uppercase or too long names),
//! is skipped with a warning so one bad string never blocks registering the commands.

use std::collections::HashSet;

use closure_core::error::DiscordError;
use closure_core::event::{ApplicationId, GuildId};
use closure_core::locale::{Args, Locale, Translator};
use closure_core::module::{
    ChoiceValue, CommandSpec, ContextCommandSpec, ContextKind, DynamicCommandAlias, ModuleId,
    OptionKind, OptionSpec, SubcommandSpec,
};
use closure_core::registry::ModuleRegistry;
use twilight_http::Client;
use twilight_model::application::command::{Command, CommandOption, CommandType};
use twilight_model::application::interaction::InteractionContextType;
use twilight_util::builder::command::{
    AttachmentBuilder, BooleanBuilder, ChannelBuilder, CommandBuilder, IntegerBuilder,
    MentionableBuilder, NumberBuilder, RoleBuilder, StringBuilder, SubCommandBuilder,
    SubCommandGroupBuilder, UserBuilder,
};

use crate::error::map_http_error;

#[derive(Debug, thiserror::Error)]
#[error("command `{command}` of module `{module}` is not valid for Discord: {reason}")]
pub struct CommandBuildError {
    pub module: ModuleId,
    pub command: String,
    pub reason: String,
}

/// Where commands are published.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandScope {
    /// Every server; Discord can take up to an hour to propagate changes.
    Global,
    /// One server, effective immediately. Use this while developing.
    Guild(GuildId),
}

fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.chars().count())
        && name == name.to_lowercase()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

/// A context-menu name may have capitals and spaces; Discord only bounds its length.
fn valid_menu_name(name: &str) -> bool {
    (1..=32).contains(&name.chars().count())
}

fn valid_description(text: &str) -> bool {
    (1..=100).contains(&text.chars().count())
}

/// Finds the translations of one catalog entry in every non-default language.
struct Localizer<'a> {
    translator: &'a dyn Translator,
    namespace: &'a str,
}

impl Localizer<'_> {
    fn localized(&self, key: &str, valid: fn(&str) -> bool) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for locale in Locale::ALL.into_iter().filter(|l| *l != Locale::DEFAULT) {
            let Some(text) = self
                .translator
                .exact(locale, self.namespace, key, &Args::new())
            else {
                continue;
            };
            if !valid(&text) {
                tracing::warn!(namespace = self.namespace, key, %locale, "ignoring a translation Discord would refuse");
                continue;
            }
            for tag in locale.discord_tags() {
                out.push(((*tag).to_owned(), text.clone()));
            }
        }
        out
    }

    /// The text of one catalog entry in the default language, or the key when the catalog has none; a module's tests check that every command has one.
    fn default_text(&self, key: &str) -> String {
        self.translator
            .exact(Locale::DEFAULT, self.namespace, key, &Args::new())
            .unwrap_or_else(|| key.to_owned())
    }

    fn names(&self, key: &str) -> Vec<(String, String)> {
        self.localized(key, valid_name)
    }

    fn descriptions(&self, key: &str) -> Vec<(String, String)> {
        self.localized(&format!("{key}.description"), valid_description)
    }
}

macro_rules! build_option {
    ($builder:ident, $spec:expr, $text:expr, $names:expr, $descriptions:expr) => {
        build_option!($builder, $spec, $text, $names, $descriptions, |builder| {
            builder
        })
    };
    ($builder:ident, $spec:expr, $text:expr, $names:expr, $descriptions:expr, $limits:expr) => {
        $limits(
            $builder::new(&$spec.name, &$text)
                .required($spec.required)
                .name_localizations($names)
                .description_localizations($descriptions),
        )
        .build()
    };
}

/// The choices of an option whose values are of one kind, as Discord takes them.
fn choices<T>(spec: &OptionSpec, value: impl Fn(&ChoiceValue) -> Option<T>) -> Vec<(String, T)> {
    spec.choices
        .iter()
        .filter_map(|choice| Some((choice.name.clone(), value(&choice.value)?)))
        .collect()
}

fn option(spec: &OptionSpec, localizer: &Localizer<'_>, key: &str) -> CommandOption {
    let mut built = typed_option(spec, localizer, key);
    // Twilight's builders have no switch for autocompletion; the field is set on the result.
    if spec.autocomplete {
        built.autocomplete = Some(true);
    }
    built
}

fn typed_option(spec: &OptionSpec, localizer: &Localizer<'_>, key: &str) -> CommandOption {
    let names = localizer.names(key);
    let descriptions = localizer.descriptions(key);
    let description = localizer.default_text(&format!("{key}.description"));
    // Whole numbers a range may be written with; the manifest checked that it is in order.
    #[allow(clippy::cast_possible_truncation)]
    let whole = |value: f64| value as i64;
    match spec.kind {
        OptionKind::String => build_option!(
            StringBuilder,
            spec,
            description,
            names,
            descriptions,
            |mut b: StringBuilder| {
                let picks = choices(spec, |value| match value {
                    ChoiceValue::String(text) => Some(text.clone()),
                    _ => None,
                });
                if !picks.is_empty() {
                    b = b.choices(picks);
                }
                if let Some(min) = spec.min_length {
                    b = b.min_length(min);
                }
                if let Some(max) = spec.max_length {
                    b = b.max_length(max);
                }
                b
            }
        ),
        OptionKind::Integer => build_option!(
            IntegerBuilder,
            spec,
            description,
            names,
            descriptions,
            |mut b: IntegerBuilder| {
                let picks = choices(spec, |value| match value {
                    ChoiceValue::Integer(number) => Some(*number),
                    _ => None,
                });
                if !picks.is_empty() {
                    b = b.choices(picks);
                }
                if let Some(min) = spec.min_value {
                    b = b.min_value(whole(min));
                }
                if let Some(max) = spec.max_value {
                    b = b.max_value(whole(max));
                }
                b
            }
        ),
        OptionKind::Number => build_option!(
            NumberBuilder,
            spec,
            description,
            names,
            descriptions,
            |mut b: NumberBuilder| {
                let picks = choices(spec, |value| match value {
                    ChoiceValue::Number(number) => Some(*number),
                    _ => None,
                });
                if !picks.is_empty() {
                    b = b.choices(picks);
                }
                if let Some(min) = spec.min_value {
                    b = b.min_value(min);
                }
                if let Some(max) = spec.max_value {
                    b = b.max_value(max);
                }
                b
            }
        ),
        OptionKind::Boolean => {
            build_option!(BooleanBuilder, spec, description, names, descriptions)
        }
        OptionKind::User => build_option!(UserBuilder, spec, description, names, descriptions),
        OptionKind::Channel => {
            build_option!(ChannelBuilder, spec, description, names, descriptions)
        }
        OptionKind::Role => build_option!(RoleBuilder, spec, description, names, descriptions),
        OptionKind::Mentionable => {
            build_option!(MentionableBuilder, spec, description, names, descriptions)
        }
        OptionKind::Attachment => {
            build_option!(AttachmentBuilder, spec, description, names, descriptions)
        }
    }
}

/// A subcommand; `parent` is its command's or group's catalog path, giving `subcommand-{parent}-{name}` and `option-{parent}-{name}-{option}`.
fn subcommand_builder(
    parent: &str,
    spec: &SubcommandSpec,
    localizer: &Localizer<'_>,
) -> SubCommandBuilder {
    let path = format!("{parent}-{}", spec.name);
    let key = format!("subcommand-{parent}-{}", spec.name);
    let text = localizer.default_text(&format!("{key}.description"));
    let mut builder = SubCommandBuilder::new(&spec.name, &text)
        .name_localizations(localizer.names(&key))
        .description_localizations(localizer.descriptions(&key));
    for opt in &spec.options {
        let key = format!("option-{path}-{}", opt.name);
        builder = builder.option(option(opt, localizer, &key));
    }
    builder
}

/// A subcommand, or a group of subcommands (which has none of its own options).
fn subcommand(parent: &str, spec: &SubcommandSpec, localizer: &Localizer<'_>) -> CommandOption {
    if spec.subcommands.is_empty() {
        return subcommand_builder(parent, spec, localizer).build();
    }
    let path = format!("{parent}-{}", spec.name);
    let key = format!("subcommand-{parent}-{}", spec.name);
    let text = localizer.default_text(&format!("{key}.description"));
    SubCommandGroupBuilder::new(&spec.name, &text)
        .name_localizations(localizer.names(&key))
        .description_localizations(localizer.descriptions(&key))
        .subcommands(
            spec.subcommands
                .iter()
                .map(|sub| subcommand_builder(&path, sub, localizer)),
        )
        .build()
}

fn command(
    module: &ModuleId,
    spec: &CommandSpec,
    translator: &dyn Translator,
) -> Result<Command, CommandBuildError> {
    let localizer = Localizer {
        translator,
        namespace: module.as_str(),
    };
    let key = format!("command-{}", spec.name);
    let text = localizer.default_text(&format!("{key}.description"));
    let mut builder = CommandBuilder::new(&spec.name, &text, CommandType::ChatInput)
        .name_localizations(localizer.names(&key))
        .description_localizations(localizer.descriptions(&key))
        // Moderation commands only make sense inside a server.
        .contexts([InteractionContextType::Guild]);
    if let Some(permissions) = spec.default_member_permissions {
        builder = builder.default_member_permissions(permissions);
    }
    for opt in &spec.options {
        let key = format!("option-{}-{}", spec.name, opt.name);
        builder = builder.option(option(opt, &localizer, &key));
    }
    for sub in &spec.subcommands {
        builder = builder.option(subcommand(&spec.name, sub, &localizer));
    }
    builder
        .validate()
        .map(CommandBuilder::build)
        .map_err(|error| CommandBuildError {
            module: module.clone(),
            command: spec.name.clone(),
            reason: error.to_string(),
        })
}

/// A dynamic tag alias has no options and uses one fixed, module-local description entry.
fn dynamic_command(
    module: &ModuleId,
    alias: &DynamicCommandAlias,
    translator: &dyn Translator,
) -> Result<Command, CommandBuildError> {
    let invalid = |reason: &str| CommandBuildError {
        module: module.clone(),
        command: alias.name.clone(),
        reason: reason.to_owned(),
    };
    if !valid_name(&alias.name) {
        return Err(invalid("dynamic alias name is invalid"));
    }
    if alias.description_key.is_empty()
        || alias.description_key.chars().any(|character| {
            !(character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || matches!(character, '-' | '_'))
        })
    {
        return Err(invalid("dynamic alias description key is invalid"));
    }
    let localizer = Localizer {
        translator,
        namespace: module.as_str(),
    };
    let description_key = format!("{}.description", alias.description_key);
    let Some(description) = translator.exact(
        Locale::DEFAULT,
        module.as_str(),
        &description_key,
        &Args::new(),
    ) else {
        return Err(invalid("dynamic alias description translation is missing"));
    };
    if !valid_description(&description) {
        return Err(invalid("dynamic alias description is invalid for Discord"));
    }
    CommandBuilder::new(&alias.name, &description, CommandType::ChatInput)
        .description_localizations(localizer.descriptions(&alias.description_key))
        .contexts([InteractionContextType::Guild])
        .validate()
        .map(CommandBuilder::build)
        .map_err(|error| invalid(&error.to_string()))
}

/// A context-menu command: a name, no description and no options.
fn context_command(
    module: &ModuleId,
    spec: &ContextCommandSpec,
    translator: &dyn Translator,
) -> Result<Command, CommandBuildError> {
    let localizer = Localizer {
        translator,
        namespace: module.as_str(),
    };
    let kind = match spec.kind {
        ContextKind::User => CommandType::User,
        ContextKind::Message => CommandType::Message,
    };
    CommandBuilder::new(&spec.name, "", kind)
        .name_localizations(localizer.localized(&format!("command-{}", spec.name), valid_menu_name))
        .contexts([InteractionContextType::Guild])
        .validate()
        .map(CommandBuilder::build)
        .map_err(|error| CommandBuildError {
            module: module.clone(),
            command: spec.name.clone(),
            reason: error.to_string(),
        })
}

/// Every command of every registered module, slash and context-menu, ready to publish.
pub fn build_commands(
    registry: &ModuleRegistry,
    translator: &dyn Translator,
) -> Result<Vec<Command>, CommandBuildError> {
    let mut commands: Vec<Command> = registry
        .commands()
        .map(|(module, spec)| command(module, spec, translator))
        .collect::<Result<_, _>>()?;
    for (module, spec) in registry.context_commands() {
        commands.push(context_command(module, spec, translator)?);
    }
    Ok(commands)
}

/// Merges static commands with per-guild aliases without silently dropping collisions or overflow.
pub fn build_guild_commands(
    registry: &ModuleRegistry,
    translator: &dyn Translator,
    aliases: &[(ModuleId, DynamicCommandAlias)],
) -> Result<Vec<Command>, CommandBuildError> {
    let mut commands = build_commands(registry, translator)?;
    let mut names: HashSet<String> = registry
        .commands()
        .map(|(_, spec)| spec.name.clone())
        .collect();
    for (count, (module, alias)) in (names.len()..).zip(aliases) {
        if !names.insert(alias.name.clone()) {
            return Err(CommandBuildError {
                module: module.clone(),
                command: alias.name.clone(),
                reason: "dynamic alias conflicts with another command in this guild".to_owned(),
            });
        }
        if count >= 100 {
            return Err(CommandBuildError {
                module: module.clone(),
                command: alias.name.clone(),
                reason: "guild has reached Discord's 100 slash command limit".to_owned(),
            });
        }
        commands.push(dynamic_command(module, alias, translator)?);
    }
    Ok(commands)
}

/// Replaces the published commands of `scope`; idempotent, returning how many Discord now has. Commands of modules disabled in a guild stay visible; invoking one gets a private "feature turned off" answer from the dispatcher.
pub async fn register_commands(
    http: &Client,
    application_id: ApplicationId,
    scope: CommandScope,
    commands: &[Command],
) -> Result<usize, DiscordError> {
    let interaction = http.interaction(application_id);
    let response = match scope {
        CommandScope::Global => interaction.set_global_commands(commands).await,
        CommandScope::Guild(guild) => interaction.set_guild_commands(guild, commands).await,
    }
    .map_err(|error| {
        // Discord names the command and the field it refused in the body; the error code alone does not.
        if let twilight_http::error::ErrorType::Response { body, .. } = error.kind() {
            let body = String::from_utf8_lossy(body);
            tracing::error!(body = %body.chars().take(2000).collect::<String>(), "Discord refused the slash commands");
        }
        map_http_error(&error)
    })?;
    let published = response.models().await.map_err(|error| {
        DiscordError::Fatal(format!("could not read Discord's response: {error}"))
    })?;
    Ok(published.len())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use closure_core::module::{Module, ModuleManifest, OptionChoice};
    use closure_core::testing::StubModule;
    use closure_i18n::TranslatorBuilder;
    use twilight_model::application::command::CommandOptionType;
    use twilight_model::guild::Permissions;

    use super::*;

    const EN: &str = "
command-warn = warn
    .description = Warn a member
option-warn-user = user
    .description = Member to warn
subcommand-warn-list = list
    .description = List warnings
";
    const JA: &str = "
command-warn = 警告
    .description = メンバーに警告します
option-warn-user = ユーザー
    .description = 警告する相手
subcommand-warn-list = 一覧
    .description = 警告の一覧を表示します
";

    fn unlocalized(map: Option<&std::collections::HashMap<String, String>>) -> bool {
        map.is_none_or(std::collections::HashMap::is_empty)
    }

    fn option_spec(name: &str, kind: OptionKind, required: bool) -> OptionSpec {
        let option = OptionSpec::new(name, kind);
        if required { option.required() } else { option }
    }

    fn registry(spec: CommandSpec) -> ModuleRegistry {
        let manifest =
            ModuleManifest::new(ModuleId::new("warn").unwrap(), "warn", "0.1.0").command(spec);
        let module: Arc<dyn Module> = Arc::new(StubModule(manifest));
        ModuleRegistry::new(vec![module]).unwrap()
    }

    fn translator(en: &str, ja: &str) -> impl Translator {
        let mut builder = TranslatorBuilder::new().unwrap();
        builder.add_catalog("warn", Locale::En, en).unwrap();
        builder.add_catalog("warn", Locale::Ja, ja).unwrap();
        builder.build()
    }

    fn warn_spec() -> CommandSpec {
        CommandSpec {
            name: "warn".into(),
            options: vec![
                option_spec("user", OptionKind::User, true),
                option_spec("note", OptionKind::String, false),
            ],
            subcommands: vec![],
            default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
        }
    }

    fn built(spec: CommandSpec, en: &str, ja: &str) -> Command {
        let commands = build_commands(&registry(spec), &translator(en, ja)).unwrap();
        assert_eq!(commands.len(), 1);
        commands.into_iter().next().unwrap()
    }

    #[test]
    fn commands_carry_their_japanese_names_and_descriptions() {
        let command = built(warn_spec(), EN, JA);
        assert_eq!(command.name, "warn");
        assert_eq!(command.description, "Warn a member");
        assert_eq!(command.name_localizations.as_ref().unwrap()["ja"], "警告");
        assert_eq!(
            command.description_localizations.as_ref().unwrap()["ja"],
            "メンバーに警告します"
        );
        let user = &command.options[0];
        assert_eq!(user.kind, CommandOptionType::User);
        assert!(user.required.unwrap());
        assert_eq!(user.name_localizations.as_ref().unwrap()["ja"], "ユーザー");
        assert_eq!(
            user.description_localizations.as_ref().unwrap()["ja"],
            "警告する相手"
        );
    }

    #[test]
    fn commands_are_guild_only_and_keep_their_default_permissions() {
        let command = built(warn_spec(), EN, JA);
        assert_eq!(command.contexts, Some(vec![InteractionContextType::Guild]));
        assert_eq!(
            command.default_member_permissions,
            Some(Permissions::MODERATE_MEMBERS)
        );
        assert_eq!(command.kind, CommandType::ChatInput);
    }

    #[test]
    fn untranslated_text_simply_has_no_localization() {
        let command = built(warn_spec(), EN, "");
        assert!(unlocalized(command.name_localizations.as_ref()));
        assert!(unlocalized(command.options[0].name_localizations.as_ref()));
    }

    #[test]
    fn translations_discord_would_refuse_are_skipped_not_fatal() {
        let ja = format!(
            "command-warn = Warn\n    .description = {}",
            "a".repeat(101)
        );
        let command = built(warn_spec(), EN, &ja);
        assert!(
            unlocalized(command.name_localizations.as_ref()),
            "uppercase name"
        );
        assert!(unlocalized(command.description_localizations.as_ref()));
    }

    #[test]
    fn subcommands_are_nested_with_their_own_localizations() {
        let spec = CommandSpec {
            options: vec![],
            subcommands: vec![SubcommandSpec {
                name: "list".into(),
                options: vec![option_spec("user", OptionKind::User, true)],
                subcommands: vec![],
            }],
            ..warn_spec()
        };
        let command = built(spec, EN, JA);
        let list = &command.options[0];
        assert_eq!(list.kind, CommandOptionType::SubCommand);
        assert_eq!(list.name_localizations.as_ref().unwrap()["ja"], "一覧");
        assert_eq!(list.options.as_ref().unwrap()[0].name, "user");
    }

    #[test]
    fn every_option_kind_maps_to_its_discord_type() {
        let kinds = [
            (OptionKind::String, CommandOptionType::String),
            (OptionKind::Integer, CommandOptionType::Integer),
            (OptionKind::Number, CommandOptionType::Number),
            (OptionKind::Boolean, CommandOptionType::Boolean),
            (OptionKind::User, CommandOptionType::User),
            (OptionKind::Channel, CommandOptionType::Channel),
            (OptionKind::Role, CommandOptionType::Role),
            (OptionKind::Mentionable, CommandOptionType::Mentionable),
            (OptionKind::Attachment, CommandOptionType::Attachment),
        ];
        for (kind, expected) in kinds {
            let spec = CommandSpec {
                options: vec![option_spec("value", kind, true)],
                ..warn_spec()
            };
            assert_eq!(built(spec, EN, JA).options[0].kind, expected, "{kind:?}");
        }
    }

    #[test]
    fn choices_ranges_and_lengths_are_published() {
        let mut level = OptionSpec::new("level", OptionKind::Integer);
        level.min_value = Some(1.0);
        level.max_value = Some(5.0);
        let mut ratio = OptionSpec::new("ratio", OptionKind::Number);
        ratio.min_value = Some(0.5);
        let mut note = OptionSpec::new("note", OptionKind::String);
        note.min_length = Some(2);
        note.max_length = Some(40);
        let mut kind = OptionSpec::new("kind", OptionKind::String);
        kind.choices = vec![
            OptionChoice {
                name: "Spam".into(),
                value: ChoiceValue::String("spam".into()),
            },
            OptionChoice {
                name: "Abuse".into(),
                value: ChoiceValue::String("abuse".into()),
            },
        ];
        let spec = CommandSpec {
            options: vec![level, ratio, note, kind],
            ..warn_spec()
        };
        let command = built(spec, EN, JA);
        let [level, ratio, note, kind] = &command.options[..] else {
            panic!("four options");
        };
        assert_eq!(
            level.min_value,
            Some(twilight_model::application::command::CommandOptionValue::Integer(1))
        );
        assert_eq!(
            level.max_value,
            Some(twilight_model::application::command::CommandOptionValue::Integer(5))
        );
        assert_eq!(
            ratio.min_value,
            Some(twilight_model::application::command::CommandOptionValue::Number(0.5))
        );
        assert_eq!((note.min_length, note.max_length), (Some(2), Some(40)));
        let names: Vec<&str> = kind
            .choices
            .iter()
            .flatten()
            .map(|choice| choice.name.as_str())
            .collect();
        assert_eq!(names, ["Spam", "Abuse"]);
        assert_eq!(level.choices.iter().flatten().count(), 0);
        assert_eq!(note.choices.iter().flatten().count(), 0);
    }

    #[test]
    fn context_commands_are_published_with_their_kind_and_no_description() {
        let manifest = ModuleManifest::new(ModuleId::new("warn").unwrap(), "warn", "0.1.0")
            .context_command(ContextCommandSpec {
                name: "report".into(),
                kind: ContextKind::Message,
            });
        let module: Arc<dyn Module> = Arc::new(StubModule(manifest));
        let registry = ModuleRegistry::new(vec![module]).unwrap();
        let commands = build_commands(&registry, &translator(EN, JA)).unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].kind, CommandType::Message);
        assert_eq!(commands[0].name, "report");
        assert_eq!(commands[0].description, "");
        assert!(commands[0].options.is_empty());
    }

    #[test]
    fn context_command_names_may_have_capitals_and_spaces_but_not_too_many_characters() {
        let manifest = ModuleManifest::new(ModuleId::new("warn").unwrap(), "warn", "0.1.0")
            .context_command(ContextCommandSpec {
                name: "report".into(),
                kind: ContextKind::Message,
            });
        let module: Arc<dyn Module> = Arc::new(StubModule(manifest));
        let registry = ModuleRegistry::new(vec![module]).unwrap();
        let named = |ja: &str| {
            let commands = build_commands(&registry, &translator(EN, ja)).unwrap();
            commands[0].name_localizations.clone()
        };
        let spaced = named("command-report = Report This Message");
        assert_eq!(spaced.unwrap()["ja"], "Report This Message");
        let long = named(&format!("command-report = {}", "a".repeat(33)));
        assert!(unlocalized(long.as_ref()));
    }

    #[test]
    fn autocomplete_options_are_published_with_the_flag() {
        let mut reason = option_spec("reason", OptionKind::String, false);
        reason.autocomplete = true;
        let spec = CommandSpec {
            options: vec![reason, option_spec("note", OptionKind::String, false)],
            ..warn_spec()
        };
        let command = built(spec, EN, JA);
        assert_eq!(command.options[0].autocomplete, Some(true));
        assert_ne!(command.options[1].autocomplete, Some(true));
    }

    #[test]
    fn subcommand_groups_are_published_with_their_subcommands() {
        let group = SubcommandSpec {
            name: "list".into(),
            options: vec![],
            subcommands: vec![SubcommandSpec {
                name: "add".into(),
                options: vec![option_spec("user", OptionKind::User, true)],
                subcommands: vec![],
            }],
        };
        let spec = CommandSpec {
            options: vec![],
            subcommands: vec![group],
            ..warn_spec()
        };
        let command = built(spec, EN, JA);
        let list = &command.options[0];
        assert_eq!(list.kind, CommandOptionType::SubCommandGroup);
        assert_eq!(list.name_localizations.as_ref().unwrap()["ja"], "一覧");
        let add = &list.options.as_ref().unwrap()[0];
        assert_eq!(add.kind, CommandOptionType::SubCommand);
        assert_eq!(add.options.as_ref().unwrap()[0].name, "user");
    }

    #[test]
    fn plain_subcommands_and_groups_are_published_in_one_command_in_order() {
        let spec = CommandSpec {
            options: vec![],
            subcommands: vec![
                SubcommandSpec {
                    name: "status".into(),
                    options: vec![],
                    subcommands: vec![],
                },
                SubcommandSpec {
                    name: "counters".into(),
                    options: vec![],
                    subcommands: vec![SubcommandSpec {
                        name: "view".into(),
                        options: vec![option_spec("counter", OptionKind::String, true)],
                        subcommands: vec![],
                    }],
                },
            ],
            ..warn_spec()
        };
        let command = built(spec, EN, JA);
        let shape: Vec<(CommandOptionType, &str)> = command
            .options
            .iter()
            .map(|option| (option.kind, option.name.as_str()))
            .collect();
        assert_eq!(
            shape,
            [
                (CommandOptionType::SubCommand, "status"),
                (CommandOptionType::SubCommandGroup, "counters"),
            ]
        );
        let view = &command.options[1].options.as_ref().unwrap()[0];
        assert_eq!(view.kind, CommandOptionType::SubCommand);
        assert_eq!(view.name, "view");
        assert_eq!(view.options.as_ref().unwrap()[0].name, "counter");
    }
}
