//! Removes the messages whose links are flagged as phishing or scams by an external service.
//!
//! The host gives the module the service ([`LinkChecker`]); the module only asks it about the
//! links of a message, remembers the answer for a few minutes, and acts on a flagged message. When
//! the service cannot be reached the message is left alone.
//!
//! What leaves the bot is the address of each link without its query and its fragment, which can
//! carry invitations and tokens; see `docs/phishing.md`. The staff and the members the server listed
//! are never punished, only their message goes: a warning that quotes a bad link must not cost the
//! server its staff, and a stolen account of theirs must not keep the link up.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use closure_core::action::Reason;
use closure_core::event::{Event, EventKind, MessageInfo};
use closure_core::links::{LinkChecker, LinkVerdict};
use closure_core::module::EventContext;
use closure_core::subscription::Flow;
use closure_sdk::punish::{self, Moderator, Punisher, Settings};
use closure_sdk::{
    Args, CaseSource, CoreError, Intents, ModuleBuilder, ModuleError, SdkModule, Subscription,
    staff, text,
};
use serde::Deserialize;
use serde_json::json;

#[cfg(test)]
const EN: &str = include_str!("../locales/en.ftl");
#[cfg(test)]
const JA: &str = include_str!("../locales/ja.ftl");
const REMEMBER: Duration = Duration::from_secs(600);
/// How many answers are remembered; past this the oldest half goes.
const MAX_REMEMBERED: usize = 2000;
const MAX_QUESTION: usize = 1500;
/// The most questions one message is asked about: the service is not asked about a wall of links
/// without end.
const MAX_QUESTIONS: usize = 4;
/// After the service fails to answer, it is not asked for this long: messages are left alone at
/// once instead of each waiting its turn on a service that is down.
const BACK_OFF: Duration = Duration::from_secs(15);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Punishment {
    #[default]
    Ban,
    Kick,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Config {
    action: Punishment,
    exempt_users: Vec<String>,
    exempt_roles: Vec<String>,
}

fn listed(list: &[String], id: u64) -> bool {
    list.iter().any(|text| text.parse() == Ok(id))
}

/// Whether the author is not to be punished: the staff, and whoever the server listed.
async fn exempt(ctx: &EventContext, config: &Config, message: &MessageInfo) -> bool {
    listed(&config.exempt_users, message.author.id.get())
        || message
            .author_roles
            .iter()
            .any(|role| listed(&config.exempt_roles, role.get()))
        || staff::is_staff(ctx, message.author.id, &message.author_roles).await
}

/// A banned member's messages of this long ago are removed too: a phishing account tends to post
/// the same link in several channels.
const BAN_CLEANUP_SECONDS: u32 = 3600;

/// The answer of one check: `None` when the service did not answer.
type Answer = Option<Option<String>>;

struct State {
    checker: Arc<dyn LinkChecker>,
    seen: Mutex<HashMap<String, (Instant, Option<String>)>>,
    down_until: Mutex<Option<Instant>>,
    /// The checks under way: a link posted by many at once, as in a raid, is asked about once and
    /// the others wait for that answer, so the service is not flooded into failing.
    asking: Mutex<HashMap<String, Arc<tokio::sync::OnceCell<Answer>>>>,
}

impl State {
    /// The kind of threat the service named, if it flagged the links; `None` for safe links and
    /// for a service that did not answer.
    async fn threat(&self, question: &str) -> Option<String> {
        let cell = Arc::clone(
            self.asking
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entry(question.to_owned())
                .or_default(),
        );
        let answer = cell.get_or_init(|| self.ask(question)).await.clone();
        let mut asking = self
            .asking
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if asking
            .get(question)
            .is_some_and(|under_way| Arc::ptr_eq(under_way, &cell))
        {
            asking.remove(question);
        }
        answer.flatten()
    }

    /// One question to the service, or its answer of the last minutes.
    async fn ask(&self, question: &str) -> Answer {
        let now = Instant::now();
        if let Some((at, kind)) = self
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(question)
            && now.duration_since(*at) < REMEMBER
        {
            return Some(kind.clone());
        }
        if self
            .down_until
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some_and(|until| now < until)
        {
            return None;
        }
        let kind = match self.checker.check(question).await {
            Ok(LinkVerdict::Safe) => None,
            Ok(LinkVerdict::Unsafe(kind)) => Some(kind),
            Err(error) => {
                tracing::warn!(%error, "the link check did not answer; the message is left alone");
                *self
                    .down_until
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(now + BACK_OFF);
                return None;
            }
        };
        let mut seen = self
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if seen.len() >= MAX_REMEMBERED {
            let mut times: Vec<Instant> = seen.values().map(|(at, _)| *at).collect();
            times.sort_unstable();
            let cut = times[times.len() / 2];
            seen.retain(|_, (at, _)| *at > cut);
        }
        seen.insert(question.to_owned(), (now, kind.clone()));
        Some(kind)
    }
}

/// The link as it is asked about: its scheme, host and path. A user name and a password in front of
/// the host, a query and a fragment stay here: they are not what the service judges by, and can hold
/// secrets of the server. If it is still too long, its path is cut and never its host (a cut in
/// front of the host asks about another address). A link whose host alone is too long is not asked
/// about.
fn shortened(link: &str) -> Option<String> {
    let link = if link.to_ascii_lowercase().starts_with("www.") {
        format!("http://{link}")
    } else {
        link.to_owned()
    };
    let mut parsed = url::Url::parse(&link).ok()?;
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);
    parsed.set_query(None);
    parsed.set_fragment(None);
    let whole = parsed.to_string();
    if whole.chars().count() <= MAX_QUESTION {
        return Some(whole);
    }
    let origin = parsed.origin().ascii_serialization();
    if origin.chars().count() >= MAX_QUESTION {
        return None;
    }
    let room = MAX_QUESTION - origin.chars().count();
    let path: String = parsed.path().chars().take(room).collect();
    Some(format!("{origin}{path}"))
}

/// The links of a message, as the texts the service is asked about: as many links as fit in one
/// question, never cut in the middle of a link.
fn questions(content: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for link in text::links(content)
        .into_iter()
        .filter_map(|l| shortened(&l.url))
    {
        match out.last_mut() {
            Some(last) if last.chars().count() + 1 + link.chars().count() <= MAX_QUESTION => {
                last.push(' ');
                last.push_str(&link);
            }
            _ => {
                if out.len() == MAX_QUESTIONS {
                    break;
                }
                out.push(link);
            }
        }
    }
    out
}

async fn on_message(
    state: Arc<State>,
    ctx: EventContext,
    event: Event,
) -> Result<Flow, ModuleError> {
    // An edit is checked as well: a link can be put in a message that was clean.
    let (Event::MessageCreated(message) | Event::MessageUpdated(message)) = &event else {
        return Ok(Flow::Continue);
    };
    if message.author.bot {
        return Ok(Flow::Continue);
    }
    let mut flagged = None;
    for question in questions(&message.content) {
        if let Some(kind) = state.threat(&question).await {
            flagged = Some(kind);
            break;
        }
    }
    let Some(kind) = flagged else {
        return Ok(Flow::Continue);
    };
    let config: Config = ctx.parse_config()?;
    let reason = ctx.t_in(
        ctx.locale,
        "phishing-reason",
        &Args::new().with("kind", kind),
    );
    if let Err(error) = ctx
        .api
        .delete_message(message.channel_id, message.id, Reason::truncated(&reason))
        .await
    {
        tracing::debug!(?error, guild = %ctx.guild_id, "could not remove a flagged message");
    }
    if exempt(&ctx, &config, message).await {
        return Ok(Flow::Continue);
    }
    // Through the punisher, so that the removal is a case and is in the log like any other.
    let settings = Settings {
        dm: false,
        ..Settings::default()
    };
    let punisher = Punisher::new(&ctx, Moderator::bot(&ctx, "phishing")?, settings)
        .source(CaseSource::Automod);
    let (target, reason) = (message.author.id, Some(reason));
    let result = match config.action {
        Punishment::Ban => punisher
            .ban(target, None, BAN_CLEANUP_SECONDS, reason)
            .await
            .map(drop),
        Punishment::Kick => punisher.kick(target, reason).await.map(drop),
    };
    if let Err(error) = result {
        tracing::warn!(?error, guild = %ctx.guild_id, "could not remove the author of a flagged link");
    }
    Ok(Flow::Continue)
}

pub fn builder(checker: Arc<dyn LinkChecker>) -> Result<ModuleBuilder, CoreError> {
    let state = Arc::new(State {
        checker,
        seen: Mutex::new(HashMap::new()),
        down_until: Mutex::new(None),
        asking: Mutex::new(HashMap::new()),
    });
    let snowflakes = |description: &str, widget: &str| {
        json!({
            "type": "array",
            "maxItems": 50,
            "items": { "type": "string", "pattern": "^[0-9]{1,20}$" },
            "description": description,
            "x-ui": { "level": "basic", "widget": widget }
        })
    };
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "action": {
                "type": "string",
                "enum": ["ban", "kick"],
                "description": "config-phishing-action",
                "x-ui": { "level": "basic" }
            },
            "exempt_users": snowflakes("config-phishing-exempt_users", "user"),
            "exempt_roles": snowflakes("config-phishing-exempt_roles", "role")
        }
    });
    Ok(punish::jobs(
        ModuleBuilder::new("phishing", "Phishing", env!("CARGO_PKG_VERSION"))?
            .capability(closure_sdk::Capability::ManageMessages)
            .capability(closure_sdk::Capability::BanMembers)
            .capability(closure_sdk::Capability::KickMembers)
            .capability(closure_sdk::Capability::ReadBans)
            .capability(closure_sdk::Capability::ReadGuild)
            .capability(closure_sdk::Capability::SendMessages)
            .capability(closure_sdk::Capability::Cases)
            .capability(closure_sdk::Capability::Storage)
            .capability(closure_sdk::Capability::Schedule)
            .intents(Intents::GUILD_MESSAGES | Intents::MESSAGE_CONTENT)
            .config(
                schema,
                json!({"action": "ban", "exempt_users": [], "exempt_roles": []}),
            )
            .on(Subscription::new(EventKind::MessageCreated), {
                let state = state.clone();
                move |ctx, event| on_message(state.clone(), ctx, event)
            })
            .on(Subscription::new(EventKind::MessageUpdated), {
                let state = state.clone();
                move |ctx, event| on_message(state.clone(), ctx, event)
            })
            .catalogs(closure_core::catalogs!())
            .enabled_by_default(),
    ))
}

pub fn module(checker: Arc<dyn LinkChecker>) -> Result<SdkModule, CoreError> {
    builder(checker)?.build()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod question_tests {
    use super::*;

    #[test]
    fn a_long_user_name_in_front_of_the_host_does_not_hide_the_host() {
        let link = format!("https://{}@evil.example/login", "a".repeat(2_000));
        let asked = shortened(&link).unwrap();
        assert!(asked.contains("evil.example"), "{asked}");
        assert!(!asked.contains("aaaa"));
        assert!(asked.chars().count() <= MAX_QUESTION);
    }

    #[test]
    fn a_long_path_is_cut_and_the_host_stays() {
        let link = format!("https://evil.example/{}", "p".repeat(3_000));
        let asked = shortened(&link).unwrap();
        assert!(asked.starts_with("https://evil.example/"), "{asked}");
        assert_eq!(asked.chars().count(), MAX_QUESTION);
    }

    #[test]
    fn what_can_hold_a_secret_is_not_sent() {
        for link in [
            "https://example.com/a?invite=secret",
            "https://example.com/a#secret",
            "https://name:secret@example.com/a?b=c#d",
        ] {
            assert_eq!(shortened(link).as_deref(), Some("https://example.com/a"));
        }
        assert_eq!(
            shortened("www.example.com/a").as_deref(),
            Some("http://www.example.com/a")
        );
    }
}
