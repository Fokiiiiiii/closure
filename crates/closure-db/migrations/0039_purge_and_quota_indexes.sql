-- Built on tables that may already be large: the build gets all the time it needs.
SET LOCAL statement_timeout = 0;

-- A new counter first counts the module's counters in the guild. Without this the count walks
-- every minute row of every counter too (up to a week of them), while it holds the guild's lock.
CREATE INDEX module_counters_totals ON module_counters (module, guild_id) WHERE bucket = 0;

-- The daily purges of jobs given up on and of old join and leave counts read the whole table
-- without these.
CREATE INDEX scheduled_jobs_failed ON scheduled_jobs (updated_at) WHERE state = 'failed';
CREATE INDEX guild_member_activity_hour ON guild_member_activity (hour);
