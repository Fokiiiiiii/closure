-- The statistics of a guild read its saved messages and cases by time. With no index on the guild
-- and the time, the first saved message of a guild was found by walking the time index of every
-- guild, and the daily counts read all of a guild's rows: on two million saved messages one guild's
-- statistics took 24 s and were cancelled by the statement timeout. Building the indexes may take
-- longer than that timeout on a large table, so it does not apply here.
SET LOCAL statement_timeout = 0;
CREATE INDEX saved_messages_guild_created ON saved_messages (guild_id, created_at);
CREATE INDEX cases_guild_created ON cases (guild_id, created_at);
