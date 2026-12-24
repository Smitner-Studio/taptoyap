"""task check: Tap to Yap used the way a person uses it, on a screen nobody sees.

A headless Sway of its own, two GTK text fields, the packaged app with its default model, and a
recording in place of the microphone. The taps go through `taptoyap tap down|up`, as a compositor's
binds send them. The last line is `check: ok ...` with the times, or `check: red: ...`.

The recording is President Kennedy's inaugural address of 1961-01-20, a work of the US government
in the public domain, as whisper.cpp ships it (samples/jfk.wav). Every speech model has read it, so
it proves the way from sound to field, not how well the model hears.

Usage: check.py BIN OUT [ENGINE]     BIN is the packaged taptoyap; OUT is emptied and keeps the logs;
ENGINE is an `engine.name` of its config, the app's default if absent.
Needs what the flake's `check` shell gives. Exit: 0 ok, 1 red.
"""

import glob
import ipaddress
import json
import math
import os
import random
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time
import wave
from pathlib import Path

SAID = (
    "And so my fellow Americans ask not what your country can do for you "
    "ask what you can do for your country"
)
QUIET_END = 3.0  # the app's default `audio.quiet_end`
FIRST_WORD = 10.0  # how long the app waits for one before that counts
# On the clipboard before each yap. Every yap says the same words, so without it the last yap's,
# still there, would pass for this one's.
COPIED = "copied before the yap"
# With a graphics chip only, after the tap or the quiet. Not a goal: no wait was measured there yet,
# so this catches an app that is stuck, and the times are printed to be read.
WAIT_AT_MOST = 10.0
WHOLE_CHECK = 15 * 60
RATE = 16_000
SCREEN = (640, 360)  # small, since its pictures live in /dev/shm, which a container keeps small
FREE = 140  # the foot of the screen, kept clear of windows: only the pop-up is there

BIN, OUT = sys.argv[1], Path(sys.argv[2])
ENGINE = sys.argv[3] if len(sys.argv) > 3 else None


class Red(Exception):
    pass


def say(line):
    print(f"check: {line}", flush=True)


# The session: everything it reads and writes is its own, so nothing of the person's is touched.

# A tmpfs, as a real runtime directory is: the app finds an older instance through /proc/locks,
# whose device numbers are not `stat`'s on every filesystem.
SHM = "/dev/shm" if os.access("/dev/shm", os.W_OK) else None
RUN = Path(tempfile.mkdtemp(prefix="yap-", dir=SHM))
CONFIG = RUN / "config/taptoyap/config.toml"
ENV = {
    "PATH": os.environ["PATH"],
    "LANG": "C.UTF-8",
    "HOME": str(RUN),
    "XDG_RUNTIME_DIR": str(RUN),
    "XDG_CONFIG_HOME": str(RUN / "config"),
    "XDG_STATE_HOME": str(RUN / "state"),
    "XDG_CACHE_HOME": str(RUN / "cache"),
    "XDG_DATA_HOME": str(RUN / "data"),
    "SWAYSOCK": str(RUN / "sway.sock"),
    "WLR_BACKENDS": "headless",
    "WLR_RENDERER": "pixman",
    "WLR_LIBINPUT_NO_DEVICES": "1",
    "GDK_BACKEND": "wayland",
    "GSK_RENDERER": "cairo",
    "GTK_A11Y": "none",
    "FONTCONFIG_FILE": os.environ["CHECK_FONTS"],
    # The pop-up needs a Vulkan device; the speech model takes none that is a CPU.
    "VK_ADD_DRIVER_FILES": ":".join(glob.glob(os.environ["CHECK_VULKAN"] + "/lvp_icd*.json")),
}
procs = {}


def start(name, args, **env):
    """Start a program that stays; what it prints is in OUT/name.log."""
    with open(OUT / f"{name}.log", "wb") as log:
        procs[name] = subprocess.Popen(
            args, env=ENV | env, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT
        )
    return procs[name]


def run(*args, **env):
    done = subprocess.run(
        [str(a) for a in args], env=ENV | env, stdin=subprocess.DEVNULL, capture_output=True, timeout=60
    )
    return done.returncode, done.stdout.decode(errors="replace"), done.stderr.decode(errors="replace")


def wait(what, ready, within, every=0.05):
    """What `ready` returns once it is true."""
    end = time.monotonic() + within
    while True:
        if got := ready():
            return got
        if time.monotonic() > end:
            raise Red(f"{what}: not within {within:g} s")
        for name, p in procs.items():
            if p.poll() not in (None, 0):
                raise Red(f"{what}: {name} ended with {p.returncode}")
        time.sleep(every)


def sway(*args):
    code, out, err = run("swaymsg", "-r", *args)
    return json.loads(out) if code == 0 else None


def windows(node=None):
    """The compositor's windows by process id."""
    node = node or sway("-t", "get_tree") or {}
    found = {node["pid"]: node} if node.get("pid") else {}
    for child in node.get("nodes", []) + node.get("floating_nodes", []):
        found |= windows(child)
    return found


class Field:
    def __init__(self, name):
        self.name, self.log = name, OUT / f"{name}.text"
        self.pid = start(name, ["check-field", name, str(self.log)]).pid
        self.id = wait(f"the field {name}", lambda: windows().get(self.pid), 30)["id"]

    def changes(self):
        """(time, text) for each time its text changed."""
        lines = self.log.read_text().splitlines() if self.log.exists() else []
        for line in lines:
            at, _, text = line.partition(" ")
            raw = text.encode("latin1").decode("unicode_escape").encode("latin1")
            yield int(at) / 1e6, raw.decode(errors="replace")

    def text(self):
        return ([""] + [text for _, text in self.changes()])[-1]

    def focus(self):
        sway(f"[con_id={self.id}] focus")
        wait(f"the focus on {self.name}", lambda: windows().get(self.pid, {}).get("focused"), 5)


def screen(name, area):
    """What a person reads in `area` (x, y, width, height) of the screen, by OCR."""
    picture = OUT / f"{name}.png"
    x, y, w, h = area
    code, _, err = run("grim", "-g", f"{x},{y} {w}x{h}", picture)
    if code:
        return f"(no picture: {err.strip()})"
    # One thread: the speech model may want the rest.
    _, text, _ = run("tesseract", picture, "-", "--psm", "11", OMP_THREAD_LIMIT="1")
    return " ".join(text.split())


def popup():
    return screen("popup", (0, SCREEN[1] - FREE, SCREEN[0], FREE))


# The app, through what a person or their compositor calls.


def status():
    """The app's own answer to `status`, None while none runs."""
    try:
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(120)
            s.connect(str(RUN / "taptoyap.sock"))
            s.sendall(b"status\n")
            line = s.makefile().readline()
    except (FileNotFoundError, ConnectionError):
        return None
    return dict(f.split("=", 1) for f in line.split() if "=" in f) or None


def state():
    return (status() or {}).get("state")


def tap(times):
    """Tap Super: a process for each press and release, as binds start them."""
    began, sent = time.monotonic(), []
    for i in range(times):
        for verb, at in (("down", 0.18 * i), ("up", 0.18 * i + 0.07)):
            time.sleep(max(0, began + at - time.monotonic()))
            sent.append(subprocess.Popen([BIN, "tap", verb], env=ENV))
    for p in sent:
        p.wait(20)


def configure(extra=""):
    # The earbud reader would take a real earbud of the machine's; the rest is the default.
    CONFIG.parent.mkdir(parents=True, exist_ok=True)
    engine = f'[engine]\nname = "{ENGINE}"\n' if ENGINE else ""
    CONFIG.write_text(f"[trigger]\nbluetooth_tap = false\n{engine}{extra}")


def app(name, clip):
    """Start the app, with every call that can address another machine recorded in OUT/name.calls.
    `-D` leaves the app this process's own child, and `-E` marks the app but not strace. The app is
    stopped at these calls alone (`--seccomp-bpf`), so the model runs at its own speed."""
    record = ["strace", "-D", "-f", "-q", "--seccomp-bpf", "-e", f"trace={','.join(CALLS)}"]
    record += ["-e", "signal=none", "-o", str(OUT / f"{name}.calls")]
    record += ["-E", f"CHECK_APP={RUN}"]
    return start(name, [*record, BIN, "run"], TAPTOYAP_WAV=str(clip), TAPTOYAP_TRACE="1")


def clipboard():
    return run("wl-paste", "--no-newline")[1]


def begin():
    # Not `run`: wl-copy leaves a server behind that would hold its pipes open.
    quiet = {"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}
    subprocess.run(["wl-copy", COPIED], env=ENV, timeout=10, **quiet)
    wait("the clipboard takes something else", lambda: clipboard() == COPIED, 3)
    if (now := state()) != "idle":
        raise Red(f"the app is {now}, not idle, before the double tap")
    tap(2)
    wait("a double tap starts a yap", lambda: state() == "listening", 3)


def end_by_tap():
    """End the yap, and see that it was the tap: well before the quiet could. The app answers no
    question while it reads the yap, so an answer that comes late says that it had ended."""
    if (now := state()) != "listening":
        raise Red(f"the yap ended before the tap (state {now})")
    tap(1)
    wait("the tap ends the yap", lambda: state() != "listening", 1)


def end_by_quiet(since, quiet=QUIET_END):
    """See the yap through to its end, which must come `quiet` of heard audio after `since`."""
    last = 0.0
    while (now := status()) and now["state"] == "listening":
        last = int(now["elapsed_ms"]) / 1000
        if last > since + quiet + 5:
            raise Red(f"the yap still runs {last - since:.2f} s into the quiet, {quiet:g} s is the rule")
        time.sleep(0.01)
    if not quiet - 0.5 <= last - since <= quiet + 1:
        raise Red(f"the yap ended {last - since:.2f} s into the quiet, {quiet:g} s is the rule")
    say(f"  the quiet ended it after {last - since:.2f} s, by the audio the app heard")


def speech(ends):
    """The moment the app has heard the last word, which `ends` that far into the recording."""

    def over():
        now = status()
        if now and now["state"] != "listening":
            raise Red(f"the yap ended by itself before the speech did (state {now['state']})")
        return now and int(now["elapsed_ms"]) / 1000 >= ends

    wait("the speech is heard to its end", over, ends + 30, every=0.01)
    return time.monotonic()


# The judges.


def words(text):
    return re.findall(r"[a-z']+", text.lower().replace("\u2019", "'"))


def wrong(text):
    """How many words were added, lost or changed."""
    want = words(SAID)
    row = list(range(len(want) + 1))
    for i, got in enumerate(words(text), 1):
        last, row = row, [i]
        for j, w in enumerate(want, 1):
            row.append(min(last[j] + 1, row[-1] + 1, last[j - 1] + (got != w)))
    return row[-1]


def read_whole():
    """The final reading worked. When it fails the app types the pop-up's guesses instead, which can
    be the same words, and says so in its log."""
    lines = log("app-2").splitlines()
    finals = [line for line in lines if line.startswith("trace final ")]
    bad = [line for line in finals if "-> Ok(" not in line]
    bad += [line for line in lines if line.startswith("taptoyap: engine: ")]
    if bad or not finals:
        raise Red(f"the final reading failed: {bad or 'the log has none'}")


def landed(field, other, before, since, within):
    """The yap's words are in `field`, right and once, and nowhere else; how long after `since`
    they came. `before` is what the two fields held."""

    def came():
        if other.text() != before[1]:
            raise Red(f"the words went into {other.name}, the yap began in {field.name}")
        return field.text() != before[0]

    wait(f"the words reach {field.name}", came, within)
    at = next(at for at, text in field.changes() if len(text) > len(before[0]))
    time.sleep(2)  # what comes twice comes by now
    came()
    text = field.text()
    new = text.removeprefix(before[0])
    say(f"  {field.name} got {new!r}")
    if at < since:
        raise Red(f"the words came {since - at:.2f} s too early")
    if "\n" in new:
        raise Red("Enter was pressed after the words: a terminal would have run them")
    read_whole()
    if n := wrong(new):
        raise Red(f"{n} words are wrong: {new!r}")
    if (held := clipboard()) != new:
        raise Red(f"the clipboard does not hold the words: {held!r}")
    say(f"  every word, once, not in {other.name}, and on the clipboard in place of what was there")
    return at - since


# What names an address, and io_uring, which could connect with no call that is seen here.
CALLS = ("connect", "sendto", "sendmsg", "sendmmsg", "io_uring_setup")
# A question to nscd (glibc's nscd-client.h: version 2, then the type) about a host, by name or
# address. Its others, about users and groups, are harmless, and without nscd none is sent.
ASKS_NSCD = re.compile(r'\d+, "\\2\\0\\0\\0\\([4-7]|r|16)\\0\\0\\0')
# The machine's own services the app or a program it runs may ask: the system bus, PipeWire, nscd.
# Whatever else listens on a Unix socket could call out for the app. (`/var/run` is `/run`.)
SERVICES = {
    "/run/dbus/system_bus_socket",
    "/run/pipewire/pipewire-0",
    "/run/pipewire/pipewire-0-manager",
    "/run/nscd/socket",
}


def stays_here(family, rest):
    """Whether an address, as strace writes it, is on this machine and one the app may call: in the
    check's own runtime directory, or one of `SERVICES`. A name lookup leaves the machine."""
    if family == "AF_NETLINK":
        return True
    if family == "AF_UNIX":
        path = re.search(r'sun_path=(@?)"([^"]*)"', rest)
        if not path or path[1]:
            return False
        return path[2].startswith(f"{RUN}/") or path[2].removeprefix("/var") in SERVICES
    if not (at := re.search(r'"([0-9a-fA-F.:]+)"', rest)):
        return False
    address = ipaddress.ip_address(at[1])
    address = getattr(address, "ipv4_mapped", None) or address
    return address.is_loopback and "htons(53)" not in rest


def calls_nobody(name):
    """Judge the record of one start of the app: how many calls it holds and the Unix sockets they
    name. It must be whole, and hold what the app and a program it runs are known to call."""
    path, pid = OUT / f"{name}.calls", procs[name].pid
    ended = re.compile(rf"^{pid} +\+\+\+ (exited|killed)", re.M)
    wait(f"the record of {name}'s calls ends with it", lambda: path.exists() and ended.search(path.read_text()), 5)
    count, sockets = 0, set()
    for line in path.read_text().splitlines():
        # A call that was interrupted goes on in a line of its own, and `sendmmsg` has its addresses there.
        if not (call := re.match(rf"\d+ +(?:<\.\.\. )?({'|'.join(CALLS)})(\(| resumed>)(.*)", line)):
            continue
        begins, args = call[2] == "(", call[3]
        count += begins
        addresses = re.findall(r"\{sa_family=(\w+)([^}]*)\}", args)
        # `sendto` and its kin may name none: the socket was connected, which is a call of its own.
        unread = begins and not addresses and call[1] in ("connect", "io_uring_setup")
        if unread or ASKS_NSCD.match(args) or not all(stays_here(*a) for a in addresses):
            raise Red(f"{name} called out, or in a way not seen here: {line}")
        sockets |= {p.removeprefix(f"{RUN}/") for p in re.findall(r'sun_path=@?"([^"]*)"', args)}
    # The pop-up's thread asks the compositor for its window, and `swaymsg` which window has focus.
    if missing := {ENV["WAYLAND_DISPLAY"], "sway.sock"} - sockets:
        raise Red(f"the record of {name}'s calls lacks {missing}, so it proves nothing: {count} calls")
    return count, sockets


def both(a, b):
    return a.text(), b.text()


# The recording.


def record(name, samples):
    with wave.open(str(OUT / name), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(struct.pack(f"<{len(samples)}h", *samples))
    return OUT / name


def recording():
    """The clip, and when its last word ends. The person waits 0.6 s before speaking (the room is
    the clip's own, from one of its pauses); the digital silence at its start and the applause that
    begins at its end are cut off."""
    with wave.open(os.environ["CHECK_CLIP"], "rb") as w:
        raw = w.readframes(w.getnframes())
    pcm = struct.unpack(f"<{len(raw) // 2}h", raw)
    pcm = pcm[int(2.4 * RATE) : 3 * RATE] + pcm[int(0.06 * RATE) : int(10.4 * RATE)]
    frame = RATE // 50
    loud = [
        i
        for i in range(0, len(pcm) - frame, frame)
        if math.sqrt(sum(s * s for s in pcm[i : i + frame]) / frame) > 32768 * 10 ** (-25 / 20)
    ]
    return record("speech.wav", pcm), (loud[-1] + frame) / RATE


# The walk.


def desk():
    config = RUN / "sway.conf"
    w, h = SCREEN
    config.write_text(
        "xwayland disable\n"
        f"output * mode --custom {w * 2}x{h * 2}@60Hz scale 2\n"  # twice the size, for the OCR
        "default_border none\n"
        "focus_follows_mouse no\n"
        f"gaps bottom {FREE}\n"
    )
    start("sway", ["sway", "-c", str(config)])
    wait("the compositor answers", lambda: sway("-t", "get_outputs"), 30)
    ENV["WAYLAND_DISPLAY"] = next(p.name for p in RUN.glob("wayland-*") if p.suffix != ".lock")
    # A desk without a keyboard gives no window the focus for keys, and the first paste key is lost.
    # wtype counts its sleep in 32 bits of microseconds, so one long sleep would end early.
    start("keyboard", ["wtype", *["-s", "2000000"] * 2, "-k", "Shift_L"])
    keyboard = lambda: any(i["type"] == "keyboard" for i in sway("-t", "get_inputs") or [])
    wait("a keyboard on the desk", keyboard, 10)
    return Field("letter"), Field("notes")


def walk():
    clip, ends = recording()
    say(f"a recording of {ends:.2f} s to the end of its last word")
    letter, notes = desk()

    configure()
    # A quiet room, -60 dBFS: digital silence is easier than any microphone makes it.
    noise = random.Random(1)
    first = app("app", record("silence.wav", [noise.randint(-57, 57) for _ in range(2 * RATE)]))
    wait("the app is ready", lambda: state() == "idle", 180)

    say("1. one tap, then a double tap with nothing said")
    letter.focus()
    before = both(letter, notes)
    tap(1)
    time.sleep(1)
    if (now := state()) != "idle":
        raise Red(f"one tap alone started something: {now}")
    begin()
    end_by_quiet(0, FIRST_WORD)
    time.sleep(2)
    if both(letter, notes) != before or clipboard() != COPIED:
        raise Red(f"silence typed something: {both(letter, notes)!r}, the clipboard {clipboard()!r}")
    say("  one tap started nothing; silence typed nothing and left the clipboard alone")

    say("2. a second start of the app, which takes over and does all that follows")
    began = time.monotonic()
    second = app("app-2", clip)
    wait("the first app leaves", lambda: first.poll() is not None, 40)
    if first.returncode:
        raise Red(f"the first app ended with {first.returncode}")
    wait("the second app is ready", lambda: state() == "idle", 180)
    chip = bool(glob.glob("/dev/dri/renderD*")) and "using the CPU" not in log("app-2")
    say(f"  the first left with 0, the second answers after {time.monotonic() - began:.1f} s")
    say(f"  the model runs on {'a graphics chip' if chip else 'the CPU'}")

    say("3. a double tap, the recording, a tap")
    begin()
    done = speech(ends)
    end_by_tap()
    by_tap = landed(letter, notes, before, done, 150)
    say(f"  {by_tap:.2f} s from the end of speech to the words in the field")

    say("4. a double tap, the recording, quiet")
    before = both(letter, notes)
    begin()
    done = speech(ends)
    end_by_quiet(ends)
    by_quiet = landed(letter, notes, before, done, 150)
    say(f"  {by_quiet:.2f} s from the end of speech to the words, the quiet included")

    say("5. the person goes to another window while the words come, and comes back")
    # Only a tap ends this one, so that a slow machine has the time to show words.
    configure('[audio]\nquiet_end = "off"\n')
    code, _, err = run(BIN, "reload")
    if code:
        raise Red(f"taptoyap reload failed: {err.strip()}")
    before = both(letter, notes)
    begin()
    speech(ends)
    notes.focus()
    seen = []

    def shows(judge):
        if both(letter, notes) != before:
            raise Red("the words were typed while the person was in another window")
        seen.append(popup())
        return judge(seen[-1])

    known = {w for w in words(SAID) if len(w) > 2}
    wait("words in the pop-up", lambda: shows(lambda t: len(known & set(words(t))) >= 2), 120)
    say(f"  the pop-up showed {seen[-1]!r}")
    end_by_tap()
    wait("the pop-up says that the words wait", lambda: shows(lambda t: "go back" in t.lower()), 7)
    say(f"  then it showed {seen[-1]!r}")
    back = time.monotonic()
    letter.focus()
    landed(letter, notes, before, back, 5)

    say("6. the app is told to quit")
    if second.pid not in of_the_app():
        raise Red("the check cannot see the app's processes, so it could not see one left behind")
    second.send_signal(signal.SIGTERM)
    wait("the app quits", lambda: second.poll() is not None, 25)
    if second.returncode:
        raise Red(f"the app ended with {second.returncode} when told to quit")
    time.sleep(1)
    if left := of_the_app():
        raise Red(f"left running after the app quit: {left}")
    say("  it ended with 0 and left no process of its own")
    (one, some), (two, more) = calls_nobody("app"), calls_nobody("app-2")
    say(f"  {one} + {two} calls in its two starts, none to another machine directly; sockets: {sorted(some | more)}")

    if chip and max(by_tap, by_quiet - QUIET_END) > WAIT_AT_MOST:
        raise Red(f"slow: tap {by_tap:.2f} s, quiet {by_quiet:.2f} s; {WAIT_AT_MOST:g} s is the most")
    return (
        (f"engine={ENGINE} " if ENGINE else "")
        + f"tap={by_tap:.2f}s quiet={by_quiet:.2f}s words={len(words(SAID))} of {len(words(SAID))}, three times, "
        + ("chip=yes" if chip else "chip=no (the model runs on the CPU: words judged, speed not)")
    )


def of_the_app():
    """The app's processes and all that they started, by the mark `app` puts in its environment,
    which each child inherits. What the desk runs for itself has no such mark."""
    found = {}
    for p in Path("/proc").glob("[0-9]*"):
        try:
            if f"CHECK_APP={RUN}".encode() in (p / "environ").read_bytes().split(b"\0"):
                found[int(p.name)] = (p / "cmdline").read_bytes().replace(b"\0", b" ").decode().strip()
        except OSError:
            pass  # another user's, or gone
    return found


def log(name):
    path = OUT / f"{name}.log"
    return path.read_text(errors="replace") if path.exists() else ""


def explain():
    """All a reader needs who has only this output."""
    for name in ("letter", "notes"):
        path = OUT / f"{name}.text"
        say(f"the field {name}, each change: {path.read_text() if path.exists() else '(never opened)'}")
    if "WAYLAND_DISPLAY" in ENV:
        say(f"the pop-up's part of the screen reads: {popup()!r}")
        say(f"the screen reads: {screen('screen', (0, 0, *SCREEN))!r}")
        say(f"the clipboard: {clipboard()!r}")
        say(f"windows: {[(n['name'], n['focused']) for n in windows().values()]}")
    # The pop-up's toolkit fails without a word when it finds no device to draw with.
    say(f"Vulkan: {re.findall(r'deviceName *= (.*)', run('vulkaninfo', '--summary')[1])}")
    say(f"the app: {status()}")
    for name in procs:
        say(f"--- {name}.log, its end")
        print("\n".join(log(name).splitlines()[-60:]), flush=True)
    say(f"--- all of it, with the pictures, is in {OUT}")


PERSON = (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)


class Stopped(Red):
    pass


def leave_alone():
    """From here on no signal cuts the clean-up short."""
    for sig in PERSON:
        signal.signal(sig, signal.SIG_IGN)


def stop(sig, _):
    if sig == signal.SIGALRM:
        raise Red(f"not done within {WHOLE_CHECK // 60} minutes")
    leave_alone()
    raise Stopped(f"stopped by {signal.Signals(sig).name}")


def clean_up():
    leave_alone()
    signal.alarm(0)
    for p in reversed(procs.values()):
        p.terminate()
    for p in procs.values():
        try:
            p.wait(25)
        except subprocess.TimeoutExpired:
            p.kill()
    shutil.rmtree(RUN, ignore_errors=True)


def main():
    for sig in (signal.SIGALRM, *PERSON):
        signal.signal(sig, stop)
    signal.alarm(WHOLE_CHECK)
    try:
        shutil.rmtree(OUT, ignore_errors=True)
        OUT.mkdir(parents=True)
        verdict, code = f"ok {walk()}", 0
    except Exception as e:  # a fault of the check's own is no pass either
        verdict = f"red: {e}" if isinstance(e, Red) else f"red: the check itself failed: {e!r}"
        code = 1
        if not isinstance(e, Stopped):
            signal.alarm(60)
            try:
                explain()
            except Exception as e:
                say(f"and could not say more: {e!r}")
    finally:
        clean_up()
    say(verdict)
    return code


sys.exit(main())
