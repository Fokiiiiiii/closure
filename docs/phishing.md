# Phishing module

The `phishing` module asks an outside service about the links members post, removes a message with
a link the service flags, and bans or kicks its author. It is enabled by default.

## What leaves the bot

The links are checked by [AntiFish](https://anti-fish.bitflow.dev), a service that closure does not
run. In every server where the module is enabled, the address of each link a member posts is sent to
it, from every channel the bot can read: the scheme, the host and the path. A user name, a password,
the query (`?...`) and the fragment (`#...`) are taken off first. Nothing else is sent: not the
message, its author, the channel or the server. To send nothing, turn the module off:

```yaml
modules:
  phishing:
    enabled: false
```

When the service does not answer, the message is left alone.

## Who is punished

```yaml
modules:
  phishing:
    config:
      action: ban          # or kick
      exempt_users: ["123456789012345678"]
      exempt_roles: ["223456789012345678"]
```

The bot, the owner, anyone with a moderator's powers (in Discord or by closure's own permissions)
and the members listed in `exempt_users` and `exempt_roles` are never punished. Their message is
removed all the same. Every ban and kick is a case and is posted to the moderation log.
