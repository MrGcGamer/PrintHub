# /// script
# requires-python = ">=3.11"
# dependencies = ["playwright==1.66.0"]
# ///
"""Layout rules for every page, checked in headless Chromium against `printhub serve` and the
fake printer, idle and while printing. Usage, from the workspace root:

    uv run crates/printhub/tests/ui/layout.py [--shots DIR]

`--shots` also saves a screenshot of every page at every width, to look at. The Chromium
version must match the pin above; the dev container installs it."""

import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[4]
FIXTURES = ROOT / "crates/printhub/tests/fixtures"
PORT = 18090
B = f"http://127.0.0.1:{PORT}"
PASSWORD = "layout-password-1"
PHONE, TABLET, DESKTOP, WIDE = 390, 900, 1280, 1440
# Two columns side by side from 75rem; below that the dashboard stacks.
SIDE_BY_SIDE = [1200, DESKTOP, WIDE, 1920]
# WCAG 2.5.8: controls at least 24 by 24 px, or nothing else within the 24 px circle around a
# smaller one. Text links inside sentences are exempt.
MIN_TARGET = 24

passed = 0
failures = []


def check(label, ok, detail=""):
    global passed
    if ok:
        passed += 1
    else:
        print(f"FAIL {label}: {detail}")
        failures.append(label)


def start_servers(data):
    subprocess.run(["cargo", "build", "-q", "-p", "printhub", "-p", "fakeprinter"], cwd=ROOT, check=True)
    env = dict(os.environ, FAKE_PRINT_SECONDS="900")
    fp_env = data / "fp.env"
    fp = subprocess.Popen([ROOT / "target/debug/fakeprinter"], stdout=fp_env.open("w"),
                          stderr=(data / "fp.log").open("w"), env=env)
    for _ in range(50):
        if "PRINTER_CAMERA_PORT" in fp_env.read_text():
            break
        time.sleep(0.1)
    for line in fp_env.read_text().splitlines():
        key, _, value = line.partition("=")
        if value:
            env[key.removeprefix("export ")] = value.strip("'\"")
    env.update(DATA_DIR=str(data / "data"), LISTEN_ADDR=f"127.0.0.1:{PORT}",
               ADMIN_USERNAME="admin", ADMIN_PASSWORD=PASSWORD)
    serve = subprocess.Popen([ROOT / "target/debug/printhub", "serve"], cwd=data,
                             stdout=(data / "serve.log").open("w"), stderr=subprocess.STDOUT, env=env)
    return fp, serve


def login(ctx):
    for _ in range(50):
        try:
            response = ctx.request.post(B + "/login", form={"username": "admin", "password": PASSWORD},
                                        headers={"Origin": B}, max_redirects=0)
            if response.status == 303:
                return
        except Exception:
            pass
        time.sleep(0.2)
    sys.exit("could not log in to printhub serve")


def post(ctx, path, form):
    return ctx.request.post(B + path, form=form, headers={"Origin": B}, max_redirects=0)


def new_context(browser, width):
    ctx = browser.new_context(viewport={"width": width, "height": 900}, color_scheme="dark")
    # The fake camera sends an 8-byte placeholder; a real frame gives the picture its shape.
    frame = (FIXTURES / "cc2-camera-frame.jpg").read_bytes()
    ctx.route("**/camera/stream", lambda r: r.fulfill(status=200, content_type="image/jpeg", body=frame))
    login(ctx)
    return ctx


def prepare(browser):
    """A PLA spool in tray A1 and an uploaded G-code job waiting for the bed. Returns the
    job's and the spool's paths."""
    ctx = new_context(browser, DESKTOP)
    spool = post(ctx, "/spools", {"material": "PLA", "brand": "Elegoo", "color_name": "White",
                                  "color_hex": "#FFFFFF", "initial_grams": "1000", "price": "19.99"})
    spool_path = spool.headers["location"].split("?")[0]
    # Binding is refused until the app has the printer's trays.
    for _ in range(100):
        if post(ctx, "/trays/0/0/bind", {"spool_id": spool_path.rsplit("/", 1)[1]}).status == 303:
            break
        time.sleep(0.1)
    # A member's row carries the permission checkboxes; one invite stays open for its table.
    html = post(ctx, "/admin/invites", {"role": "member"}).text()
    token = re.search(r"/invite/([0-9a-f]{64})", html)[1]
    post(ctx, "/admin/invites", {"role": "member"})
    guest = browser.new_context()
    guest.request.post(f"{B}/invite/{token}", headers={"Origin": B}, max_redirects=0,
                       form={"username": "sam", "password": PASSWORD, "confirm": PASSWORD})
    guest.close()
    page = ctx.new_page()
    page.goto(B + "/jobs/new")
    page.set_input_files("input[name=file]", str(FIXTURES / "orca-2.4.2-cc2-pla-cube.gcode"))
    page.click("form[enctype] button")
    page.wait_for_load_state()
    job_path = page.url.removeprefix(B).split("?")[0]
    page.select_option("select[name^=spool]", index=1)
    page.get_by_role("button", name="Add to the queue").click()
    page.wait_for_load_state()
    ctx.close()
    return job_path, spool_path


def start_print(browser):
    ctx = new_context(browser, DESKTOP)
    page = ctx.new_page()
    page.goto(B + "/jobs")
    page.get_by_role("button", name="The bed is clear").click()
    for _ in range(90):
        page.goto(B + "/")
        if "Printing" in page.inner_text(".status h1"):
            break
        page.wait_for_timeout(1000)
    else:
        sys.exit("the queued job never started printing")
    ctx.close()


def pages(browser, job_path, spool_path):
    ctx = new_context(browser, DESKTOP)
    page = ctx.new_page()
    page.goto(B + "/")
    nav = page.eval_on_selector_all("#main-nav a[href^='/']", "links => links.map(a => a.getAttribute('href'))")
    ctx.close()
    extra = ["/jobs/new", job_path, "/spools/new", spool_path, f"{spool_path}/edit", "/wiki/printer"]
    return list(dict.fromkeys(nav + extra))


OVERFLOW = "() => document.documentElement.scrollWidth - window.innerWidth"
SMALL_TARGETS = f"""() => {{
  const min = {MIN_TARGET};
  const targets = [...document.querySelectorAll(
      'button, a.button, a.help, select, input:not([type=hidden]):not([type=checkbox]):not([type=radio])')]
    .filter(e => e.checkVisibility()).map(e => ({{e, r: e.getBoundingClientRect()}}));
  const small = t => t.r.width < min || t.r.height < min;
  const centre = r => [r.left + r.width / 2, r.top + r.height / 2];
  const toRect = ([x, y], r) => Math.hypot(Math.max(r.left - x, 0, x - r.right), Math.max(r.top - y, 0, y - r.bottom));
  const crowded = t => targets.some(o => o.e !== t.e && !o.e.contains(t.e) && !t.e.contains(o.e) &&
    (small(o) ? Math.hypot(...centre(t.r).map((v, i) => v - centre(o.r)[i])) < min
              : toRect(centre(t.r), o.r) < min / 2));
  return targets.filter(t => small(t) && crowded(t)).map(({{e, r}}) =>
    `${{e.tagName.toLowerCase()}} "${{(e.innerText || e.name || e.ariaLabel || '').trim().slice(0, 30)}}" ${{Math.round(r.width)}}x${{Math.round(r.height)}}px, too close to another control`);
}}"""
# Inline elements that wrap get one client rect per line.
WRAPPED = """() => [...document.querySelectorAll('table.rows td.job > a, table.rows .state')]
  .filter(e => e.getClientRects().length > 1).map(e => e.innerText.trim().slice(0, 40))"""
COLUMNS = """() => {
  const bottom = s => { const e = document.querySelector(s); return e && e.offsetHeight ? e.getBoundingClientRect().bottom : 0; };
  return Math.round(Math.max(bottom('.dashboard > .camera'), bottom('.dashboard > .progress-slot'))
                    - bottom('.dashboard > .status'));
}"""


def check_pages(browser, state, paths, shots):
    for width in [PHONE, TABLET, DESKTOP, WIDE]:
        ctx = new_context(browser, width)
        page = ctx.new_page()
        for path in paths:
            page.goto(B + path)
            page.wait_for_timeout(300)
            where = f"{state} {path} @{width}"
            overflow = page.evaluate(OVERFLOW)
            check(f"{where}: no sideways scrolling", overflow <= 0, f"{overflow}px wider than the window")
            small = page.evaluate(SMALL_TARGETS)
            check(f"{where}: controls big enough to tap", not small, "; ".join(small))
            if width >= DESKTOP:
                wrapped = page.evaluate(WRAPPED)
                check(f"{where}: job names and states on one line", not wrapped, "; ".join(wrapped))
            if shots:
                name = path.strip("/").replace("/", "_") or "dashboard"
                page.screenshot(path=str(Path(shots) / f"{state}-{name}-{width}.png"), full_page=True)
        ctx.close()
    for width in SIDE_BY_SIDE:
        ctx = new_context(browser, width)
        page = ctx.new_page()
        page.goto(B + "/")
        page.wait_for_timeout(1000)
        diff = page.evaluate(COLUMNS)
        check(f"{state} dashboard @{width}: both columns end level", abs(diff) <= 1,
              f"the camera column ends {diff}px below the status column")
        ctx.close()


def main():
    shots = sys.argv[sys.argv.index("--shots") + 1] if "--shots" in sys.argv else None
    if shots:
        Path(shots).mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        data = Path(tmp)
        fp, serve = start_servers(data)
        try:
            with sync_playwright() as p:
                browser = p.chromium.launch()
                job_path, spool_path = prepare(browser)
                paths = pages(browser, job_path, spool_path)
                check_pages(browser, "idle", paths, shots)
                start_print(browser)
                check_pages(browser, "printing", paths, shots)
                browser.close()
        except BaseException:
            print("--- serve log (last 20 lines)")
            print("".join((data / "serve.log").read_text().splitlines(True)[-20:]))
            raise
        finally:
            serve.terminate()
            fp.terminate()
            serve.wait()
            fp.wait()
    print(f"--- {passed} passed, {len(failures)} failed on {len(paths)} pages")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
