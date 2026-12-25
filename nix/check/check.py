"""task check: Tap to Yap used the way a person uses it, on a screen nobody sees.

A headless Sway and a PipeWire of its own, a text field that speaks Wayland, one that speaks X11 and a terminal, the
packaged app with its default model.
The first yaps go through a microphone that PipeWire makes up, by the app's own command; those whose
times are judged have a recording in its place. The taps go through `taptoyap tap down|up`, as a compositor's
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
import itertools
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


class Keyboard:
    """The person's keyboard, plugged in for as long as this lives. No tool at hand holds a key down on a desk without
    devices, so it speaks the virtual keyboard's protocol itself (src/typing/virtual-keyboard.xml)."""

    MAP = b"""xkb_keymap {
        xkb_keycodes { include "evdev+aliases(qwerty)" }; xkb_types { include "complete" };
        xkb_compat { include "complete" }; xkb_symbols { include "pc+us+inet(evdev)" };
    };\0"""

    def __init__(self):
        self.wire = socket.socket(socket.AF_UNIX)
        self.wire.connect(str(RUN / ENV["WAYLAND_DISPLAY"]))
        self.answers = self.wire.makefile("rb")
        # Object 1 is the display. Ours: 2 the registry, 3 an answer, 4 the seat, 5 the manager, 6 the keyboard.
        self.ask(1, 1, 2)
        offers = self.answered()
        for number, what in ((4, b"wl_seat"), (5, b"zwp_virtual_keyboard_manager_v1")):
            named = struct.pack("<I", len(what) + 1) + what + b"\0" * (4 - len(what) % 4)
            name = re.search(b"(....)" + re.escape(named), offers, re.S)[1]
            self.ask(2, 0, name + named, 1, number)
        self.ask(5, 0, 4, 6)
        with tempfile.TemporaryFile(buffering=0) as file:
            file.write(self.MAP)
            self.ask(6, 0, 1, len(self.MAP), fds=[file.fileno()])
        self.answered()

    def ask(self, target, request, *args, fds=()):
        body = b"".join(a if isinstance(a, bytes) else struct.pack("<I", a) for a in args)
        head = struct.pack("<II", target, (8 + len(body)) << 16 | request)
        socket.send_fds(self.wire, [head + body], fds)

    def answered(self):
        """What the compositor says until it has seen all that was asked."""
        self.ask(1, 0, 3)
        said = b""
        while True:
            who, what = struct.unpack("<II", self.answers.read(8))
            body = self.answers.read((what >> 16) - 8)
            if who == 3:
                return said
            if who == 1 and what & 0xFFFF == 0:
                raise Red(f"the desk took no keyboard from the check: {body!r}")
            said += body

    def hold_super(self, down):
        self.ask(6, 1, 0, 125, down)
        self.ask(6, 2, 64 * down, 0, 0, 0)
        self.answered()


class Field:
    """A window that takes text, and a log of what it got and when."""

    def __init__(self, name, args=None, **env):
        self.name, self.log = name, OUT / f"{name}.text"
        self.pid = start(name, args or ["check-field", name, str(self.log)], **env).pid
        self.id = wait(f"the window {name}", lambda: windows().get(self.pid), 30)["id"]
        fields.append(self)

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


class Terminal(Field):
    """A program in a terminal, which reads what is pasted without waiting for Enter: nobody presses that."""

    def __init__(self, name):
        keeps = ["sh", "-c", 'stty raw -echo; exec cat > "$0"', str(OUT / f"{name}.text")]
        super().__init__(name, ["foot", *keeps])

    def changes(self):
        if text := self.log.read_text(errors="replace") if self.log.exists() else "":
            yield self.log.stat().st_mtime - time.time() + time.monotonic(), text


fields = []


def texts():
    """What each window holds."""
    return {field.name: field.text() for field in fields}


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


def ask(line):
    """The app's own answer to a line on its socket, nothing while none runs."""
    try:
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(120)
            s.connect(str(RUN / "taptoyap.sock"))
            s.sendall(f"{line}\n".encode())
            return s.makefile().readline()
    except (FileNotFoundError, ConnectionError):
        return ""


def status():
    return dict(f.split("=", 1) for f in ask("status").split() if "=" in f) or None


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


def reconfigure(extra):
    configure(extra)
    code, _, err = run(BIN, "reload")
    if code:
        raise Red(f"taptoyap reload failed: {err.strip()}")


def app(name, clip=None):
    """Start the app, every call that can address another machine recorded in OUT/name.calls. A `clip`
    goes in place of its microphone, and then its log also has the words of each reading.
    `-D` leaves the app this process's own child, and `-E` marks the app but not strace. The app is
    stopped at these calls alone (`--seccomp-bpf`), so the model runs at its own speed."""
    record = ["strace", "-D", "-f", "-q", "--seccomp-bpf", "-e", f"trace={','.join(CALLS)}"]
    record += ["-e", "signal=none", "-o", str(OUT / f"{name}.calls")]
    record += ["-E", f"CHECK_APP={RUN}"]
    clip = {"TAPTOYAP_WAV": str(clip), "TAPTOYAP_TRACE": "1"} if clip else {}
    return start(name, [*record, BIN, "run"], **clip)


def clipboard():
    return run("wl-paste", "--no-newline")[1]


def copy_something_else():
    # Not `run`: wl-copy leaves a server behind that would hold its pipes open.
    quiet = {"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}
    subprocess.run(["wl-copy", COPIED], env=ENV, timeout=10, **quiet)
    wait("the clipboard takes something else", lambda: clipboard() == COPIED, 3)


def begin():
    copy_something_else()
    if (now := state()) != "idle":
        raise Red(f"the app is {now}, not idle, before the double tap")
    tap(2)
    # Its clock runs by the sound it gets, so an app that is deaf goes no further than this.
    hears = lambda now: now and now["state"] == "listening" and int(now["elapsed_ms"]) > 0
    wait("a double tap starts a yap that hears", lambda: hears(status()), 5)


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
    lines = log([name for name in procs if name.startswith("app")][-1]).splitlines()
    bad = [line for line in lines if line.startswith("taptoyap: engine: ")]
    if bad or not any(line.startswith("taptoyap: a yap ended after ") for line in lines):
        raise Red(f"the final reading failed: {bad or 'the log has none'}")


def landed(field, before, since, within):
    """The yap's words are in `field`, right and once, and in no other window; how long after `since`
    they came. `before` is what the windows held."""

    def came():
        now = texts()
        if other := [name for name in now if name != field.name and now[name] != before[name]]:
            raise Red(f"the words went into {other[0]}, the yap began in {field.name}")
        return now[field.name] != before[field.name]

    wait(f"the words reach {field.name}", came, within)
    at = next(at for at, text in field.changes() if len(text) > len(before[field.name]))
    time.sleep(2)  # what comes twice comes by now
    came()
    new = field.text().removeprefix(before[field.name])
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
    say("  every word, once, in no other window, and on the clipboard in place of what was there")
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


# The microphone: what is played into `air` is what it hears. The app's clicks go to `speakers`.
SOUND = """
context.objects = [ { factory = adapter args = { factory.name = support.null-audio-sink node.name = speakers
  media.class = Audio/Sink audio.position = [ FL FR ] priority.session = 1009 } } ]
context.modules = [ { name = libpipewire-module-loopback args = { audio.position = [ MONO ]
  capture.props = { node.name = air media.class = Audio/Sink priority.session = 1 }
  playback.props = { node.name = microphone media.class = Audio/Source priority.session = 2009 } } } ]
"""


def microphone(room):
    """PipeWire with a microphone in a room that sounds like `room`, from here on."""
    conf = RUN / "config/pipewire/pipewire.conf.d/microphone.conf"
    conf.parent.mkdir(parents=True)
    conf.write_text(SOUND)
    # A bus for these two alone: the app has none here, so it has no tray either.
    bus = {"DBUS_SESSION_BUS_ADDRESS": f"unix:path={RUN}/bus"}
    start("bus", ["dbus-daemon", "--nofork", f"--config-file={os.environ['CHECK_BUS']}", f"--address=unix:path={RUN}/bus"])
    wait("the session's bus", (RUN / "bus").exists, 10)
    start("pipewire", ["pipewire"], **bus)
    wait("PipeWire", (RUN / "pipewire-0").exists, 10)
    start("wireplumber", ["wireplumber"], **bus)
    wait("the microphone", lambda: '"microphone"' in run("pw-dump")[1], 20, every=0.5)
    start("room", ["sh", "-c", f"while pw-play --target air {room}; do :; done"])


# The walk.


def desk():
    config = RUN / "sway.conf"
    w, h = SCREEN
    config.write_text(
        "xwayland enable\n"
        f"output * mode --custom {w * 2}x{h * 2}@60Hz scale 2\n"  # twice the size, for the OCR
        "default_border none\n"
        "focus_follows_mouse no\n"
        f"gaps bottom {FREE}\n"
    )
    start("sway", ["sway", "-c", str(config)])
    wait("the compositor answers", lambda: sway("-t", "get_outputs"), 30)
    ENV["WAYLAND_DISPLAY"] = next(p.name for p in RUN.glob("wayland-*") if p.suffix != ".lock")
    # A desk without a keyboard gives no window the focus for keys, and the first paste key is lost.
    person = Keyboard()
    keyboard = lambda: any(i["type"] == "keyboard" for i in sway("-t", "get_inputs") or [])
    wait("a keyboard on the desk", keyboard, 10)
    told = RUN / "display"
    sway("exec", f"sh -c 'echo $DISPLAY > {told}'")
    display = wait("the desk's X server", lambda: told.exists() and told.read_text().strip(), 20)
    return person, Field("letter"), Field("notes", GDK_BACKEND="x11", DISPLAY=display), Terminal("terminal")


def walk():
    clip, ends = recording()
    say(f"a recording of {ends:.2f} s to the end of its last word")
    person, letter, notes, terminal = desk()

    configure()
    # A quiet room, -60 dBFS: digital silence is easier than any microphone makes it.
    noise = random.Random(1)
    microphone(record("room.wav", [noise.randint(-57, 57) for _ in range(60 * RATE)]))
    first = app("app")
    wait("the app is ready", lambda: state() == "idle", 180)

    say("1. one tap, then a double tap with nothing said")
    letter.focus()
    before = texts()
    tap(1)
    time.sleep(1)
    if (now := state()) != "idle":
        raise Red(f"one tap alone started something: {now}")
    begin()
    end_by_quiet(0, FIRST_WORD)
    time.sleep(2)
    if texts() != before or clipboard() != COPIED:
        raise Red(f"silence typed something: {texts()!r}, the clipboard {clipboard()!r}")
    say("  one tap started nothing; silence typed nothing and left the clipboard alone")

    say("2. a double tap, the recording played to the microphone, a tap")
    begin()
    code, _, err = run("pw-play", "--target", "air", clip)
    if code:
        raise Red(f"the check could not play the recording: {err.strip()}")
    done = time.monotonic()
    time.sleep(0.5)  # the last of it is on its way to the app
    end_by_tap()
    landed(letter, before, done, 150)

    say("3. a second start of the app, which takes over and does all that follows")
    began = time.monotonic()
    second = app("app-2", clip)
    wait("the first app leaves", lambda: first.poll() is not None, 40)
    if first.returncode:
        raise Red(f"the first app ended with {first.returncode}")
    if told := {"fellow", "americans", "country"} & set(words(log("app"))):
        raise Red(f"what the app or its speech library printed holds words of the yap: {told}")
    wait("the second app is ready", lambda: state() == "idle", 180)
    chip = bool(glob.glob("/dev/dri/renderD*")) and "using the CPU" not in log("app-2")
    say(f"  the first left with 0, the second answers after {time.monotonic() - began:.1f} s")
    say("  no word of the yap is in what the first and its speech library printed")
    say(f"  the model runs on {'a graphics chip' if chip else 'the CPU'}")
    # The keyboard of the last paste took this desk's key map along, so this app has been told none.
    foot = lambda: "as you make them" in popup().lower()  # the settings' last line
    ask("settings")
    wait("the settings open on a desk without a key map", foot, 10)
    ask("settings toggle")
    wait("the settings close", lambda: not foot(), 10)
    say("  the settings opened before the desk had told the app a key map, and closed")

    say("4. a double tap in a terminal, the recording in place of the microphone, a tap; Super is held down")
    terminal.focus()
    before = texts()
    begin()
    done = speech(ends)
    end_by_tap()
    person.hold_super(True)
    by_tap = landed(terminal, before, done, 150)
    person.hold_super(False)
    say(f"  {by_tap:.2f} s from the end of speech to the words in the terminal")

    say("5. a double tap in a program that speaks X11, the recording, quiet; Super is held down")
    notes.focus()
    before = texts()
    begin()
    done = speech(ends)
    end_by_quiet(ends)
    person.hold_super(True)
    by_quiet = landed(notes, before, done, 150)
    person.hold_super(False)
    say(f"  {by_quiet:.2f} s from the end of speech to the words, the quiet included")

    say("6. the person goes to another window while the words come, and comes back")
    # Only a tap ends this one, so that a slow machine has the time to show words.
    reconfigure('[audio]\nquiet_end = "off"\n')
    letter.focus()
    before = texts()
    begin()
    speech(ends)
    notes.focus()
    seen = []

    def shows(judge):
        if texts() != before:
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
    landed(letter, before, back, 5)

    say("7. the same with the small pop-up, and the person does not come back")
    reconfigure('[audio]\nquiet_end = "off"\n[ui]\npopup = "minimal"\n')
    before = texts()
    begin()
    speech(ends)
    notes.focus()
    end_by_tap()
    wait("the pop-up says where the words are", lambda: shows(lambda t: "clipboard" in t.lower()), 150)
    say(f"  the pop-up showed {seen[-1]!r}")
    if n := wrong(held := clipboard()):
        raise Red(f"{n} words are wrong on the clipboard: {held!r}")
    copy_something_else()  # the app's `wl-copy` stays for as long as it has the words to give

    say("8. the app is told to quit")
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

    if ENGINE == "cohere":
        say("9. the app is asked for the words of the recording, with lists of names and without")
        listed(clip)

    if chip and max(by_tap, by_quiet - QUIET_END) > WAIT_AT_MOST:
        raise Red(f"slow: tap {by_tap:.2f} s, quiet {by_quiet:.2f} s; {WAIT_AT_MOST:g} s is the most")
    return (
        (f"engine={ENGINE} " if ENGINE else "")
        + f"tap={by_tap:.2f}s quiet={by_quiet:.2f}s words={len(words(SAID))} of {len(words(SAID))}, four times, "
        + "on Wayland, in a terminal and on X11, "
        + ("chip=yes" if chip else "chip=no (the model runs on the CPU: words judged, speed not)")
    )


def reads(clip, right, terms, chip=False):
    """What the app writes of `clip` with this words list, while "Write names right" is on or not. With
    `chip` on Mesa's software graphics chip: the speech library takes it only when it is named, and is
    asked to go easy on it, as its makers do."""
    configure("[typing]\nfix_names = true\n" if right else "")
    lines = [json.dumps({"term": term}) + "\n" for term in terms]
    CONFIG.with_name("words.jsonl").write_text("".join(lines))
    env = dict(ENV)
    if chip:
        env |= {"GGML_VK_VISIBLE_DEVICES": "0", "GGML_VK_DISABLE_F16": "1", "GGML_VK_DISABLE_COOPMAT": "1"}
    with open(clip, "rb") as sound:
        done = subprocess.run([BIN, "read"], env=env, stdin=sound, capture_output=True, timeout=600)
    said = done.stderr.decode(errors="replace")
    if done.returncode or chip and "using cpu backend" in said:
        raise Red(f"taptoyap read failed: {said.strip()[-600:]}")
    return done.stdout.decode()


def listed(clip):
    """Cohere is told the listed words while "Write names right" is on, and never else: a word it hears
    comes as the listed one near it, here a misspelt one, of three such at least one. A word that has a
    listed one's letters already stays as it was, whatever the capitals. The odd list is there to break its
    library: letters it has no pieces for, marks alone, a very long word, a sign of its own, and more words
    than it is told. On a graphics chip, as in every Mac, the library keeps one graph for all the steps of
    a reading; the same words must come out of it."""
    plain = reads(clip, False, [])
    capitals, near = ["AMERICANS", "COUNTRY", "FELLOW"], ["AMERIKANS", "CONTRY", "FELLOE"]
    odd = ["\N{LEMON}", "\u6ab8\u6aac", "Dvor\u030ca\u0301k", "\u200d", "...", "Q" * 3000, "<|endoftext|>"]
    odd += [f"Quorv{a}n{b}z" for a in "aeiouy" for b in range(120)]
    for what, right, terms, same, chip in (
        ("near words, the switch off", False, near, True, False),
        ("an empty list, the switch on", True, [], True, False),
        ("the words themselves in capitals, the switch on", True, capitals, True, False),
        ("near words, the switch on", True, near, False, False),
        (f"{len(odd)} odd words, the switch on", True, odd, True, False),
        ("an empty list, the switch on, a software chip", True, [], True, True),
        ("near words, the switch on, a software chip", True, near, False, True),
    ):
        begun = time.monotonic()
        got = reads(clip, right, terms, chip)
        say(f"  {what}, {time.monotonic() - begun:.1f} s: {got.strip()!r}")
        both = itertools.zip_longest(plain.split(), got.split(), fillvalue="")
        new = {b.strip(".,") for a, b in both if a != b}
        if (got == plain) != same or not new <= set(terms):
            raise Red(f"{what}: {got!r}, and without a list {plain!r}")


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
    for field in fields:
        say(f"the window {field.name}, each change: {[text for _, text in field.changes()]}")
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


if __name__ == "__main__":
    sys.exit(main())
