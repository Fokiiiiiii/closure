use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use closure_core::action::Action;
use closure_core::links::{LinkChecker, LinkVerdict};
use closure_sdk::testing::{Harness, Message};

use crate::builder;

struct Fake {
    asked: AtomicUsize,
    down: bool,
}

#[async_trait]
impl LinkChecker for Fake {
    async fn check(&self, text: &str) -> Result<LinkVerdict, String> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        if self.down {
            return Err("down".into());
        }
        Ok(if text.contains("evil") {
            LinkVerdict::Unsafe("PHISHING".into())
        } else {
            LinkVerdict::Safe
        })
    }
}

fn harness(down: bool) -> (Harness, Arc<Fake>) {
    let fake = Arc::new(Fake {
        asked: AtomicUsize::new(0),
        down,
    });
    let harness = Harness::new(builder(fake.clone()).unwrap()).unwrap();
    harness.api().add_channel(
        closure_core::event::ChannelId::new(5),
        Some(closure_core::event::GuildId::new(1)),
    );
    harness
        .api()
        .set_guild_name(closure_core::event::GuildId::new(1), "server");
    (harness, fake)
}

fn removed(harness: &Harness) -> bool {
    harness
        .actions()
        .iter()
        .any(|a| matches!(a, Action::DeleteMessage { .. }))
}

#[tokio::test]
async fn a_message_with_a_flagged_link_is_removed_and_its_author_banned() {
    let (harness, _) = harness(false);
    harness
        .message(Message::new(7, 5).content("free nitro https://evil.example/x"))
        .await
        .unwrap();
    assert!(removed(&harness));
    assert!(harness.actions().iter().any(|a| matches!(
        a,
        Action::Ban { user_id, delete_message_seconds: 3600, .. } if user_id.get() == 7
    )));
}

fn punished(harness: &Harness) -> bool {
    harness
        .actions()
        .iter()
        .any(|a| matches!(a, Action::Ban { .. } | Action::Kick { .. }))
}

#[tokio::test]
async fn the_removal_is_a_case_like_any_other() {
    let (harness, _) = harness(false);
    harness
        .message(Message::new(7, 5).content("https://evil.example"))
        .await
        .unwrap();
    let case = harness.cases().get(1).await.unwrap().expect("a case");
    assert_eq!((case.kind.as_str(), case.target.get()), ("ban", 7));
    assert!(case.reason.as_deref().unwrap().contains("PHISHING"));
}

#[tokio::test]
async fn staff_and_listed_members_lose_only_the_message() {
    const MODERATOR: u64 = 301;
    const LISTED: u64 = 302;
    let role = |id: u64, permissions: u64| -> twilight_model::guild::Role {
        serde_json::from_value(serde_json::json!({
            "id": id.to_string(), "name": "r", "color": 0, "colors": {
                "primary_color": 0, "secondary_color": null, "tertiary_color": null },
            "hoist": false, "managed": false, "mentionable": false,
            "permissions": permissions.to_string(), "position": 1, "flags": 0,
        }))
        .unwrap()
    };
    for (author, roles, spared) in [
        (7, vec![MODERATOR], true),
        (7, vec![LISTED], true),
        (8, vec![], true),
        (7, vec![303], false),
    ] {
        let (harness, _) = harness(false);
        // 4: BAN_MEMBERS.
        harness.api().set_roles(
            closure_core::event::GuildId::new(1),
            vec![role(MODERATOR, 4), role(LISTED, 0), role(303, 0)],
        );
        harness.set_config(serde_json::json!({
            "exempt_users": ["8"], "exempt_roles": [LISTED.to_string()]
        }));
        harness
            .message(
                Message::new(author, 5)
                    .content("do not click https://evil.example")
                    .roles(roles.clone()),
            )
            .await
            .unwrap();
        assert!(removed(&harness));
        assert_eq!(punished(&harness), !spared, "{author} {roles:?}");
    }
}

#[tokio::test]
async fn kick_can_be_chosen_instead_of_a_ban() {
    let (harness, _) = harness(false);
    harness.set_config(serde_json::json!({"action": "kick"}));
    harness
        .message(Message::new(7, 5).content("https://evil.example"))
        .await
        .unwrap();
    assert!(removed(&harness));
    assert!(
        harness
            .actions()
            .iter()
            .any(|a| matches!(a, Action::Kick { user_id, .. } if user_id.get() == 7))
    );
    assert!(
        !harness
            .actions()
            .iter()
            .any(|a| matches!(a, Action::Ban { .. }))
    );
}

#[tokio::test]
async fn safe_links_text_without_links_and_bots_are_left_alone() {
    let (harness, fake) = harness(false);
    for message in [
        Message::new(7, 5).content("see https://example.com"),
        Message::new(7, 5).content("no links evil here"),
        Message::new(8, 5).content("https://evil.example").bot(),
    ] {
        harness.message(message).await.unwrap();
    }
    assert!(!removed(&harness));
    assert_eq!(fake.asked.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn an_answer_is_remembered_and_a_silent_service_removes_nothing() {
    let (harness, fake) = harness(false);
    for _ in 0..3 {
        harness
            .message(Message::new(7, 5).content("https://evil.example"))
            .await
            .unwrap();
    }
    assert_eq!(fake.asked.load(Ordering::Relaxed), 1);
    let (harness, _) = self::harness(true);
    harness
        .message(Message::new(7, 5).content("https://evil.example"))
        .await
        .unwrap();
    assert!(harness.actions().is_empty());
}

#[test]
fn both_catalogs_define_the_same_messages() {
    assert_eq!(
        closure_i18n::missing_keys(crate::EN, crate::JA).unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(
        closure_i18n::missing_keys(crate::JA, crate::EN).unwrap(),
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn a_link_far_into_a_long_message_is_checked_and_a_service_that_is_down_is_asked_once() {
    let (harness, fake) = harness(false);
    let safe: Vec<String> = (0..60)
        .map(|n| format!("https://ok{n}.example/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"))
        .collect();
    let text = format!("{} https://evil.example/x", safe.join(" "));
    harness
        .message(Message::new(7, 5).content(text))
        .await
        .unwrap();
    assert!(
        fake.asked.load(Ordering::Relaxed) > 1,
        "several questions, none cut in a link"
    );
    let (harness, fake) = self::harness(true);
    for _ in 0..5 {
        harness
            .message(Message::new(7, 5).content("https://evil.example"))
            .await
            .unwrap();
    }
    assert_eq!(
        fake.asked.load(Ordering::Relaxed),
        1,
        "after a failure it is left alone for a while"
    );
    assert!(!removed(&harness));
}

/// A service that takes a while to answer, and counts the questions.
struct Slow(AtomicUsize);

#[async_trait]
impl LinkChecker for Slow {
    async fn check(&self, _text: &str) -> Result<LinkVerdict, String> {
        self.0.fetch_add(1, Ordering::Relaxed);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        Ok(LinkVerdict::Unsafe("PHISHING".into()))
    }
}

#[tokio::test]
async fn a_link_posted_by_many_at_once_is_asked_about_once() {
    let slow = Arc::new(Slow(AtomicUsize::new(0)));
    let state = Arc::new(crate::State {
        checker: slow.clone(),
        seen: std::sync::Mutex::new(std::collections::HashMap::new()),
        down_until: std::sync::Mutex::new(None),
        asking: std::sync::Mutex::new(std::collections::HashMap::new()),
    });
    let mut all = tokio::task::JoinSet::new();
    for _ in 0..20 {
        let state = Arc::clone(&state);
        all.spawn(async move { state.threat("https://evil.example/x").await });
    }
    while let Some(answer) = all.join_next().await {
        assert_eq!(answer.unwrap().as_deref(), Some("PHISHING"));
    }
    assert_eq!(slow.0.load(Ordering::Relaxed), 1);
    assert!(
        state.asking.lock().unwrap().is_empty(),
        "nothing is left under way"
    );
}
