-- Home Assistant and failure-detection settings, edited on the admin Integrations page. One
-- row; an empty host turns that part off. Secrets are stored as entered, like the rest of the
-- database under DATA_DIR.
CREATE TABLE integration_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    mqtt_host TEXT NOT NULL DEFAULT '',
    mqtt_port INTEGER NOT NULL DEFAULT 1883,
    mqtt_username TEXT NOT NULL DEFAULT '',
    mqtt_password TEXT NOT NULL DEFAULT '',
    -- Empty: the model is reached directly, without an SSH tunnel.
    ssh_host TEXT NOT NULL DEFAULT '',
    ssh_port INTEGER NOT NULL DEFAULT 22,
    ssh_user TEXT NOT NULL DEFAULT '',
    model_host TEXT NOT NULL DEFAULT '',
    model_port INTEGER NOT NULL DEFAULT 8000,
    model_api_key TEXT NOT NULL DEFAULT '',
    model_name TEXT NOT NULL DEFAULT '',
    detect_enabled INTEGER NOT NULL DEFAULT 0,
    interval_secs INTEGER NOT NULL DEFAULT 300,
    recheck_secs INTEGER NOT NULL DEFAULT 30,
    confirm_count INTEGER NOT NULL DEFAULT 2,
    auto_pause INTEGER NOT NULL DEFAULT 0
) STRICT;

INSERT INTO integration_settings (id) VALUES (1);
