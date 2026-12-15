# Changelog

All notable changes to this project are recorded here, following
[Keep a Changelog](https://keepachangelog.com/en/2.0.0/).

## Unreleased

### Changed

- Dashboard: the light switch sits on the camera picture, the mounted nozzle is shown with the
  temperatures, and the form to record a nozzle change is hidden while a print runs. A line
  under the camera shows the last failure check.

- The printer no longer runs its full bed levelling before every print. Whoever uploads a job
  can ask for it with *Level the bed before printing*.

### Added

- **Bed to … °C** on the printer card and the job page raises the bed temperature by 10 °C for
  the rest of a print that starts lifting off, once per print, from the third layer on. For
  whoever may pause the print. The printer command (1028) is untried on the real printer.

- Failure detection: while a print runs, a vision model on an OpenAI-compatible server looks at
  the camera and at a drawing of what should be on the bed by now, seen from the camera's own
  measured position, both cropped to the part. When it calls the print failing several times in a row,
  the dashboard shows the frame with a *False alarm* button, and the print can be paused
  automatically. The model can sit on another network, reached through an SSH tunnel with a
  key PrintHub generates. Set up on the new admin page *Integrations*. A light that is off is
  switched on for the picture and off again. An answer without a verdict is logged in full. The model's reasoning
  is capped at 512 tokens per check by default, adjustable on the same page.
- Home Assistant over MQTT discovery: *Print failing* with the flagged frame as an image entity,
  and whether the model is reachable.

- Admins can give a job to another account from its page, finished jobs included. The filament
  it used moves with it in the statistics.

- The Docker image is rebuilt every Monday from fresh base images and packages, so
  Debian security updates reach `:latest` without a code change.

### Fixed

- A tray the printer reports as type `PLA` with the name `PLA+` no longer shows *Material
  mismatch* for a `PLA+` spool: the spool's material may match either.

- A finished print is no longer marked failed when the printer misses one request for its print
  history at the end of the print. PrintHub asks up to three times.

### Security

- An open camera or live status view now closes when its login ends: on logout, when an admin
  disables the account, or after a password change or reset.
