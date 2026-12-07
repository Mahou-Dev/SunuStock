-- Annulation Migration 16 : Recréation de `notification_channel` sans la valeur `'in_app'`.
-- Note PostgreSQL : `ALTER TYPE ... DROP VALUE` n'existe pas ; on recrée le type
-- après avoir retiré les éventuelles occurrences `'in_app'` (opération bloquée si des
-- notifications `'in_app'` subsistent encore en base).

DO $$
BEGIN
    IF EXISTS (
        SELECT 1
        FROM pg_enum e
        JOIN pg_type t ON t.oid = e.enumtypid
        WHERE t.typname = 'notification_channel'
          AND e.enumlabel = 'in_app'
    ) THEN
        IF EXISTS (
            SELECT 1 FROM notification_outbox WHERE channel::TEXT = 'in_app'
        ) THEN
            RAISE EXCEPTION 'Impossible de rétrograder notification_channel : des lignes in_app existent dans notification_outbox';
        END IF;

        CREATE TYPE notification_channel_v1 AS ENUM ('email', 'sms');

        ALTER TABLE alert_rules
            ALTER COLUMN channels TYPE notification_channel_v1[]
            USING (
                CASE
                    WHEN cardinality(array_remove(channels::TEXT[], 'in_app')) = 0
                        THEN ARRAY['email'::notification_channel_v1]
                    ELSE array_remove(channels::TEXT[], 'in_app')::notification_channel_v1[]
                END
            );

        ALTER TABLE notification_outbox
            ALTER COLUMN channel TYPE notification_channel_v1
            USING channel::TEXT::notification_channel_v1;

        DROP TYPE notification_channel;
        ALTER TYPE notification_channel_v1 RENAME TO notification_channel;
    END IF;
END
$$;
