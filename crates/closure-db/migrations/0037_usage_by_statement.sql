-- The usage rows of 0014 and 0016 were kept by a trigger for each row. A statement that deletes
-- many entries of one guild then updated the same usage row once for every entry, and each update
-- walked the versions the earlier ones left: the hourly purge of 40,000 expired entries took 10 s
-- and was cancelled by the statement timeout, every hour from then on. The deletions are now
-- counted once per statement, a guild at a time and in a fixed order so that two purges cannot
-- deadlock on the usage rows.

DROP TRIGGER module_kv_usage_delete ON module_kv;

CREATE FUNCTION module_kv_usage_deleted() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    gone RECORD;
BEGIN
    FOR gone IN
        SELECT module, guild_id, count(*) AS entries FROM deleted
        GROUP BY module, guild_id ORDER BY module, guild_id
    LOOP
        UPDATE module_kv_usage SET entries = GREATEST(entries - gone.entries, 0)
        WHERE module = gone.module AND guild_id = gone.guild_id;
    END LOOP;
    RETURN NULL;
END
$$;

CREATE TRIGGER module_kv_usage_delete AFTER DELETE ON module_kv
REFERENCING OLD TABLE AS deleted
FOR EACH STATEMENT EXECUTE FUNCTION module_kv_usage_deleted();

DROP TRIGGER message_files_usage ON message_files;

CREATE FUNCTION message_file_usage_add(gid BIGINT, delta BIGINT) RETURNS void LANGUAGE sql AS $$
    INSERT INTO message_file_usage (guild_id, bytes) VALUES (gid, GREATEST(delta, 0))
    ON CONFLICT (guild_id) DO UPDATE SET bytes = GREATEST(message_file_usage.bytes + delta, 0);
$$;

-- A trigger with transition tables answers one kind of statement, so each kind has its own.
CREATE FUNCTION message_file_usage_inserted() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    change RECORD;
BEGIN
    FOR change IN
        SELECT guild_id, sum(COALESCE(octet_length(data), 0))::BIGINT AS delta FROM added
        GROUP BY guild_id ORDER BY guild_id
    LOOP
        IF change.delta <> 0 THEN
            PERFORM message_file_usage_add(change.guild_id, change.delta);
        END IF;
    END LOOP;
    RETURN NULL;
END
$$;

CREATE FUNCTION message_file_usage_updated() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    change RECORD;
BEGIN
    FOR change IN
        SELECT guild_id, sum(delta)::BIGINT AS delta FROM (
            SELECT guild_id, COALESCE(octet_length(data), 0)::BIGINT AS delta FROM added
            UNION ALL
            SELECT guild_id, -COALESCE(octet_length(data), 0)::BIGINT FROM removed
        ) AS changes
        GROUP BY guild_id ORDER BY guild_id
    LOOP
        IF change.delta <> 0 THEN
            PERFORM message_file_usage_add(change.guild_id, change.delta);
        END IF;
    END LOOP;
    RETURN NULL;
END
$$;

CREATE FUNCTION message_file_usage_deleted() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    change RECORD;
BEGIN
    FOR change IN
        SELECT guild_id, -sum(COALESCE(octet_length(data), 0))::BIGINT AS delta FROM removed
        GROUP BY guild_id ORDER BY guild_id
    LOOP
        IF change.delta <> 0 THEN
            PERFORM message_file_usage_add(change.guild_id, change.delta);
        END IF;
    END LOOP;
    RETURN NULL;
END
$$;

CREATE TRIGGER message_files_usage_insert AFTER INSERT ON message_files
REFERENCING NEW TABLE AS added
FOR EACH STATEMENT EXECUTE FUNCTION message_file_usage_inserted();
CREATE TRIGGER message_files_usage_update AFTER UPDATE ON message_files
REFERENCING OLD TABLE AS removed NEW TABLE AS added
FOR EACH STATEMENT EXECUTE FUNCTION message_file_usage_updated();
CREATE TRIGGER message_files_usage_delete AFTER DELETE ON message_files
REFERENCING OLD TABLE AS removed
FOR EACH STATEMENT EXECUTE FUNCTION message_file_usage_deleted();

DROP FUNCTION message_file_usage_apply();
