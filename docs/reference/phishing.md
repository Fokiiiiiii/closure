# Phishing (`phishing`)

Bans or kicks members who post links an external service flags as phishing or scams, and removes the message. The address of each link, without its query, is sent to that service (anti-fish.bitflow.dev).

- Version: 0.1.0
- Enabled by default: yes

## Capabilities

- `send_messages`
- `manage_messages`
- `read_guild`
- `read_bans`
- `kick_members`
- `ban_members`
- `respond_to_interactions`
- `storage`
- `schedule`
- `cases`

## Permissions

This module declares no permissions.

## Commands

This module declares no commands.

## Configuration

Set under `modules.phishing.config` in a server's configuration; see [configuration](../configuration.md).

| Key | Type | Default | Widget | Description |
|---|---|---|---|---|
| `action` | string | `"ban"` | - | What happens to the member who posts such a link: ban (with their last hour of messages removed) or kick. |
| `exempt_roles` | array | `[]` | role | Roles whose members are never punished. Their message is removed all the same. |
| `exempt_users` | array | `[]` | user | Accounts that are never punished. The owner, the bot and anyone with moderator powers are never punished. Their message is removed all the same. |
| `replies` | string | - | - | Who sees the replies of the module's commands: "private" only the user who used the command, "public" everyone in the channel. Unset: as the module chose. |
| `texts` | any | - | entries | Replaces the module's texts by message id; {name} is filled in with the argument name. An empty or non-text value keeps the default. |

Default configuration:

```json
{
  "action": "ban",
  "exempt_roles": [],
  "exempt_users": []
}
```
