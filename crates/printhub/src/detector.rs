//! Watches the running print for failure: shows a vision model the camera frame and the job's
//! preview, and raises an alert after enough consecutive "failing" verdicts.

use std::time::{Duration, Instant};

use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};

use tokio::sync::Mutex;

use crate::{
    accounts::User,
    app::AppState,
    camera::{CameraError, CameraHub},
    camera_view,
    cc2::{LinkState, PrinterSnapshot, model::MachineState},
    integrations::Settings,
    jobs::{self, Job, JobError, JobState},
    preview,
    printer::PrinterLink,
    store, tunnel,
};

/// How often the detector looks again while there is nothing to check.
const IDLE_POLL: Duration = Duration::from_secs(30);
/// How often the model server is probed while no check runs.
const PROBE_INTERVAL: Duration = Duration::from_secs(15 * 60);
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
/// The first layers show little more than an empty bed.
const MIN_LAYER: i64 = 2;
/// The user's Mac generated about 6 tokens a second with reasoning on (2026-12-14), so
/// `MAX_TOKENS` alone takes some 330 s.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(360);
const MAX_TOKENS: u32 = 2048;
/// The most reasoning the settings allow, leaving `MAX_TOKENS` room for the answer.
pub const MAX_THINKING: u32 = 1536;
/// How long the camera gets to adjust its exposure after the light comes on (said by the user;
/// not measured).
pub const LIGHT_WARMUP: Duration = Duration::from_secs(12);
const FRAME_TIMEOUT: Duration = Duration::from_secs(10);

/// One picture at a time: otherwise a second check could take its picture just after the first
/// switched the light back off.
static LIGHTING: Mutex<()> = Mutex::const_new(());

// The Mac spends nearly all of a check generating reasoning, so the prompts settle up front what
// it would otherwise deliberate over (which differences don't count) and ask for a quick call.
const FAILURES: &str = "The print head, a grey box with a round fan and a dark nozzle under it, \
often sits right above the part and hides some of it; it is never part of the print. The print \
has failed only if you clearly see one of: spaghetti (loose, \
tangled strands of filament), the part detached, moved or knocked over, an end or corner of the \
part lifted off the bed (a visible gap under it), a large blob of plastic on the nozzle, or \
printing into mid-air. Decide at a glance; do not describe the images or \
weigh every detail. Answer with JSON only: {\"failing\": true or false, \"reason\": \"at most \
ten words\"}";

/// With `camera_view`'s two pictures.
const CAMERA_PROMPT: &str = "You are watching a 3D printer (FDM) through its chamber camera. \
Image 1 is the camera's view, cropped around the part. Image 2 is a drawing from the same camera \
position of what should be on the bed now: the layers printed so far, supports lighter. Compare \
shapes only: colour, lighting, texture, the nozzle and the surroundings always differ and do not \
matter.";

/// When the camera view cannot be drawn: the whole frame and, with a job, the queue's preview.
const PROMPT: &str = "You are watching a 3D printer (FDM) through its camera. Image 1 is the \
camera's view of a print in progress, so the part is only partly printed. Image 2, if present, \
is a render of the finished part, for its shape, without supports. Partial progress, supports, \
brims and purge lines are normal.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Fine(String),
    Failing(String),
    /// The model answered, but not with a verdict.
    Unclear(String),
    Unreachable(String),
    NoFrame(String),
}

impl Verdict {
    pub fn describe(&self) -> String {
        match self {
            Self::Fine(reason) => format!("Looks fine: {reason}"),
            Self::Failing(reason) => format!("Failing: {reason}"),
            Self::Unclear(text) => format!("No verdict in the answer: {text}"),
            Self::Unreachable(err) => format!("Model unreachable: {err}"),
            Self::NoFrame(err) => format!("No camera frame: {err}"),
        }
    }

    /// Whether the model server answered; `None` when it was not asked.
    pub fn reached(&self) -> Option<bool> {
        match self {
            Self::Fine(_) | Self::Failing(_) | Self::Unclear(_) => Some(true),
            Self::Unreachable(_) => Some(false),
            Self::NoFrame(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub job_id: i64,
    pub job_name: String,
    pub owner_id: Option<i64>,
    pub owner: String,
    pub reason: String,
    pub frame: Bytes,
    pub at: i64,
}

impl Alert {
    /// Whoever may pause the print may call its alert a false alarm. `control_any` is whether
    /// `user` holds `Permission::ControlPrint`, as every admin does.
    pub fn dismissable_by(&self, user: &User, control_any: bool) -> bool {
        control_any || self.owner_id == Some(user.id)
    }
}

/// What the dashboard and Home Assistant show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetectorStatus {
    /// `None` until the model was first asked.
    pub reachable: Option<bool>,
    pub last_check: Option<i64>,
    pub last_result: String,
    /// Consecutive "failing" verdicts, for this job.
    pub streak: (i64, u32),
    /// Latched until the print ends or somebody calls it a false alarm.
    pub alert: Option<Alert>,
    /// The admin page's last *Test the model now*: when it started, and its result once in.
    pub last_test: Option<(i64, Option<String>)>,
    /// What the model server listed when last asked, for choosing the model.
    pub models: Vec<String>,
}

/// The streak after `verdict`, whether that raises the alert, and when to look next.
pub fn next(streak: u32, verdict: &Verdict, s: &Settings) -> (u32, bool, Duration) {
    let streak = match verdict {
        Verdict::Fine(_) => 0,
        Verdict::Failing(_) => streak + 1,
        _ => streak,
    };
    let alert = matches!(verdict, Verdict::Failing(_)) && streak >= s.confirm_count;
    let delay = if streak > 0 { s.recheck } else { s.interval };
    (streak, alert, delay)
}

/// Reads `{"failing": …, "reason": …}` out of the model's reply, after any reasoning it shows.
pub fn parse_verdict(reply: &str) -> Verdict {
    #[derive(Deserialize)]
    struct Answer {
        failing: bool,
        #[serde(default)]
        reason: String,
    }
    let text = reply
        .rfind("</think>")
        .map_or(reply, |end| &reply[end + "</think>".len()..]);
    let answer = match (text.find('{'), text.rfind('}')) {
        (Some(start), Some(end)) if start < end => {
            serde_json::from_str::<Answer>(&text[start..=end]).ok()
        }
        _ => None,
    };
    match answer {
        Some(Answer {
            failing: true,
            reason,
        }) => Verdict::Failing(reason),
        Some(Answer { reason, .. }) => Verdict::Fine(reason),
        None => Verdict::Unclear(text.trim().chars().take(200).collect()),
    }
}

/// Whether the job's print is running and far enough along to judge.
pub fn printing_now(snapshot: &PrinterSnapshot, job: &Job) -> bool {
    match (&snapshot.link, &snapshot.status) {
        (LinkState::Registered, Some(status)) => {
            status.machine_status.state() == MachineState::Printing
                && status.print_status.filename == job.printer_filename()
                && status.print_status.current_layer >= MIN_LAYER
        }
        _ => false,
    }
}

/// A camera frame with the chamber light on. A light that was off is switched on `warmup` before
/// the picture, with the stream open so the camera adjusts, and off again afterwards.
// shortcut: somebody switching the light on during the warm-up finds it off again afterwards;
// fine while checks are minutes apart.
pub async fn frame_in_light(
    printer: &PrinterLink,
    camera: &CameraHub,
    warmup: Duration,
) -> Result<Bytes, CameraError> {
    let _one = LIGHTING.lock().await;
    let snapshot = printer.snapshot();
    let was_off = snapshot.link == LinkState::Registered
        && snapshot
            .status
            .as_ref()
            .is_some_and(|status| status.led.status == 0);
    let mut viewer = camera.watch();
    let switched = match printer.client() {
        Some(client) if was_off => match client.set_light(true).await {
            Ok(()) => {
                tokio::time::sleep(warmup).await;
                Some(client)
            }
            Err(err) => {
                tracing::warn!(%err, "switching the light on for a failure check failed");
                None
            }
        },
        _ => None,
    };
    let frame = match tokio::time::timeout(FRAME_TIMEOUT, viewer.next_frame()).await {
        Ok(Some(frame)) => Ok(frame),
        Ok(None) => Err(CameraError::Ended),
        Err(_) => Err(CameraError::Timeout(FRAME_TIMEOUT)),
    };
    if let Some(client) = switched
        && let Err(err) = client.set_light(false).await
    {
        tracing::warn!(%err, "switching the light back off after a failure check failed");
    }
    frame
}

/// One look at the print: the frame it judged, if any, and the verdict.
pub async fn check(state: &AppState, s: &Settings, job: Option<&Job>) -> (Option<Bytes>, Verdict) {
    let Some(camera) = &state.camera else {
        return (None, Verdict::NoFrame("the camera is turned off".into()));
    };
    let frame = match frame_in_light(&state.printer, camera, LIGHT_WARMUP).await {
        Ok(frame) => frame,
        Err(err) => return (None, Verdict::NoFrame(err.to_string())),
    };
    let data_dir = &state.config.data_dir;
    let layer = state
        .printer
        .snapshot()
        .status
        .map_or(0, |status| status.print_status.current_layer);
    let views = match job {
        Some(job) => camera_view::for_check(data_dir, job.id, layer, &frame).await,
        None => None,
    };
    let (prompt, images) = match views {
        Some(views) => (
            CAMERA_PROMPT,
            vec![("image/png", views.frame), ("image/png", views.drawing)],
        ),
        None => {
            let mut images = vec![("image/jpeg", frame.to_vec())];
            if let Some(job) = job {
                match preview::for_job(data_dir, job.id).await {
                    Ok(Some(png)) => images.push(("image/png", png)),
                    Ok(None) => {}
                    Err(err) => {
                        tracing::warn!(job = job.id, %err, "no preview for the failure check")
                    }
                }
            }
            (PROMPT, images)
        }
    };
    let verdict = ask(state, s, prompt, &images).await;
    (Some(frame), verdict)
}

async fn ask(state: &AppState, s: &Settings, prompt: &str, images: &[(&str, Vec<u8>)]) -> Verdict {
    let dir = tunnel::ssh_dir(&state.config.data_dir);
    let tunnel = match tunnel::open(&dir, s).await {
        Ok(tunnel) => tunnel,
        Err(err) => return Verdict::Unreachable(err.to_string()),
    };
    let image = |mime: &str, bytes: &[u8]| json!({"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{}", BASE64.encode(bytes))}});
    let mut content = vec![json!({"type": "text", "text": format!("{prompt} {FAILURES}")})];
    content.extend(images.iter().map(|(mime, bytes)| image(mime, bytes)));
    let mut body = json!({
        "model": s.model_name,
        "temperature": 0,
        "max_tokens": MAX_TOKENS,
        "messages": [{"role": "user", "content": content}],
    });
    // oMLX's own field: reasoning stops there and the answer follows (measured 2026-12-14).
    if s.thinking_budget > 0 {
        body["thinking_budget"] = s.thinking_budget.into();
    }
    let mut request = reqwest::Client::new()
        .post(format!("{}/v1/chat/completions", tunnel.base_url))
        .timeout(ANSWER_TIMEOUT)
        .json(&body);
    if !s.model_api_key.is_empty() {
        request = request.bearer_auth(&s.model_api_key);
    }
    // reqwest reports running out of time while reading the body as a decoding error.
    let too_slow = || {
        Verdict::Unclear(format!(
            "the model did not finish within {} s",
            ANSWER_TIMEOUT.as_secs()
        ))
    };
    let response = match request.send().await {
        Ok(response) => response,
        Err(err) if err.is_timeout() => return too_slow(),
        Err(err) => return Verdict::Unreachable(err.to_string()),
    };
    let status = response.status();
    let body = match response.text().await {
        Ok(body) => body,
        Err(err) if err.is_timeout() => return too_slow(),
        Err(err) => return Verdict::Unclear(format!("HTTP {status}: {err}")),
    };
    let answer: Value = serde_json::from_str(&body).unwrap_or_default();
    let choice = &answer["choices"][0];
    let verdict = match choice["message"]["content"].as_str() {
        Some(reply) if status.is_success() => match parse_verdict(reply) {
            Verdict::Unclear(_) if choice["finish_reason"] == "length" => {
                Verdict::Unclear(cut_off(&answer, s.thinking_budget))
            }
            verdict => verdict,
        },
        _ => Verdict::Unclear(format!(
            "HTTP {status}: {}",
            body.chars().take(200).collect::<String>()
        )),
    };
    if let Verdict::Unclear(_) = verdict {
        tracing::warn!(%status, thinking_budget = s.thinking_budget, response = %body, "the model's answer holds no verdict");
    }
    verdict
}

/// Why an answer cut off at `MAX_TOKENS` holds no verdict: a server that reasons past the budget
/// it was sent is ignoring it (oMLX honours it for text; images unverified).
fn cut_off(answer: &Value, budget: u32) -> String {
    let reasoned = answer["usage"]["completion_tokens_details"]["reasoning_tokens"]
        .as_u64()
        .unwrap_or(0);
    if budget > 0 && reasoned > u64::from(budget) {
        format!(
            "the model reasoned for {reasoned} tokens, past its budget of {budget}: the model \
             server ignored it"
        )
    } else {
        format!("the model used up its {MAX_TOKENS} tokens before answering")
    }
}

pub async fn run(state: AppState) {
    let mut wait = IDLE_POLL;
    // When the model server was last probed; a settings change or false alarm probes again.
    let mut probed: Option<Instant> = None;
    loop {
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = state.detector_wake.notified() => probed = None,
        }
        wait = match step(&state).await {
            Ok(Some(delay)) => delay,
            Ok(None) => {
                let settings = state.integrations.borrow().clone();
                if settings.detector_ready()
                    && probed.is_none_or(|at| at.elapsed() >= PROBE_INTERVAL)
                {
                    probed = Some(Instant::now());
                    let listed = models(&state, &settings).await;
                    if let Err(err) = &listed {
                        tracing::debug!(%err, "the model server did not answer the probe");
                    }
                    state.detector.send_modify(|status| {
                        status.reachable = Some(listed.is_ok());
                        if let Ok(Some(models)) = listed {
                            status.models = models;
                        }
                    });
                }
                IDLE_POLL
            }
            Err(err) => {
                tracing::warn!(%err, "failure check failed");
                IDLE_POLL
            }
        };
    }
}

/// What the model server lists at `/v1/models`, for "AI model reachable" between checks and for
/// choosing the model. `Err` when it does not answer. Any HTTP answer counts as up, as it does for
/// a check, so a server without the list gives `Ok(None)`.
pub async fn models(state: &AppState, s: &Settings) -> Result<Option<Vec<String>>, String> {
    let dir = tunnel::ssh_dir(&state.config.data_dir);
    let tunnel = tunnel::open(&dir, s).await.map_err(|err| err.to_string())?;
    let mut request = reqwest::Client::new()
        .get(format!("{}/v1/models", tunnel.base_url))
        .timeout(PROBE_TIMEOUT);
    if !s.model_api_key.is_empty() {
        request = request.bearer_auth(&s.model_api_key);
    }
    let response = request.send().await.map_err(|err| err.to_string())?;
    let listed: Option<Vec<String>> = response.json::<Value>().await.ok().and_then(|answer| {
        let data = answer["data"].as_array()?;
        Some(
            data.iter()
                .filter_map(|model| model["id"].as_str().map(str::to_owned))
                .collect(),
        )
    });
    Ok(listed.filter(|models| !models.is_empty()))
}

/// One step of the detector: the delay to the next look after a check, `None` when nothing was
/// checked.
async fn step(state: &AppState) -> Result<Option<Duration>, JobError> {
    let job = jobs::in_state(&state.db, JobState::Printing)
        .await?
        .into_iter()
        .next();
    let printing = job.as_ref().map(|job| job.id);
    // A latched alert ends with its print.
    state.detector.send_if_modified(|status| {
        let ended = status
            .alert
            .as_ref()
            .is_some_and(|a| Some(a.job_id) != printing);
        if ended {
            status.alert = None;
        }
        ended
    });
    let settings = state.integrations.borrow().clone();
    let Some(job) = job else {
        return Ok(None);
    };
    if !settings.detector_ready()
        || state.detector.borrow().alert.is_some()
        || !printing_now(&state.printer.snapshot(), &job)
    {
        return Ok(None);
    }

    let (frame, verdict) = check(state, &settings, Some(&job)).await;
    let streak = match state.detector.borrow().streak {
        (id, streak) if id == job.id => streak,
        _ => 0,
    };
    let (streak, alert, delay) = next(streak, &verdict, &settings);
    // The answer can take minutes; a print stopped meanwhile needs no alert.
    let alert = alert && printing_now(&state.printer.snapshot(), &job);
    tracing::info!(job = job.id, streak, verdict = %verdict.describe(), "failure check");
    state.detector.send_modify(|status| {
        status.reachable = verdict.reached().or(status.reachable);
        status.last_check = Some(store::now());
        status.last_result = verdict.describe();
        status.streak = (job.id, streak);
        if let (true, Verdict::Failing(reason), Some(frame)) = (alert, &verdict, frame) {
            status.alert = Some(Alert {
                job_id: job.id,
                job_name: job.name.clone(),
                owner_id: job.owner_id(),
                owner: job
                    .owner
                    .as_ref()
                    .map(|(_, name)| name.clone())
                    .unwrap_or_default(),
                reason: reason.clone(),
                frame,
                at: store::now(),
            });
        }
    });
    if alert && settings.auto_pause {
        match state.printer.client() {
            Some(client) => match client.pause().await {
                Ok(()) => tracing::warn!(job = job.id, "print paused: failure detected"),
                Err(err) => tracing::warn!(job = job.id, %err, "pausing a failing print failed"),
            },
            None => tracing::warn!(
                job = job.id,
                "cannot pause a failing print: printer offline"
            ),
        }
    }
    Ok(Some(delay))
}

/// Clears the alert and starts counting afresh, for when the print is fine after all.
pub fn dismiss(state: &AppState) {
    state.detector.send_modify(|status| {
        status.alert = None;
        status.streak.1 = 0;
    });
    state.detector_wake.notify_one();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_off_answer_says_whether_the_budget_was_ignored() {
        // The usage block of a real cut-off answer from oMLX (2026-12-18).
        let answer = json!({"usage": {"completion_tokens": 2048,
            "completion_tokens_details": {"reasoning_tokens": 2048}}});
        assert_eq!(
            cut_off(&answer, 512),
            "the model reasoned for 2048 tokens, past its budget of 512: the model server ignored it"
        );
        assert_eq!(
            cut_off(&answer, 0),
            "the model used up its 2048 tokens before answering"
        );
        let within = json!({"usage": {"completion_tokens_details": {"reasoning_tokens": 500}}});
        assert_eq!(
            cut_off(&within, 512),
            "the model used up its 2048 tokens before answering"
        );
    }

    fn settings() -> Settings {
        Settings {
            mqtt_host: String::new(),
            mqtt_port: 1883,
            mqtt_username: String::new(),
            mqtt_password: String::new(),
            ssh_host: String::new(),
            ssh_port: 22,
            ssh_user: String::new(),
            model_host: "mac".into(),
            model_port: 8000,
            model_api_key: String::new(),
            model_name: "m".into(),
            detect_enabled: true,
            interval: Duration::from_secs(300),
            recheck: Duration::from_secs(30),
            confirm_count: 2,
            auto_pause: false,
            thinking_budget: 512,
        }
    }

    #[test]
    fn two_failing_verdicts_in_a_row_raise_the_alert() {
        let s = settings();
        let fine = Verdict::Fine(String::new());
        let failing = Verdict::Failing("spaghetti".into());
        let down = Verdict::Unreachable("refused".into());

        assert_eq!(next(0, &fine, &s), (0, false, s.interval));
        assert_eq!(next(0, &failing, &s), (1, false, s.recheck));
        assert_eq!(next(1, &fine, &s), (0, false, s.interval), "fine resets");
        assert_eq!(
            next(1, &down, &s),
            (1, false, s.recheck),
            "unreachable keeps it"
        );
        assert_eq!(next(0, &down, &s), (0, false, s.interval));
        assert_eq!(next(1, &failing, &s), (2, true, s.recheck));
    }

    #[test]
    fn verdicts_are_read_from_untidy_replies() {
        assert_eq!(
            parse_verdict(r#"{"failing": false, "reason": "ok"}"#),
            Verdict::Fine("ok".into())
        );
        assert_eq!(
            parse_verdict(
                "<think>{\"failing\": false} maybe?</think>\nSure:\n```json\n{\"failing\": true, \"reason\": \"strands\"}\n```"
            ),
            Verdict::Failing("strands".into())
        );
        assert!(matches!(parse_verdict("no idea"), Verdict::Unclear(_)));
        assert!(matches!(parse_verdict("} {"), Verdict::Unclear(_)));
    }
}
