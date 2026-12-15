use std::{convert::Infallible, time::Duration};

use askama::Template;
use axum::{
    body::Body,
    extract::{Path, State},
    http::header,
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
};
use futures::Stream;
use tokio_stream::{StreamExt, wrappers::WatchStream};

use super::{
    AppState,
    error::{AppError, render},
    integrations::{AlertBanner, CheckLine},
    session::CurrentUser,
    views::{self, BED_RAISE, BED_RAISE_FROM_LAYER, BedRaise, BedRaiseRequest, PrinterCard},
};
use crate::{
    accounts::{self, Permission},
    camera,
    cc2::CommandError,
    jobs::{self, JobState},
    store,
};

/// Resolves once the session a stream was opened with no longer holds: logged out, expired,
/// or its user disabled or given a new password. Streams never end on their own, so without
/// this a revoked browser tab would keep watching.
fn session_ended(state: AppState, token_hash: Vec<u8>) -> impl Future<Output = ()> {
    // Subscribed now rather than on first poll, and checked once at the start, so a session
    // ended while the stream was being set up is not missed.
    let mut ended = state.sessions_ended.subscribe();
    ended.mark_changed();
    async move {
        while ended.changed().await.is_ok() {
            if let Ok(None) = accounts::session_user(&state.db, &token_hash, store::now()).await {
                return;
            }
        }
    }
}

/// The card, plus the light button on the camera picture and the progress under it, both
/// outside the card.
#[derive(Template)]
#[template(
    source = r#"{% include "printer_card.html" %}
<span id="light-control" hx-swap-oob="true">{% include "light_control.html" %}</span>
<div id="progress" class="progress-slot" hx-swap-oob="true">{% include "progress.html" %}</div>"#,
    ext = "html"
)]
pub struct PrinterCardPartial {
    pub card: PrinterCard,
}

#[derive(Template)]
#[template(source = r#"<p class="{{ class }}">{{ text }}</p>"#, ext = "html")]
struct Notice<'a> {
    class: &'a str,
    text: &'a str,
}

/// The printer card, re-rendered when the printer, the tray bindings or the mounted nozzle
/// change, at most twice a second; and the failure alert and the last check's line, whenever
/// the detector reports. All three are watch channels that keep only their newest
/// value, and the card is built from the newest of each, so throttling drops stale states
/// rather than queueing them.
pub async fn printer_events(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let user = current.user;
    let ended = session_ended(state.clone(), current.token_hash);
    // A failed lookup only hides the buttons; `control` checks the permission again.
    let may_control = accounts::has_permission(&state.db, &user, Permission::ControlPrint)
        .await
        .unwrap_or(false);
    let may_record_nozzle = accounts::has_permission(&state.db, &user, Permission::SetNozzle)
        .await
        .unwrap_or(false);
    let alerts = {
        let user = user.clone();
        WatchStream::new(state.detector.subscribe()).map(move |status| {
            let banner = AlertBanner::new(status.alert.as_ref(), &user, may_control);
            let html = banner.render().unwrap_or_else(|err| {
                tracing::error!(%err, "rendering the failure alert");
                String::new()
            });
            Ok(Event::default().event("alert").data(html))
        })
    };
    let checks = {
        let state = state.clone();
        WatchStream::new(state.detector.subscribe())
            .map(|_| ())
            .merge(WatchStream::new(state.integrations.subscribe()).map(|_| ()))
            .map(move |()| {
                let line = CheckLine::new(&state.integrations.borrow(), &state.detector.borrow());
                let html = line.render().unwrap_or_else(|err| {
                    tracing::error!(%err, "rendering the failure check line");
                    String::new()
                });
                Ok(Event::default().event("detector").data(html))
            })
    };
    let printer = state.printer.subscribe();
    let bindings = state.bindings.subscribe();
    let nozzle = state.nozzle.subscribe();
    let changes = WatchStream::new(printer.clone())
        .map(|_| ())
        .merge(WatchStream::new(bindings.clone()).map(|_| ()))
        .merge(WatchStream::new(nozzle.clone()).map(|_| ()));
    let stream = changes
        .throttle(Duration::from_millis(500))
        .then(move |()| {
            let (state, user) = (state.clone(), user.clone());
            let (printer, bindings, nozzle) = (printer.clone(), bindings.clone(), nozzle.clone());
            async move {
                let snapshot = printer.borrow().clone();
                let bindings = bindings.borrow().clone();
                let mounted = nozzle.borrow().clone();
                let total_layers = state.layer_total(&snapshot).await;
                let raised = state.bed_raised.lock().unwrap().clone();
                let mut card = PrinterCard::new(
                    &snapshot,
                    &user,
                    may_control,
                    &bindings,
                    &mounted,
                    total_layers,
                    raised.as_ref(),
                );
                card.can_record_nozzle = may_record_nozzle;
                let partial = PrinterCardPartial { card };
                let html = partial.render().unwrap_or_else(|err| {
                    tracing::error!(%err, "rendering printer card");
                    String::new()
                });
                Ok(Event::default().event("printer").data(html))
            }
        });
    Sse::new(futures::StreamExt::take_until(
        stream.merge(alerts).merge(checks),
        ended,
    ))
    .keep_alive(KeepAlive::default())
}

/// Admins and `ControlPrint` holders control any print; everybody else only a print of their
/// own job.
pub async fn control(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(action): Path<String>,
) -> Result<Response, AppError> {
    // The light changes nothing about a print, and the camera view is useless in the dark, so
    // it is the one control everybody holds.
    let allowed = matches!(action.as_str(), "light-on" | "light-off")
        || accounts::has_permission(&state.db, &current.user, Permission::ControlPrint).await?
        || jobs::in_state(&state.db, JobState::Printing)
            .await?
            .iter()
            .any(|job| job.managed_by(&current.user));
    if !allowed {
        return Err(AppError::Forbidden);
    }
    let Some(client) = state.printer.client() else {
        return notice("error", "The printer is not connected.");
    };
    let (result, done) = match action.as_str() {
        "pause" => (client.pause().await, "Pause sent.".to_owned()),
        "resume" => (client.resume().await, "Resume sent.".to_owned()),
        "stop" => (client.stop().await, "Stop sent.".to_owned()),
        "light-on" => (client.set_light(true).await, "Light on.".to_owned()),
        "light-off" => (client.set_light(false).await, "Light off.".to_owned()),
        "bed-raise" => {
            // Recorded under the lock, so a double click cannot ask twice.
            let asked = {
                let mut request = state.bed_raised.lock().unwrap();
                let status = state.printer.snapshot().status;
                let key = status.as_ref().and_then(|status| {
                    matches!(
                        views::bed_raise(status, request.as_ref()),
                        Some(BedRaise::Now(_) | BedRaise::Later)
                    )
                    .then(|| views::print_key(status))
                });
                key.map(|key| *request = Some(BedRaiseRequest { key, sent: false }))
                    .is_some()
            };
            if !asked {
                return notice("error", "The bed can be raised once per print.");
            }
            let Some((target, result)) = raise_bed_if_due(&state).await else {
                tracing::info!(username = %current.user.username, "bed raise asked for later");
                return notice(
                    "notice",
                    &format!(
                        "The bed goes up {BED_RAISE} °C as layer {BED_RAISE_FROM_LAYER} starts."
                    ),
                );
            };
            (result, format!("Bed set to {target} °C."))
        }
        _ => return Err(AppError::NotFound),
    };
    match result {
        Ok(()) => {
            tracing::info!(username = %current.user.username, action, "printer control");
            notice("notice", &done)
        }
        Err(err) => notice("error", &format!("The printer refused: {err}")),
    }
}

/// Sends *Raise the bed* asked for this print once the print has reached its layer, returning the
/// target and the printer's answer when it sent one. Whoever calls first claims the request, so
/// the button and the task below cannot both send it.
async fn raise_bed_if_due(state: &AppState) -> Option<(i64, Result<(), CommandError>)> {
    let client = state.printer.client()?;
    let target = {
        let mut request = state.bed_raised.lock().unwrap();
        let target = views::bed_raise_due(&state.printer.snapshot().status?, request.as_ref())?;
        request.as_mut()?.sent = true;
        target
    };
    let result = client.set_bed_temperature(target).await;
    if let Err(err) = &result {
        // Offered again, so whoever asked sees that it did not happen and can try once more.
        tracing::warn!(%err, target, "raising the bed failed");
        *state.bed_raised.lock().unwrap() = None;
    }
    Some((target, result))
}

/// Sends a *Raise the bed* asked before its layer as soon as the print reaches it.
pub(crate) async fn raise_bed_when_due(state: AppState) {
    let mut printer = state.printer.subscribe();
    while printer.changed().await.is_ok() {
        if let Some((target, Ok(()))) = raise_bed_if_due(&state).await {
            tracing::info!(target, "raised the bed as asked");
        }
    }
}

fn notice(class: &str, text: &str) -> Result<Response, AppError> {
    Ok(render(&Notice { class, text })?.into_response())
}

pub async fn camera_stream(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Response, AppError> {
    let hub = state.camera.clone().ok_or(AppError::NotFound)?;
    let ended = session_ended(state.clone(), current.token_hash);
    let frames = futures::stream::unfold(hub.watch(), |mut viewer| async move {
        let frame = viewer.next_frame().await?;
        Some((Ok::<_, Infallible>(camera::multipart_part(&frame)), viewer))
    });
    Ok((
        [
            (
                header::CONTENT_TYPE,
                format!("multipart/x-mixed-replace; boundary={}", camera::BOUNDARY),
            ),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        Body::from_stream(futures::StreamExt::take_until(frames, ended)),
    )
        .into_response())
}

pub async fn camera_snapshot(
    State(state): State<AppState>,
    _current: CurrentUser,
) -> Result<Response, AppError> {
    let hub = state.camera.clone().ok_or(AppError::NotFound)?;
    let frame = hub
        .snapshot(Duration::from_secs(2), Duration::from_secs(10))
        .await
        .map_err(|err| AppError::Unavailable(format!("The camera is unavailable: {err}")))?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        frame,
    )
        .into_response())
}
