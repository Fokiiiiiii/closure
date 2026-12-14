//! Role hierarchy checks performed before a request is sent.
//!
//! Discord refuses moderation of anyone whose highest role is not below the bot's own, and of the
//! server owner. The cache is not always current (member roles go stale without the member
//! intent), so only what is certain is rejected up front: the bot targeting itself, and the
//! server owner. A rank problem seen in the cache is only a *suspicion*: the request is still
//! sent, and if Discord then answers `403` the suspicion becomes a precise
//! [`DiscordError::HierarchyViolation`] instead of a vague `Missing Permissions`. A stale cache
//! can therefore never block a legitimate action. When the cache does not know enough, nothing
//! is suspected.

use std::cmp::Ordering;
use std::sync::Arc;

use closure_core::action::Action;
use closure_core::error::DiscordError;
use closure_core::event::{ChannelId, GuildId, RoleId, UserId};
use twilight_cache_inmemory::{CacheableRole, InMemoryCache};
use twilight_model::guild::Role;

/// What the hierarchy check needs to know; implemented over Twilight's cache and by fakes in tests.
pub trait CacheView: Send + Sync {
    fn bot_user(&self) -> Option<UserId>;
    fn guild_owner(&self, guild: GuildId) -> Option<UserId>;
    /// Roles of a member, not including the implicit `@everyone` role.
    fn member_roles(&self, guild: GuildId, user: UserId) -> Option<Vec<RoleId>>;
    fn role_position(&self, role: RoleId) -> Option<i64>;
    /// The guild a channel or thread belongs to, if the cache knows it; `None` means unknown, so callers fall back to asking Discord.
    fn channel_guild(&self, _channel: ChannelId) -> Option<GuildId> {
        None
    }
    /// Every role of a guild, `@everyone` included, if the cache holds them all; `None` means
    /// unknown, so callers ask Discord.
    fn guild_roles(&self, _guild: GuildId) -> Option<Vec<Role>> {
        None
    }
    /// The guild's member count kept from the gateway, if the cache holds the guild.
    fn member_count(&self, _guild: GuildId) -> Option<u64> {
        None
    }
}

/// [`CacheView`] over Twilight's in-memory cache.
#[derive(Debug, Clone)]
pub struct InMemoryCacheView(pub Arc<InMemoryCache>);

impl CacheView for InMemoryCacheView {
    fn bot_user(&self) -> Option<UserId> {
        self.0.current_user().map(|user| user.id)
    }

    fn guild_owner(&self, guild: GuildId) -> Option<UserId> {
        self.0.guild(guild).map(|guild| guild.owner_id())
    }

    fn member_roles(&self, guild: GuildId, user: UserId) -> Option<Vec<RoleId>> {
        self.0
            .member(guild, user)
            .map(|member| member.roles().to_vec())
    }

    fn role_position(&self, role: RoleId) -> Option<i64> {
        self.0.role(role).map(|role| role.position())
    }

    fn channel_guild(&self, channel: ChannelId) -> Option<GuildId> {
        self.0.channel(channel).and_then(|channel| channel.guild_id)
    }

    fn guild_roles(&self, guild: GuildId) -> Option<Vec<Role>> {
        let ids = self.0.guild_roles(guild)?;
        // A role the set names but the cache lacks makes the whole answer unknown.
        ids.iter()
            .map(|id| self.0.role(*id).map(|role| role.resource().clone()))
            .collect()
    }

    fn member_count(&self, guild: GuildId) -> Option<u64> {
        self.0.guild(guild).and_then(|guild| guild.member_count())
    }
}

/// Position in the hierarchy: a higher `position` wins; at equal positions the earlier-created (smaller id) role wins, as Discord orders them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rank {
    position: i64,
    id: u64,
}

impl Ord for Rank {
    fn cmp(&self, other: &Self) -> Ordering {
        self.position
            .cmp(&other.position)
            .then_with(|| other.id.cmp(&self.id))
    }
}

impl PartialOrd for Rank {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The highest role of `user`, or `None` when the cache does not know their roles; a member with no roles ranks as `@everyone` (position 0).
fn highest_rank(view: &dyn CacheView, guild: GuildId, user: UserId) -> Option<Rank> {
    let everyone = Rank {
        position: 0,
        id: guild.get(),
    };
    let mut best = everyone;
    for role in view.member_roles(guild, user)? {
        let rank = Rank {
            position: view.role_position(role)?,
            id: role.get(),
        };
        best = best.max(rank);
    }
    Some(best)
}

/// What the cache says about an action before it is sent.
#[derive(Debug, PartialEq, Eq)]
pub enum Preflight {
    /// Nothing wrong was seen.
    Pass,
    /// Certainly wrong; do not send.
    Reject(DiscordError),
    /// Probably wrong according to a possibly stale cache. Send anyway, and use this error to explain a `403` if one comes back.
    Suspect(DiscordError),
}

fn violation(message: &str) -> DiscordError {
    DiscordError::HierarchyViolation(message.to_owned())
}

fn check_member_target(
    view: &dyn CacheView,
    guild: GuildId,
    target: UserId,
    forbid_self: bool,
) -> Preflight {
    let bot = view.bot_user();
    if bot == Some(target) {
        // Members may change their own nickname; moderating oneself makes no sense.
        return if forbid_self {
            Preflight::Reject(DiscordError::Invalid("the bot cannot target itself".into()))
        } else {
            Preflight::Pass
        };
    }
    if view.guild_owner(guild) == Some(target) {
        return Preflight::Reject(violation("the server owner cannot be moderated"));
    }
    let Some(bot) = bot else {
        return Preflight::Pass;
    };
    if view.guild_owner(guild) == Some(bot) {
        return Preflight::Pass;
    }
    if let (Some(bot_rank), Some(target_rank)) = (
        highest_rank(view, guild, bot),
        highest_rank(view, guild, target),
    ) && bot_rank <= target_rank
    {
        return Preflight::Suspect(violation(
            "the target's highest role is not below the bot's highest role",
        ));
    }
    Preflight::Pass
}

fn check_role_target(view: &dyn CacheView, guild: GuildId, role: RoleId) -> Preflight {
    let Some(bot) = view.bot_user() else {
        return Preflight::Pass;
    };
    if view.guild_owner(guild) == Some(bot) {
        return Preflight::Pass;
    }
    if let (Some(bot_rank), Some(position)) =
        (highest_rank(view, guild, bot), view.role_position(role))
        && bot_rank
            <= (Rank {
                position,
                id: role.get(),
            })
    {
        return Preflight::Suspect(violation("the role is not below the bot's highest role"));
    }
    Preflight::Pass
}

/// Judges `action` against what the cache knows.
pub fn preflight(view: &dyn CacheView, action: &Action) -> Preflight {
    match action {
        Action::Kick {
            guild_id, user_id, ..
        }
        | Action::Ban {
            guild_id, user_id, ..
        }
        | Action::Timeout {
            guild_id, user_id, ..
        } => check_member_target(view, *guild_id, *user_id, true),
        Action::SetNickname {
            guild_id, user_id, ..
        } => check_member_target(view, *guild_id, *user_id, false),
        Action::AddRole {
            guild_id, role_id, ..
        }
        | Action::RemoveRole {
            guild_id, role_id, ..
        }
        | Action::EditRole {
            guild_id, role_id, ..
        }
        | Action::DeleteRole {
            guild_id, role_id, ..
        } => check_role_target(view, *guild_id, *role_id),
        // Discord does not apply the role hierarchy to voice mutes, so SetVoiceMute passes here.
        _ => Preflight::Pass,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use closure_core::action::Reason;
    use twilight_model::id::Id;

    use super::*;

    const GUILD: u64 = 100;
    const OWNER: u64 = 1;
    const BOT: u64 = 2;
    const TARGET: u64 = 3;

    #[derive(Default)]
    struct Fake {
        owner: Option<u64>,
        bot: Option<u64>,
        members: HashMap<u64, Vec<u64>>,
        roles: HashMap<u64, i64>,
    }

    impl CacheView for Fake {
        fn bot_user(&self) -> Option<UserId> {
            self.bot.map(Id::new)
        }

        fn guild_owner(&self, _: GuildId) -> Option<UserId> {
            self.owner.map(Id::new)
        }

        fn member_roles(&self, _: GuildId, user: UserId) -> Option<Vec<RoleId>> {
            self.members
                .get(&user.get())
                .map(|roles| roles.iter().copied().map(Id::new).collect())
        }

        fn role_position(&self, role: RoleId) -> Option<i64> {
            self.roles.get(&role.get()).copied()
        }
    }

    fn world(bot_roles: &[u64], target_roles: &[u64]) -> Fake {
        Fake {
            owner: Some(OWNER),
            bot: Some(BOT),
            members: HashMap::from([(BOT, bot_roles.to_vec()), (TARGET, target_roles.to_vec())]),
            roles: HashMap::from([(10, 5), (11, 3), (12, 3), (13, 1)]),
        }
    }

    fn ban(user: u64) -> Action {
        Action::Ban {
            guild_id: Id::new(GUILD),
            user_id: Id::new(user),
            delete_message_seconds: 0,
            reason: Reason::new("test").unwrap(),
        }
    }

    fn add_role(role: u64) -> Action {
        Action::AddRole {
            guild_id: Id::new(GUILD),
            user_id: Id::new(TARGET),
            role_id: Id::new(role),
            reason: Reason::new("test").unwrap(),
        }
    }

    fn suspect(verdict: &Preflight) -> bool {
        matches!(
            verdict,
            Preflight::Suspect(DiscordError::HierarchyViolation(_))
        )
    }

    fn nickname(user: u64) -> Action {
        Action::SetNickname {
            guild_id: Id::new(GUILD),
            user_id: Id::new(user),
            nickname: Some("new".into()),
            reason: Reason::new("test").unwrap(),
        }
    }

    #[test]
    fn a_higher_bot_role_may_moderate() {
        assert_eq!(
            preflight(&world(&[10], &[11]), &ban(TARGET)),
            Preflight::Pass
        );
    }

    #[test]
    fn a_lower_or_equal_bot_role_is_only_suspected_never_blocked() {
        assert!(suspect(&preflight(&world(&[13], &[11]), &ban(TARGET))));
        assert!(suspect(&preflight(&world(&[10], &[10]), &ban(TARGET))));
    }

    #[test]
    fn equal_positions_are_decided_by_the_older_role() {
        // Roles 11 and 12 share position 3; the smaller id outranks the larger.
        assert_eq!(
            preflight(&world(&[11], &[12]), &ban(TARGET)),
            Preflight::Pass
        );
        assert!(suspect(&preflight(&world(&[12], &[11]), &ban(TARGET))));
    }

    #[test]
    fn the_highest_of_several_roles_counts() {
        assert_eq!(
            preflight(&world(&[13, 10], &[11, 12]), &ban(TARGET)),
            Preflight::Pass
        );
        assert!(suspect(&preflight(
            &world(&[13, 11], &[10, 13]),
            &ban(TARGET)
        )));
    }

    #[test]
    fn members_without_roles_rank_as_everyone() {
        assert_eq!(preflight(&world(&[13], &[]), &ban(TARGET)), Preflight::Pass);
        assert!(suspect(&preflight(&world(&[], &[]), &ban(TARGET))));
    }

    #[test]
    fn the_owner_is_never_a_valid_target_and_an_owner_bot_is_exempt() {
        let mut fake = world(&[10], &[]);
        fake.members.insert(OWNER, vec![13]);
        assert!(matches!(
            preflight(&fake, &ban(OWNER)),
            Preflight::Reject(DiscordError::HierarchyViolation(_))
        ));

        let mut owner_bot = world(&[13], &[10]);
        owner_bot.owner = Some(BOT);
        assert_eq!(preflight(&owner_bot, &ban(TARGET)), Preflight::Pass);
    }

    #[test]
    fn the_bot_cannot_ban_itself_but_may_change_its_own_nickname() {
        assert!(matches!(
            preflight(&world(&[10], &[]), &ban(BOT)),
            Preflight::Reject(DiscordError::Invalid(_))
        ));
        assert_eq!(
            preflight(&world(&[10], &[]), &nickname(BOT)),
            Preflight::Pass
        );
        assert!(suspect(&preflight(&world(&[10], &[10]), &nickname(TARGET))));
    }

    #[test]
    fn unknown_cache_data_suspects_nothing() {
        let mut fake = world(&[10], &[11]);
        fake.members.remove(&TARGET);
        assert_eq!(preflight(&fake, &ban(TARGET)), Preflight::Pass);
        assert_eq!(preflight(&Fake::default(), &ban(TARGET)), Preflight::Pass);
        let mut unknown_role = world(&[10], &[99]);
        unknown_role.roles.remove(&99);
        assert_eq!(preflight(&unknown_role, &ban(TARGET)), Preflight::Pass);
    }

    #[test]
    fn assigning_a_role_needs_it_to_be_below_the_bot() {
        assert_eq!(
            preflight(&world(&[10], &[]), &add_role(11)),
            Preflight::Pass
        );
        assert!(suspect(&preflight(&world(&[11], &[]), &add_role(10))));
        assert!(suspect(&preflight(&world(&[11], &[]), &add_role(11))));
    }

    #[test]
    fn actions_outside_moderation_are_not_checked() {
        let action = Action::GetGuild {
            guild_id: Id::new(GUILD),
        };
        assert_eq!(preflight(&Fake::default(), &action), Preflight::Pass);
    }

    fn cached_role(id: u64) -> Role {
        serde_json::from_value(serde_json::json!({
            "id": id.to_string(), "name": "r", "color": 0, "colors": {
                "primary_color": 0, "secondary_color": null, "tertiary_color": null },
            "hoist": false, "managed": false, "mentionable": false,
            "permissions": "8", "position": 1, "flags": 0,
        }))
        .unwrap()
    }

    #[test]
    fn the_cache_lists_the_roles_of_a_guild_it_holds_and_nothing_for_one_it_does_not() {
        use twilight_model::gateway::payload::incoming::RoleCreate;
        let cache = Arc::new(InMemoryCache::new());
        for id in [11, 12] {
            cache.update(&RoleCreate {
                guild_id: Id::new(GUILD),
                role: cached_role(id),
            });
        }
        let view = InMemoryCacheView(cache);
        let mut ids: Vec<u64> = view
            .guild_roles(Id::new(GUILD))
            .expect("the cache holds them")
            .iter()
            .map(|role| role.id.get())
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, [11, 12]);
        assert!(view.guild_roles(Id::new(GUILD + 1)).is_none());
    }
}
