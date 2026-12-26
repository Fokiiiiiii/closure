module-description = Bans or kicks members who post links an external service flags as phishing or scams, and removes the message. The address of each link, without its query, is sent to that service (anti-fish.bitflow.dev).
config-phishing-action = What happens to the member who posts such a link: ban (with their last hour of messages removed) or kick.
config-phishing-exempt_users = Accounts that are never punished. The owner, the bot and anyone with moderator powers are never punished. Their message is removed all the same.
config-phishing-exempt_roles = Roles whose members are never punished. Their message is removed all the same.
phishing-reason = A link was flagged as { $kind }
