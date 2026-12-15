---
title: Printer
summary: The dashboard's live printer card, its controls and the camera.
keywords: dashboard, status, card, connection, connected, refused, temperature, pause, resume, stop, light, led, lamp, camera, snapshot, live view
order: 1
---
The dashboard shows the printer as PrintHub sees it. The card updates by itself; there is no
need to reload the page.

## Connection

The badge at the top of the card says whether PrintHub can talk to the printer.

| Badge | Meaning |
|---|---|
| Connected | Status and commands work. |
| Connecting | PrintHub is logging in to the printer. |
| Looking for the printer | The printer did not answer on the network, usually because it is off. PrintHub tries again every 30 seconds; switching the printer on is enough. |
| Refused: … | The printer answered but turned PrintHub away, and gives the reason. `too many clients` means other programs, such as a slicer, hold its connections. |
| Disconnected | The connection dropped. PrintHub reconnects on its own. |

Whenever the badge is not Connected, the time the printer was last connected stands beside it,
unless PrintHub has not reached the printer since it started.

While the printer is not connected, no job starts, and the temperatures and trays on the card
are the last ones it reported.

## The card

The heading is the printer's own state: Idle, Heating the bed, Printing, Paused, Finished and
so on. During a print the card adds the file, progress, layer and the printer's estimate of the
time left. Nozzle and bed temperatures add their target whenever one is set.

Below that, one line per CANVAS tray: the colour and material the printer reports, whether the
tray is empty, loaded or in use, and the spool PrintHub has in it. The nozzle size line is
explained under [Mounted nozzle](/wiki/printer/nozzle).

## Pause, resume and stop

Admins get these buttons on the card while the printer prints, as does a member granted
[*Pause or stop any print*](/wiki/accounts#permissions). Everybody else pauses, resumes or stops
a print of their own job, on the job's page.

Pause and resume only send the command; the card's heading shows when the printer has done it.
A stopped print cannot be resumed. Its job ends as Cancelled, and the filament it used up to
that point is charged to the spools, as described under
[How prints use filament](/wiki/filament/weighing#how-prints-use-filament).

## Raise the bed

When a print starts lifting off the bed, this button raises the bed's temperature by 10 °C for
the rest of the print, once per print, for whoever may pause it. The slicer sets the bed
temperature again as the second layer starts, which would undo an earlier raise, so the raise
goes to the printer as the third layer starts:

- Before that, **+10 °C** in the *Bed* panel asks for it, and the panel shows *+10 °C at layer
  3* until PrintHub sends it.
- From the third layer on, the same button raises it at once.

A job's own page has the button too, as **Bed +10 °C at layer 3** or **Bed to … °C**. It is gone
once the raise is sent, and the new target shows in the *Bed* panel. A request is kept
in memory only: if PrintHub restarts before the third layer, ask again.

## Light

The button on the camera picture turns the printer's chamber light on and off, whoever is
logged in: it changes nothing about a print, and the camera shows very little in the dark. It
follows the light's real state, so it also shows when someone switched it at the printer itself.

## Camera

The live view is the printer's own camera. Everyone watching shares a single connection to it,
so more viewers put no extra load on the printer. *Open a still image* shows the current frame
alone, which is lighter on a phone connection. The queue page shows the same still next to the
button that [confirms the bed is clear](/wiki/queue/waiting#nobody-has-confirmed-that-the-bed-is-clear).
