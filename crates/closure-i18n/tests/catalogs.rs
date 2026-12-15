//! Every catalog of the workspace speaks every language fully, and what Discord publishes from it
//! (command names and descriptions) is within Discord's limits in each language.
//! A translation Discord would refuse is dropped with only a log line, so it is looked for here.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use closure_core::locale::Locale;

/// The workspace's catalogs: (where, language) -> Fluent source.
fn catalogs() -> BTreeMap<(String, Locale), String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let mut found = BTreeMap::new();
    let Ok(entries) = fs::read_dir(&crates) else {
        return found;
    };
    for entry in entries.flatten() {
        let locales = entry.path().join("locales");
        if !locales.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        for locale in Locale::ALL {
            // Modules keep `locales/<tag>.ftl`; the shared catalog keeps `locales/<tag>/core.ftl`.
            let candidates: [PathBuf; 2] = [
                locales.join(format!("{}.ftl", locale.tag())),
                locales.join(locale.tag()).join("core.ftl"),
            ];
            let source = candidates
                .iter()
                .find_map(|path| fs::read_to_string(path).ok())
                .unwrap_or_default();
            found.insert((name.clone(), locale), source);
        }
    }
    found
}

/// Each message (`id`) and attribute (`id.attribute`) with its text, multi-line values joined.
fn entries(source: &str) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut current_message: Option<String> = None;
    let mut current_key: Option<String> = None;
    for line in source.lines() {
        if line.trim_start().starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let indented = line.starts_with(char::is_whitespace);
        if let Some((head, value)) = line.split_once('=') {
            let name = head.trim();
            if !indented && is_identifier(name) {
                out.insert(name.to_owned(), value.trim().to_owned());
                current_message = Some(name.to_owned());
                current_key.clone_from(&current_message);
                continue;
            }
            if indented
                && let Some(attribute) = name.strip_prefix('.')
                && is_identifier(attribute)
                && let Some(message) = &current_message
            {
                let key = format!("{message}.{attribute}");
                out.insert(key.clone(), value.trim().to_owned());
                current_key = Some(key);
                continue;
            }
        }
        if indented && let Some(key) = &current_key {
            let text = out.entry(key.clone()).or_default();
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(line.trim());
        }
    }
    out
}

fn is_identifier(text: &str) -> bool {
    let text = text.strip_prefix('-').unwrap_or(text);
    text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[test]
fn the_catalogs_are_found() {
    let catalogs = catalogs();
    for name in [
        "closure-i18n",
        "closure-mod-moderation",
        "closure-mod-utility",
    ] {
        assert!(
            catalogs.contains_key(&(name.to_owned(), Locale::DEFAULT)),
            "{name}"
        );
    }
}

#[test]
fn every_language_has_every_message_of_the_default_one() {
    let catalogs = catalogs();
    let mut problems = Vec::new();
    for ((name, locale), source) in &catalogs {
        if *locale == Locale::DEFAULT {
            continue;
        }
        let reference: BTreeSet<String> = entries(&catalogs[&(name.clone(), Locale::DEFAULT)])
            .into_keys()
            .collect();
        let keys: BTreeSet<String> = entries(source).into_keys().collect();
        let missing: Vec<_> = reference.difference(&keys).collect();
        let extra: Vec<_> = keys.difference(&reference).collect();
        if !missing.is_empty() || !extra.is_empty() {
            problems.push(format!(
                "{name} ({locale}): missing {missing:?}, unknown {extra:?}"
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn command_texts_fit_discord_in_every_language() {
    let mut problems = Vec::new();
    for ((name, locale), source) in catalogs() {
        for (key, text) in entries(&source) {
            let length = text.chars().count();
            let slash_name = ["command-", "subcommand-", "group-", "option-"]
                .iter()
                .any(|prefix| key.starts_with(prefix))
                && !key.contains('.')
                // Context-menu names (`command-Info`) may have capitals and spaces.
                && key.chars().all(|c| !c.is_ascii_uppercase());
            if slash_name
                && !((1..=32).contains(&length)
                    && text == text.to_lowercase()
                    && text
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '-' || c == '_'))
            {
                problems.push(format!("{name} ({locale}) {key}: name `{text}`"));
            }
            let description = key.ends_with(".description")
                && ["command-", "subcommand-", "group-", "option-"]
                    .iter()
                    .any(|prefix| key.starts_with(prefix));
            if (description || key.starts_with("choice-")) && !(1..=100).contains(&length) {
                problems.push(format!("{name} ({locale}) {key}: {length} characters"));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
