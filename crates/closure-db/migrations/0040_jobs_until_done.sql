-- A job that must not be given up on: the end of a timed punishment, or of a timed channel change.
-- Given up on after a few minutes of refusals, it left a one-day ban standing for ever.
ALTER TABLE scheduled_jobs ADD COLUMN until_done BOOLEAN NOT NULL DEFAULT FALSE;

-- The ones already waiting were scheduled by an earlier version. Those given up on are left alone.
UPDATE scheduled_jobs SET until_done = TRUE
WHERE state = 'pending'
  AND name IN ('unban', 'untimeout', 'vc_unmute', 'channel_restore_lock', 'channel_restore_slowmode');
