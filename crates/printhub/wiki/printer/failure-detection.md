---
title: Failure detection
summary: A vision model watches running prints for spaghetti and tells the dashboard and Home Assistant.
keywords: spaghetti, lifting, warping, failed print, failure, detection, ai, model, vision, alert, false alarm, home assistant, mqtt, ssh, tunnel, notification, integrations
---
While a print runs, PrintHub can show a vision model a frame from the camera and ask whether
the print has failed: loose strands of filament, a part torn off the bed or lifting off it at an
end or corner, a blob around the nozzle. An admin sets it up on **Integrations**.

Lifting is caught only once there is a visible gap: the camera's picture is 640 by 360 pixels,
about two to a millimetre in the middle of the bed, so a corner just starting to curl looks flat. When a
print does lift, [Raise the bed](/wiki/printer#raise-the-bed) may hold the rest of it down.

Next to the frame, the model gets a drawing of what should be on the bed by now: the layers
printed so far, supports in a lighter colour, seen from the camera's own position at the bed's
current height. Both pictures are cropped to the same square around the part and enlarged. The
camera's position was measured once on a Centauri Carbon 2. When the drawing cannot be made,
the model gets the whole frame and the job's preview instead.

## When it looks

From the second layer on, PrintHub checks once per interval. If the chamber light is off, it
switches it on about 12 seconds before the picture, so the camera can adjust, and off again
right after. After a frame the model calls
failing, it checks again after the shorter recheck time, and only when enough verdicts in a row
say failing does it raise the alert. A frame that looks fine starts the count again. When the
model cannot be reached, the count stays where it was. A line under the dashboard's camera shows
the last check and its result, and says when the model server cannot be reached.

## The alert

The dashboard shows the flagged frame and the model's reason. The alert stays until the print
ends, and no further checks run for that print. If the print is fine, **False alarm, keep
watching** clears the alert and the checks start again. The button is there for the job's
owner and for whoever may pause other people's prints.

With **Pause the print when the alert is raised**, PrintHub also pauses the print. Resume it
from the printer card once you have looked.

## Reaching the model over SSH

When the model runs on a network PrintHub cannot reach, PrintHub can tunnel to it through an
SSH server that can. Once the server is saved, the page shows a line for that user's
`~/.ssh/authorized_keys` on the server. Its options come from OpenSSH: `restrict` turns off
forwarding, terminals and everything else, `port-forwarding` turns forwarding back on, and
`permitopen` limits it to the model's host and port, written exactly as on the Integrations
page, since the server does not look names up.

The first connection records the server's host key, and later connections refuse a different
one. After reinstalling the server, use **Forget host key**.

**Test the model now** asks the model about the current camera frame and shows its answer and
how long it took, without raising an alert. The test goes on if you leave the page, and its
last answer stays there with the time it was asked.

## Home Assistant

PrintHub publishes to the MQTT broker Home Assistant uses, with discovery, so a device
*PrintHub* appears by itself with these entities:

| Entity | What it holds |
|---|---|
| `binary_sensor.printhub_print_failing` | On while an alert stands; the job, its owner and the reason are attributes. |
| `image.printhub_flagged_frame` | The frame that raised the alert. |
| `binary_sensor.printhub_model_reachable` | Whether the model server answered the last check or **Test the model now**. While no check runs, PrintHub asks the server every 15 minutes, and right after the settings are saved. |
| `sensor.printhub_last_check` | When the last check of a running print ran. |

To get the frame in a phone notification from the Home Assistant app, trigger an automation on
`binary_sensor.printhub_print_failing` turning on, and give the notification
`image: /api/image_proxy/image.printhub_flagged_frame`. If an entity with the same ID existed
already, Home Assistant adds a suffix such as `_2`; the device page shows the actual IDs.
