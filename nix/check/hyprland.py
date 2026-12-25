"""The same app, recording and judges as check.py, on the desk where Hyprland does the work: it presses the paste key
itself, tells which window has focus, and gives the app its double tap, by the very lines of our Home Manager module.
The words go into Ghostty, into a page in Firefox and into a program that speaks X11.

Hyprland does not start without a graphics device. `nodrm.c` stands in for one, and the processor draws. So this says
nothing of a graphics card, and nothing of an earbud.

Usage: hyprland.py BIN OUT [ENGINE], as check.py, in the flake's `hyprland` shell. The last line is `check: ok ...` or
`check: red: ...`.
"""

import http.server
import json
import os
import random
import re
import shutil
import signal
import sys
import threading
import time
from pathlib import Path

import check
from check import ENV, OUT, RUN, Field, Red, run, say, start, texts, wait, words

check.SCREEN = SCREEN = (1280, 720)
ASKED = OUT / "hyprctl.asked"  # each question of the app's to Hyprland, and the answer
SETTINGS = """
hl.monitor({ output = "", mode = "%dx%d@60", position = "auto", scale = 2 })
hl.config({
    general = { gaps_in = 0, gaps_out = { top = 0, right = 0, bottom = %d, left = 0 }, border_size = 2 },
    misc = { disable_hyprland_logo = true, force_default_wallpaper = 0, disable_splash_rendering = true,
             focus_on_activate = false, disable_watchdog_warning = true },
    input = { kb_layout = "us", follow_mouse = 1 },
    animations = { enabled = false },
    ecosystem = { no_update_news = true, no_donation_nag = true },
    debug = { disable_logs = false },
})
hl.bind("SUPER + T", function() end, { desc = "a shortcut of the desk" })
"""
PAGE = b"""<!doctype html><meta charset=utf-8><title>page</title>
<textarea autofocus rows=20 cols=80 oninput="fetch('/', {method: 'POST', body: this.value})"></textarea>"""
PREFERENCES = {
    "app.normandy.enabled": False,
    "browser.aboutwelcome.enabled": False,
    "browser.preonboarding.enabled": False,
    "browser.shell.checkDefaultBrowser": False,
    "browser.startup.homepage_override.mstone": "ignore",
    "datareporting.policy.dataSubmissionEnabled": False,
    "termsofuse.bypassNotification": True,
    "toolkit.telemetry.reportingpolicy.firstRun": False,
}


def hypr(question):
    """Hyprland's answer, nothing when it has none."""
    try:
        return json.loads(run("hyprctl", "-j", question)[1])
    except ValueError:
        return None


def windows(_=None):
    """The compositor's windows by process id."""
    focused = (hypr("activewindow") or {}).get("stableId")
    return {
        w["pid"]: {"id": w["stableId"], "focused": w["stableId"] == focused, "name": w["title"], "class": w["class"]}
        for w in hypr("clients") or []
    }


def focus(field):
    answer = run("hyprctl", "dispatch", f'hl.dsp.focus({{ window = "stableid:{field.id}" }})')[1].strip()
    if answer != "ok":
        raise Red(f"Hyprland did not go to {field.name}: {answer}")
    wait(f"the focus on {field.name}", lambda: windows().get(field.pid, {}).get("focused"), 5)


def popup():
    """What a person reads in the pop-up: it stands in the middle of the screen's foot."""
    w, h = SCREEN
    return check.screen("popup", (w // 2 - 200, h - check.FREE, 400, check.FREE))


check.windows, check.Field.focus, check.popup = windows, focus, popup


class Keyboard(check.Keyboard):
    """The person's keyboard: here its Super key itself goes down and up, and Hyprland tells the app."""

    def tap_super(self, times):
        began = time.monotonic()
        for i in range(times):
            for down, at in ((True, 0.18 * i), (False, 0.18 * i + 0.07)):
                time.sleep(max(0, began + at - time.monotonic()))
                self.hold_super(down)

    def super_and(self, key):
        """Super held for another key, as in every shortcut of the desk."""
        self.hold_super(True)
        for down in (1, 0):
            self.ask(6, 1, 0, key, down)
        self.hold_super(False)


class Ghostty(check.Terminal):
    def __init__(self, name):
        keeps = ["sh", "-c", 'stty raw -echo; exec tee "$0"', str(OUT / f"{name}.text")]
        # It tells a desk who it is only when it has a bus.
        args = ["ghostty", "--gtk-single-instance=false", "-e", *keeps]
        Field.__init__(self, name, args, DBUS_SESSION_BUS_ADDRESS=f"unix:path={RUN}/bus")


class Firefox(Field):
    """A page with a text box, which tells the check what it holds at each change."""

    def __init__(self, name):
        log = OUT / f"{name}.text"

        class Answer(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                self.end_headers()
                self.wfile.write(PAGE)

            def do_POST(self):
                at, text = time.monotonic(), self.rfile.read(int(self.headers["Content-Length"]))
                with open(log, "a") as lines:
                    lines.write(f"{int(at * 1e6)} {text.decode('latin1').encode('unicode_escape').decode()}\n")
                self.send_response(204)
                self.end_headers()

            def log_message(self, *_):
                pass

        serve = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Answer)
        threading.Thread(target=serve.serve_forever, daemon=True).start()
        profile = RUN / "firefox"
        profile.mkdir()
        lines = [f"user_pref({json.dumps(k)}, {json.dumps(v)});\n" for k, v in PREFERENCES.items()]
        (profile / "user.js").write_text("".join(lines))
        page = f"http://127.0.0.1:{serve.server_port}/"
        args = ["firefox", "--no-remote", "--profile", str(profile), page]
        super().__init__(name, args, MOZ_ENABLE_WAYLAND="1", MOZ_CRASHREPORTER_DISABLE="1")
        wait("the page in Firefox", lambda: windows().get(self.pid, {}).get("name", "").startswith("page"), 60)


def desk():
    w, h = SCREEN
    config = RUN / "hyprland.lua"
    binds = Path(os.environ["CHECK_BINDS"]).read_text()
    # The module names the program of its own package; it is the one under test, whatever built it.
    binds, count = re.subn(r"'/nix/store/[^']+/bin/taptoyap'", f"'{check.BIN}'", binds)
    if count != 2:
        raise Red(f"the module's lines call the app {count} times, not for the press and the release")
    config.write_text(SETTINGS % (2 * w, 2 * h, check.FREE) + binds)
    mesa = os.environ["CHECK_MESA"]
    drawing = {
        "LD_PRELOAD": os.environ["CHECK_NODRM"],
        "__EGL_VENDOR_LIBRARY_FILENAMES": f"{mesa}/share/glvnd/egl_vendor.d/50_mesa.json",
        "LIBGL_DRIVERS_PATH": f"{mesa}/lib/dri",
    }
    for name in ("__EGL_VENDOR_LIBRARY_FILENAMES", "LIBGL_DRIVERS_PATH"):
        ENV[name] = drawing[name]  # Ghostty and Firefox draw with it as well
    ENV["LIBGL_ALWAYS_SOFTWARE"] = "1"
    ENV["XDG_CURRENT_DESKTOP"] = "Hyprland"
    alone = {f"HYPRLAND_NO_SD_{what}": "1" for what in ("NOTIFY", "VARS", "TARGET")}
    start("hyprland", ["Hyprland", "--config", str(config)], LIBSEAT_BACKEND="seatd", **drawing, **alone)
    socket = wait("Hyprland's socket", lambda: next(RUN.glob("hypr/*/.socket.sock"), None), 60)
    ENV["HYPRLAND_INSTANCE_SIGNATURE"] = socket.parent.name
    wait("Hyprland answers", lambda: hypr("version"), 60)
    run("hyprctl", "output", "create", "headless", "DESK")
    wait("a screen", lambda: hypr("monitors"), 30)
    if errors := [e for e in hypr("configerrors") or [] if e]:
        raise Red(f"Hyprland finds errors in its settings: {errors}")
    ENV["WAYLAND_DISPLAY"] = next(p.name for p in RUN.glob("wayland-*") if p.suffix != ".lock")
    # The app's own questions to Hyprland are kept, with the answers.
    real = shutil.which("hyprctl", path=ENV["PATH"])
    ours = RUN / "bin/hyprctl"
    ours.parent.mkdir()
    ours.write_text(
        f'#!/bin/sh\nanswer=$({real} "$@"); code=$?\n'
        f'[ -z "$CHECK_APP" ] || printf "%s => %s\\n" "$*" "$answer" >> {ASKED}\n'
        'printf "%s\\n" "$answer"; exit $code\n'
    )
    ours.chmod(0o755)
    ENV["PATH"] = f"{ours.parent}:{ENV['PATH']}"
    # The bus and the sound of the desk, in a quiet room; the app's clicks go there.
    noise = random.Random(1)
    check.microphone(check.record("room.wav", [noise.randint(-57, 57) for _ in range(60 * check.RATE)]))
    person = Keyboard()
    told = RUN / "display"
    run("hyprctl", "dispatch", f"hl.dsp.exec_cmd(\"sh -c 'echo $DISPLAY > {told}'\")")
    display = wait("the desk's X server", lambda: told.exists() and told.read_text().strip(), 20)
    return person, Ghostty("ghostty"), Firefox("firefox"), Field("notes", GDK_BACKEND="x11", DISPLAY=display)


def pressed_by_hyprland(mods, since):
    """The paste key was Hyprland's own, for the window the yap began in; how many questions there are by now."""
    asked = ASKED.read_text().splitlines()
    sent = [line for line in asked[since:] if "send_shortcut" in line]
    if len(sent) != 1 or not sent[0].endswith("=> ok") or f'mods = "{mods}"' not in sent[0]:
        raise Red(f"Hyprland did not press {mods}+V once: {sent}")
    say(f"  Hyprland itself pressed {mods}+V")
    return len(asked)


def picture(name):
    """A picture of the whole screen, to look at."""
    run("grim", "-s", "1", OUT / f"look-{name}.png")


def walk():
    clip, ends = check.recording()
    say(f"a recording of {ends:.2f} s to the end of its last word")
    person, ghostty, firefox, notes = desk()
    check.tap = person.tap_super
    empty = texts()
    say(f"Hyprland {hypr('version')['version']}, the module's own lines for Super; {len(windows())} windows")

    check.configure()
    first = check.app("app", clip)
    wait("the app is ready", lambda: check.state() == "idle", 180)
    picture("desk")

    say("1. Super once, and Super twice for a shortcut")
    ghostty.focus()
    person.tap_super(1)
    time.sleep(1)
    person.super_and(20)  # T
    person.super_and(20)
    time.sleep(1)
    if (now := check.state()) != "idle":
        raise Red(f"one tap alone, or two shortcuts, started something: {now}")
    if (before := texts()) != empty:
        raise Red(f"the check's own keys went into a window: {before}")
    say("  neither started a yap")

    say("2. Super twice in Ghostty, the recording, Super once")
    check.begin()
    done = check.speech(ends)
    check.end_by_tap()
    took = check.landed(ghostty, before, done, 150)
    asked = pressed_by_hyprland("CTRL SHIFT", 0)
    say(f"  {took:.2f} s from the end of speech to the words")

    say("3. Super twice in a page in Firefox, the recording, quiet")
    firefox.focus()
    before = texts()
    check.begin()
    done = check.speech(ends)
    check.end_by_quiet(ends)
    took = check.landed(firefox, before, done, 150)
    asked = pressed_by_hyprland("CTRL", asked)
    say(f"  {took:.2f} s from the end of speech to the words, the quiet included")

    say("4. Super twice in a program that speaks X11, the recording, Super once")
    notes.focus()
    before = texts()
    check.begin()
    done = check.speech(ends)
    check.end_by_tap()
    check.landed(notes, before, done, 150)
    asked = pressed_by_hyprland("CTRL", asked)

    say("5. the person goes from Ghostty to Firefox while the words come, and comes back")
    check.reconfigure('[audio]\nquiet_end = "off"\n')
    ghostty.focus()
    before = texts()
    check.begin()
    check.speech(ends)
    firefox.focus()
    seen = []

    def shows(judge):
        if texts() != before:
            raise Red("the words were typed while the person was in another window")
        seen.append(check.popup())
        return judge(seen[-1])

    known = {w for w in words(check.SAID) if len(w) > 2}
    wait("words in the pop-up", lambda: shows(lambda t: len(known & set(words(t))) >= 2), 120)
    picture("words")
    say(f"  the pop-up showed {seen[-1]!r}")
    check.end_by_tap()
    wait("the pop-up says that the words wait", lambda: shows(lambda t: "go back" in t.lower()), 7)
    picture("waits")
    say(f"  then it showed {seen[-1]!r}")
    back = time.monotonic()
    ghostty.focus()
    check.landed(ghostty, before, back, 5)
    pressed_by_hyprland("CTRL SHIFT", asked)

    say("6. the settings")
    foot = lambda: "as you make them" in check.screen("settings", (SCREEN[0] // 2, 0, SCREEN[0] // 2, SCREEN[1])).lower()
    check.ask("settings")
    wait("the settings open", foot, 15)
    picture("settings")
    check.ask("settings toggle")
    wait("the settings close", lambda: not foot(), 10)
    say("  they opened and closed")

    say("7. the app is told to quit")
    first.send_signal(signal.SIGTERM)
    wait("the app quits", lambda: first.poll() is not None, 25)
    if first.returncode:
        raise Red(f"the app ended with {first.returncode} when told to quit")
    time.sleep(1)
    if left := check.of_the_app():
        raise Red(f"left running after the app quit: {left}")
    say("  it ended with 0 and left no process of its own")
    n = len(words(check.SAID))
    return f"on Hyprland {hypr('version')['version']}: words={n} of {n}, four times, in Ghostty, Firefox and on X11"


check.walk = walk

if __name__ == "__main__":
    sys.exit(check.main())
