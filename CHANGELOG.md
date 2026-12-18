# Changelog

All notable changes to this project are recorded here, following
[Keep a Changelog](https://keepachangelog.com/en/2.0.0/).

## Unreleased

### Changed

- The queue page lists jobs still to print apart from recently finished ones, and colours each
  state (failed red, waiting for confirmation amber). On a phone the queue, filament, users and
  storage tables show one card per row instead of cut-off columns. Forms and single jobs share
  one narrower width and every other page the full width; related fields sit side by side, and
  number and time fields are sized to their values.

- Dashboard: the light switch sits on the camera picture, the mounted nozzle's size is shown
  under its temperature, with *Change* to record a new one while no print runs, and on wide
  screens the print progress sits under the camera, the picture fills the height of the
  printer column, and the queue runs across the full width. A line
  under the camera shows the last failure check.

- The printer no longer runs its full bed levelling before every print. Whoever uploads a job
  can ask for it with *Level the bed before printing*.

### Added

- **+10 °C** in the dashboard's *Bed* panel, and on the job page, raises the bed temperature by
  10 °C for the rest of a print that starts lifting off, once per print, for whoever may pause it. Asked
  before the third layer, it is sent as that layer starts, since the slicer sets the bed again
  as the second begins. The printer command (1028) is untried on the real printer.

- Failure detection: while a print runs, a vision model on an OpenAI-compatible server looks at
  the camera and at a drawing of what should be on the bed by now, seen from the camera's own
  measured position, both cropped to the part. When it calls the print failing several times in a row,
  the dashboard shows the frame with a *False alarm* button, and the print can be paused
  automatically. The model can sit on another network, reached through an SSH tunnel with a
  key PrintHub generates. Set up on the new admin page *Integrations*. A light that is off is
  switched on for the picture and off again. An answer without a verdict is logged in full. The model's reasoning
  is capped at 512 tokens per check by default, adjustable on the same page. A part lifting off
  the bed at an end or corner counts as failing once there is a visible gap under it. The prompt
  describes the print head, so the model does not take it for part of the print, and an answer
  cut off at 2048 tokens says when the model server ignored the reasoning budget.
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
