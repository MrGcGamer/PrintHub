---
name: ui-check
description: Check and look at PrintHub's pages after a change to templates, app.css or static scripts — the layout test (no sideways scrolling, tap targets, queue rows on one line, dashboard columns level) and screenshots of every page, idle and printing, phone to wide desktop. Use before calling any UI change done, or when asked how a page looks.
---

# Check the UI

Run from the workspace root, with `DATABASE_URL` set as for any cargo build (the script
builds `printhub` and `fakeprinter` first).

## 1. The layout test

```sh
uv run crates/printhub/tests/ui/layout.py --shots /tmp/ui-shots >/tmp/layout.log 2>&1; echo "layout=$?"; cat /tmp/layout.log
```

It starts the fake printer and `serve` on a fresh data directory, adds a PLA spool in tray A1,
a member, an open invite and a G-code job, and checks every page at 390, 900, 1280 and 1440 px,
first idle with the job waiting for the bed, then while it prints. It prints only failures and
a count. About two minutes.

| Failure | Usual cause and fix |
|---|---|
| no sideways scrolling | A table on a phone. Give it `class="cards"` and `data-label` on cells whose value is unclear alone (see `inventory.html`); in a grid, use `minmax(0, 1fr)`, not `1fr`. |
| controls big enough to tap | A control under 24×24 px with another control within its 24 px circle (WCAG 2.5.8). Space them apart or make it bigger. |
| job names and states on one line | The queue table is too narrow at desktop width. |
| both columns end level | The dashboard grid in `app.css` (`.dashboard`, from 75rem). The status column sets the height; the picture fills what is left. |

Pages come from the main navigation, so a new page in the nav is covered on its own. A page
reached only by a link (like `/jobs/new` or a spool's page) must be added to `extra` in
`pages()`. A rule that fails for a good reason is changed in the script, with the reason in a
comment, not skipped.

## 2. Look at it

The test passing does not mean the page looks right. Open the screenshots of the pages the
change touched, `/tmp/ui-shots/<idle|printing>-<page>-<width>.png` (full page), at least at
390 and 1280, and read them as a user would: alignment, empty space, wrapping, what draws the
eye.

## 3. A state the test does not set up

For a state the test does not reach (a paused print, an alert, the light on), run the app
locally and drive it with a small Playwright script:

```sh
FAKE_PRINT_SECONDS=1800 PORT=8090 ./start-local.sh   # admin / printhub-local-1, data in data/local
./stop-local.sh
```

- Write scripts in `/tmp`, run with `uv run --with playwright==1.66.0 python -I script.py`.
- The fake camera sends an 8-byte placeholder: route `**/camera/stream` to
  `crates/printhub/tests/fixtures/cc2-camera-frame.jpg`, as `layout.py` does.
- `page.click("button")` can hit the navigation's *Log out*; target the form's button.
- The CSP blocks injected styles: a context needs `bypass_csp=True` to try CSS live.
- After *The bed is clear* the dispatcher can take up to a minute to start the print.
  Restarting `start-local.sh` mid-print restarts the fake printer, and the old job stays
  "printing" until PrintHub marks it failed; queued jobs wait until then.
