//! Who is staff, and which roles make somebody staff: a module that punishes by itself leaves the
//! staff alone, and one that hands out roles by itself keeps the powerful ones back.

use closure_core::action::{Action, Outcome};
use closure_core::error::DiscordError;
use closure_core::event::{RoleId, UserId};
use closure_core::module::EventContext;
use closure_core::permission::{Actor, Level};
use twilight_model::guild::{Permissions, Role};

/// The powers that make a role a moderator's.
pub const POWERS: Permissions = Permissions::ADMINISTRATOR
    .union(Permissions::MANAGE_GUILD)
    .union(Permissions::MANAGE_ROLES)
    .union(Permissions::MANAGE_CHANNELS)
    .union(Permissions::MANAGE_WEBHOOKS)
    .union(Permissions::BAN_MEMBERS)
    .union(Permissions::KICK_MEMBERS)
    .union(Permissions::MODERATE_MEMBERS)
    .union(Permissions::MANAGE_MESSAGES);

async fn guild_roles(ctx: &EventContext) -> Result<Vec<Role>, DiscordError> {
    match ctx
        .api
        .execute(Action::ListRoles {
            guild_id: ctx.guild_id,
        })
        .await?
    {
        Outcome::Roles(roles) => Ok(roles),
        _ => Err(DiscordError::Fatal(
            "unexpected outcome for list_roles".into(),
        )),
    }
}

/// Whether `role` carries one of [`POWERS`]; `None` when the server has no such role.
///
/// # Errors
/// The roles of the server cannot be read: nothing should be handed out on a guess then.
pub async fn is_powerful_role(
    ctx: &EventContext,
    role: RoleId,
) -> Result<Option<bool>, DiscordError> {
    Ok(guild_roles(ctx)
        .await?
        .iter()
        .find(|known| known.id == role)
        .map(|known| known.permissions.intersects(POWERS)))
}

/// Those of `roles` that carry one of [`POWERS`], and those the server does not have.
///
/// # Errors
/// The roles of the server cannot be read.
pub async fn powerful_roles(
    ctx: &EventContext,
    roles: &[RoleId],
) -> Result<Vec<RoleId>, DiscordError> {
    let known = guild_roles(ctx).await?;
    Ok(roles
        .iter()
        .copied()
        .filter(|role| {
            known
                .iter()
                .find(|known| known.id == *role)
                .is_none_or(|known| known.permissions.intersects(POWERS))
        })
        .collect())
}

/// Whether the member is one of the staff: the bot, the owner, a moderator by the server's own
/// settings, or the holder of a role with one of [`POWERS`]. When that cannot be told the answer is
/// yes: nobody is punished on a guess.
pub async fn is_staff(ctx: &EventContext, user: UserId, roles: &[RoleId]) -> bool {
    if Some(user) == ctx.bot() {
        return true;
    }
    // A moderator by the server's own settings has no power of Discord's to show for it.
    let actor = Actor {
        user,
        roles: roles.to_vec(),
        administrator: false,
        owner: false,
    };
    if ctx.permissions().level_of(&actor) >= Level::MODERATOR {
        return true;
    }
    // The host usually knows the owner already: asking Discord for every post of a raid would
    // spend the guild's rate limit, and a refused ask spares the poster.
    let owner = match ctx.api.guild_owner().await {
        Ok(Some(owner)) => owner,
        _ => match ctx.api.get_guild(ctx.guild_id).await {
            Ok(guild) => guild.owner_id,
            Err(_) => return true,
        },
    };
    if owner == user {
        return true;
    }
    // Without a role, no role of Discord's can make the poster staff: a raider's fresh account
    // needs no list of the guild's roles.
    if roles.is_empty() {
        return false;
    }
    guild_roles(ctx).await.map_or(true, |known| {
        known
            .iter()
            .filter(|role| roles.contains(&role.id))
            .any(|role| role.permissions.intersects(POWERS))
    })
}
