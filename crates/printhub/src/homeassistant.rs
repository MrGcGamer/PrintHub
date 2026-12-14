//! Tells Home Assistant about the failure detector over its MQTT broker. Discovery configs are
//! retained, so the entities appear without any YAML and survive a Home Assistant restart.

use std::time::Duration;

use rumqttc::{AsyncClient, Event, LastWill, MqttOptions, Packet, QoS};
use serde_json::{Value, json};

use crate::{app::AppState, detector::DetectorStatus, integrations::Settings};

const AVAILABILITY: &str = "printhub/availability";
const FAILING: &str = "printhub/print_failing";
const FAILING_ATTRIBUTES: &str = "printhub/print_failing/attributes";
const REACHABLE: &str = "printhub/model_reachable";
const LAST_CHECK: &str = "printhub/last_check";
const FRAME: &str = "printhub/flagged_frame";
const RETRY: Duration = Duration::from_secs(10);
/// A camera frame is a few hundred kB; the default limit is 10 kB.
const MAX_OUTGOING: usize = 8 * 1024 * 1024;

pub async fn run(state: AppState) {
    let mut settings = state.integrations.subscribe();
    loop {
        let s = settings.borrow_and_update().clone();
        // Only a different broker reconnects: a reconnect makes the entities unavailable for a
        // moment, and an automation waiting for "on" would fire again for a standing alert.
        let other_broker = |new: &Settings| {
            (
                &new.mqtt_host,
                new.mqtt_port,
                &new.mqtt_username,
                &new.mqtt_password,
            ) != (
                &s.mqtt_host,
                s.mqtt_port,
                &s.mqtt_username,
                &s.mqtt_password,
            )
        };
        if !s.mqtt_host.is_empty() {
            tokio::select! {
                err = session(&state, &s) => {
                    tracing::warn!(%err, "Home Assistant MQTT link dropped");
                    tokio::time::sleep(RETRY).await;
                    continue;
                }
                closed = async { settings.wait_for(other_broker).await.is_err() } => if closed { return },
            }
        } else if settings.wait_for(other_broker).await.is_err() {
            return;
        }
    }
}

/// Runs one broker connection until it fails, returning why.
async fn session(state: &AppState, s: &Settings) -> String {
    let mut options = MqttOptions::new(
        format!("printhub-{}", std::process::id()),
        &s.mqtt_host,
        s.mqtt_port,
    );
    options.set_keep_alive(Duration::from_secs(30));
    options.set_max_packet_size(64 * 1024, MAX_OUTGOING);
    options.set_last_will(LastWill::new(
        AVAILABILITY,
        "offline",
        QoS::AtLeastOnce,
        true,
    ));
    if !s.mqtt_username.is_empty() {
        options.set_credentials(&s.mqtt_username, &s.mqtt_password);
    }
    let (client, mut events) = AsyncClient::new(options, 64);
    let mut detector = state.detector.subscribe();
    let mut connected = false;
    let mut frame_sent = None;
    loop {
        tokio::select! {
            event = events.poll() => match event {
                Ok(Event::Incoming(Packet::ConnAck(_))) => {
                    tracing::info!(host = %s.mqtt_host, "connected to Home Assistant's broker");
                    connected = true;
                    frame_sent = None;
                    for (topic, config) in discovery() {
                        publish(&client, &topic, config.to_string());
                    }
                    publish(&client, AVAILABILITY, "online");
                    let status = detector.borrow_and_update().clone();
                    publish_status(&client, &status, &mut frame_sent);
                }
                Ok(_) => {}
                Err(err) => return err.to_string(),
            },
            changed = detector.changed(), if connected => {
                if changed.is_err() {
                    return "detector stopped".into();
                }
                let status = detector.borrow_and_update().clone();
                publish_status(&client, &status, &mut frame_sent);
            }
        }
    }
}

/// Queued without waiting: the event loop that sends it is the caller's own.
fn publish(client: &AsyncClient, topic: &str, payload: impl Into<Vec<u8>>) {
    if let Err(err) = client.try_publish(topic, QoS::AtLeastOnce, true, payload) {
        tracing::warn!(%err, topic, "publishing to Home Assistant failed");
    }
}

fn publish_status(client: &AsyncClient, status: &DetectorStatus, frame_sent: &mut Option<i64>) {
    let on_off = |on: bool| if on { "ON" } else { "OFF" };
    publish(client, FAILING, on_off(status.alert.is_some()));
    let attributes = status.alert.as_ref().map_or(json!({}), |alert| {
        json!({
            "job": alert.job_name,
            "owner": alert.owner,
            "reason": alert.reason,
            "job_id": alert.job_id,
        })
    });
    publish(client, FAILING_ATTRIBUTES, attributes.to_string());
    if let Some(reachable) = status.reachable {
        publish(client, REACHABLE, on_off(reachable));
    }
    if let Some(at) = status
        .last_check
        .and_then(|at| jiff::Timestamp::from_second(at).ok())
    {
        publish(client, LAST_CHECK, at.to_string());
    }
    if let Some(alert) = &status.alert
        && *frame_sent != Some(alert.at)
    {
        publish(client, FRAME, alert.frame.to_vec());
        *frame_sent = Some(alert.at);
    }
}

fn discovery() -> Vec<(String, Value)> {
    let device = json!({"identifiers": ["printhub"], "name": "PrintHub"});
    let entity = |component: &str, id: &str, mut config: Value| {
        let unique = format!("printhub_{id}");
        config["default_entity_id"] = json!(format!("{component}.{unique}"));
        config["unique_id"] = json!(unique);
        config["availability_topic"] = json!(AVAILABILITY);
        config["device"] = device.clone();
        (format!("homeassistant/{component}/{unique}/config"), config)
    };
    vec![
        entity(
            "binary_sensor",
            "print_failing",
            json!({
                "name": "Print failing",
                "device_class": "problem",
                "state_topic": FAILING,
                "json_attributes_topic": FAILING_ATTRIBUTES,
            }),
        ),
        entity(
            "image",
            "flagged_frame",
            json!({
                "name": "Flagged frame",
                "image_topic": FRAME,
                "content_type": "image/jpeg",
            }),
        ),
        entity(
            "binary_sensor",
            "model_reachable",
            json!({
                "name": "AI model reachable",
                "device_class": "connectivity",
                "entity_category": "diagnostic",
                "state_topic": REACHABLE,
            }),
        ),
        entity(
            "sensor",
            "last_check",
            json!({
                "name": "Last failure check",
                "device_class": "timestamp",
                "entity_category": "diagnostic",
                "state_topic": LAST_CHECK,
            }),
        ),
    ]
}
