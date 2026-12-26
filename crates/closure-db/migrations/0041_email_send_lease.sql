-- When the last try at sending the verification mail began: only one is on its way at a time, and a
-- try that failed is not repeated at once.
ALTER TABLE ticket_notification_preferences
    ADD COLUMN email_send_started_at TIMESTAMPTZ;
