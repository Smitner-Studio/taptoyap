# Tap to Yap

A dictation app: tap an earbud or double-tap Super, speak, and the words are typed into the window
you were in. Rust, GPUI for the pop-up, ksni for the tray, transcribe.cpp for the speech engines
(Whisper by default, Parakeet as an option). Linux on Wayland first, NixOS specifically; no X11.
"How the code fits" below maps the code.

## Small and simple

Keep this repository small. Everything in it must give clear value or it is cut. Before adding
code, a crate, an option or a file, say what it gives and what it costs, and prefer deleting or
merging a mechanism over adding one. `task lint` prints a `size:` line (Rust lines, direct crates,
locked crates); say what grew and why.

## Settled behaviour

Change these only on purpose, never as a side effect.

- One binary, one process, one config file (`~/.config/taptoyap/config.toml`). The settings window
  owns it; Nix only seeds it.
- It never reads the keyboard. The earbud trigger reads only a Bluetooth AVRCP input device; the
  double-tap and Enter come from compositor binds that call `taptoyap tap` and `taptoyap sent`.
- Nothing leaves the machine unless an endpoint is configured, and then only to that address. No
  telemetry, no update check, no model downloads from the app.
- The pop-up shows the words as you speak (the server engine reads the yap whole at the end, so it
  shows none). The whole yap is typed once, when it ends: on a tap, on Enter, or after a few
  seconds of quiet. If another window has focus the pop-up stays and says so. The words stay on
  the clipboard after every paste, landed or not, and the clipboard as it was before is not put
  back; if the app never takes the paste, the pop-up says it went nowhere.
- No hard-coded phrase lists or text patches to hide model mistakes; fix the cause.
- The tidy-up through an endpoint fails open: on any error the words as heard are kept.

## Gates

Inside `nix develop`: `task lint` and `task test`, each with its exit code seen. A build that
compiles GPUI or transcribe.cpp needs several GB of memory; run one at a time. Every change adds a
line in `CHANGELOG.md` under Unreleased.

This repository is public. Nothing in it names a person, a home directory, a host, a ticket or a
private tool.

## How the code fits

One binary, one process, one config file (ruled: "dead simple, the UNIX philosophy"). Std threads
and channels, no async runtime (nothing here waits on many things at once: the core has one
channel, each other part has one thread). Crates: `serde`, `serde_json` and `toml` for the config
and the wire, `transcribe-cpp` for the local engines, `gpui` for the pop-up and settings window,
`ksni` for the tray, `libc` for the earbud grab.

No hold-to-talk, ever: a tap starts a yap; a second tap, or quiet, ends it.

Everything the build reads lives under `src/` (the pop-up's frames included) but for the README, whose "Tell your agent" and "Teach it your words" sections `taptoyap words` prints, so the package's file list, `Cargo.toml`, `Cargo.lock`, `README.md`, `src`, `tests`, cannot drift from the build.

### Modules

The concerns (capture, phrase, transcribe, tidy, type, triggers, ui) around one core, each in its own file or directory, each reaching the core only
through the seam named below (the core's `Handle` and `Bus`, `Engine`, `Capture`, `Sink`). A new config field goes in `config.rs`, the schema every part shares.
A test sits beside the code it judges; `tests/loop.rs` runs the whole loop on the stubs.

**`main.rs`** owns the verbs (`run`, `open`, `toggle`, `status`, `on`, `off`, `reload`, `settings`, `sent`, `tap`,
`listen`, `words`) and wires the parts together: it builds `core::Parts` from the config, starts the
typist, the clicks, the triggers and the UI, and on Quit waits for the typist to settle. Its seam
is the control socket for the short-lived verbs. No test of its own: `tests/loop.rs` drives the
same wiring.

**`core.rs`** (with `event.rs` and `control.rs`) is the one thread that owns the yap loop and the
state, `off`, `idle`, `listening` or `finishing`. Everything reaches it as one message on one
channel, so states cannot interleave. Its seams are `Handle` (`send` takes any `Command`, `toggle` and
`status` are the shorthands; `post` is fire-and-forget and the only call a UI thread makes; `hear` opens the
microphone for the settings window to watch, with no state change, click or text) and the `Bus`,
which publishes `Event`s (state, capture started, level, elapsed, talking, words, error, config) to
subscribers, the first being the current state and nothing else replayed. `control.rs` is the line
protocol over the Unix socket. Tested by `tests/loop.rs` (toggle and status over a real socket,
auto-end on quiet, off and on, reload, the text reaching the sink once, talking announced for
speech and not for the room, listening for the settings window showing the preview but typing and clicking
nothing, a yap ending it and it refused during a yap and while off) and by the unit tests of
the bus and the protocol parser.

**`config.rs`** is the schema of the one config file: every field, each with a default; unknown
fields are an error. `Config::load` reads it, `Config::save` validates and writes it. Tested by
its parse, default, refusal and round-trip tests.

**`persona.rs`** is the table of the figures the Full pop-up can show: one row each, with the name
the config takes (an unknown name is refused, listing the known ones), the label the settings picker
shows and the baked frames in `src/ui/popup/`. The config, the pop-up and the picker all read it,
so a new figure is its frames from the site's bake and one row. A figure is decoded the first time
it is wanted and kept (`full.rs`), so one nobody picks costs nothing and the pop-up and the settings
stage share one copy.

**`capture.rs`** owns where audio comes from. Its seam is `Capture::start`, which gives a guard
and pushes 16 kHz mono chunks through the core's `AudioTx` until the guard is dropped. The
microphone (`pw-cat`), a recorded clip (`TAPTOYAP_WAV`) and a stub all fit it. Tested by the clip
reader's unit test; the stub drives the loop test.

**`phrase.rs`** is the one judge of speech and quiet, with no model and no I/O. Its seam is
`Phrases` (`push`, `sealed`, `open`, `quiet`, `chunk_talking`, `speech`), fed by the core over every chunk, one
per yap. It decides what is a phrase, what is words, and how long the yap has been quiet. Tested
by its own unit tests on synthetic audio.

**`transcribe/`** owns speech to words. Its seam is `Engine::read(audio) -> text`, which knows
nothing of yaps but whether to be read whole (`whole_yap`: a server is asked once, at the end); `Transcriber` (`worker.rs`) is the worker thread that owns the one engine and
does the yap's reading: previews while it runs, the final reading at the end. A preview is read with `Engine::hear`, which also gives each word's confidence and place in the audio where the model times its words (`said.rs`; the worker then measures each word's loudness over its place, or, for a model that times none, gives a refresh's new words the loudness of the audio that came in since the last refresh), and the pop-up's line of words (`ui/line.rs`) draws them: the newest words dimmer, a loud word bold, a word the model was unsure of underlined, every word in a slot as wide as its bold form so nothing moves; the typed text is the plain `read`. Engines are
transcribe.cpp Parakeet and Whisper (`local.rs`), a server that reads the whole yap in one request
at the end and previews nothing (`server.rs`, over the `endpoint/` client), and a stub. Tested by
the worker's unit tests against the stub, the server engine's against a one-shot stub server.

**`tidy/`** owns the tidy-up. Its seam is
`Tidy::run(text) -> Result<text>`: the core holds an `Option<Tidy>` built from the config (and
rebuilt on reload), calls it once per yap over the final text, and on any `Err` types the words as
heard and reports the problem; the answer guard (`guard.rs`) refuses a reply that adds words, drops
half or answers the dictation. `endpoint/`, a directory of its own, is the OpenAI-compatible client both the tidy-up and the
server engine use: one authenticated POST, the key read from `key_file` on every call, no socket
without `endpoint.url`. `words/`, likewise, is the one place `words.jsonl` is read (the first 60 terms are Whisper's and the
server engine's prompt; the tidy-up takes terms and `said`, its guard the terms); `Config::load` reads it
onto `Config::words`, so a changed file rebuilds like a changed engine. Tested by the tidy-up's unit tests (it is built only when
asked for, and fails open on a bad status, a bad body, an unfinished answer, a timeout and a closed
port), the guard's, the key test of `endpoint/` and the words tests (bad lines, the cap, the parser against `words.schema.json`), all against a one-shot stub
server.

**`typing/`** owns where the yap's text goes. Its seam is `Sink` (`triggered`, `begin`, `sent`,
`end`), called by the core's thread with the whole yap once it is over. `TypingSink` is the app's
sink: one worker thread that owns a `Typist` (a state machine driven by the time passed in) over
a `Desk` (compositor, clipboard, virtual keyboard); `settle` waits until it owes nothing. If the
worker panics the process says so and exits non-zero, like the core's death, so the service restarts.
`StdoutSink` is `listen`'s: the text on one line. Tested by the typist's unit tests against a
stand-in desktop and by `tests/live_typing.rs`, which is opt-in (it needs a Wayland session).

**`trigger/`** owns the Bluetooth earbud reader (`evdev.rs` decides which devices count). It
touches the core through `Handle` and the event stream. The double-tap rule for Super is the
core's (`tap.rs`, pure state, driven on `tap down|up`). Tested by the unit tests of the device
filter, the tap rule and the reader.

**`ui/`** owns everything shown or heard: the pop-up (`popup.rs` is its window and its fade; the card it
draws, `card.rs`, is the one drawing of the pop-up, which the settings panel's stage calls as well; two
styles: the minimal capsule,
and the Full card whose figure, `full.rs`, stands by in the dark and lights up while words arrive or the phrase judge hears the speaker
talking (`Event::Talking`, which an engine with no preview words still gets), and turns its head
toward the pointer (up to 30 degrees to each side and 15 up or down), asked of Hyprland's own socket
every frame by `pointer.rs` off the UI thread (no Hyprland or any error: it faces front), the head
carried by a critically damped spring through a grid of baked poses with a mouth sprite on each; its
art is baked images in `src/ui/popup/` (see `persona.rs`, `popup/README.md`)), the tray
(`tray.rs`), the settings panel (`settings.rs`, the one writer of the config file: a layer-shell panel in the
screen's bottom right corner above the bar, which the tray's Settings item opens and closes, and which closes when
the keyboard leaves it; its model box asks the tidy-up server's `/models` off the UI thread; at its top the stage
draws the pop-up and "Hear me", which, clicked on, has the core open the microphone so it moves with your voice,
until a second click, the yap's quiet, a real yap or the window ends it) and the three
quiet clicks (`sounds.rs`). It touches the core through the event stream and `Handle::post`. Tested by the
settings window's unit tests (a valid change lands and reloads, an invalid one leaves the file
alone), the figure's (every frame decodes, the light holds and fades, the mouth moves only on
words, talking alone lights it, the head turns past a dead zone and eases through each angle), the
card's (the wave keeps each step's loudest level, words land and a new yap clears them) and
the pointer reader's (an offset from the focused monitor's centre) and the clicks' (the cue each event sounds, a reload
switches them, a click is a short quiet file).

### Config: `$XDG_CONFIG_HOME/taptoyap/config.toml`

The settings window owns this file. Home Manager's `programs.taptoyap.settings` only seeds it, once,
when it is absent (an activation step, no store link), so the app and a hand edit can always write
it. The service's network limit (no TCP socket, `AF_UNIX` only) is the module's `allowNetwork`
option, not something read from the file.

Read at start and on `taptoyap reload`; absent means defaults; unknown fields are an error. The API
key is never in it: `[endpoint]` names `key_file` (a path, read on every call). Sections: `engine`
(parakeet|whisper|endpoint|stub), `audio` (`quiet_end` seconds or `"off"`, default 3), `typing`,
`sounds`, `trigger`, `ui` (`popup` full|minimal; `persona`, a name from `persona.rs`, used by full), `tidy` (`on`,
`prompt`), `endpoint` (`url`, `model`, `key_file`, `timeout_secs`). `trigger` has `bluetooth_tap` and `super_double_tap`.

**Reload.** The settings window (`ui/settings.rs`) is the one writer of the file: `Config::save`
validates, writes a temp file in the same directory and `rename`s it over, then the window calls
`Handle::post(Command::Reload)`, so an invalid change never reaches the file. The file is written whole
and only with the values that differ from the defaults; comments and key order are not kept. A script runs
`taptoyap reload`. The core re-reads the file. Invalid: the old config stays, the reply is `err`
and `Event::Error` is published. Valid: `Event::Config(Arc<Config>)` is published and each
consumer takes its keys from it, so no key needs a restart:

| Keys | Taken by | Effect |
|---|---|---|
| `audio.quiet_end`, `post` | core (reload) | at once |
| `engine`, `audio.source`, `endpoint`, `words.jsonl` | core (reload) | rebuilt at the next yap boundary, but only when the change can reach the engine: `endpoint` for the server engine alone, `words.jsonl` for Whisper and the server engine (their prompt is fixed when the engine is built), never Parakeet |
| `typing.paste_key`, `typing.terminals`, `typing.only_start_window` | typing worker, handed over by the core in `Sink::begin` | from the next yap, never mid-yap, and the first yap after a reload already uses them |
| `sounds.clicks` | `sounds` thread | at once |
| `trigger.bluetooth_tap` | earbud reader | off: once no yap is listening or finishing, earbuds are closed (which releases the grab), so the tap that ends a yap still reaches the app; on: picked up at the next scan (within 1 s) |
| `ui.tray` | tray thread | icon shown or removed at once |
| `ui.popup`, `ui.persona` | pop-up | from the next yap: the window opens per yap and keeps its style and size until it closes |
| `trigger.super_double_tap` | core (`tap down\|up`) | at once: the binds are always installed, and the core ignores their verbs while it is off |

Off is not persisted: the app starts on.

### Control: `taptoyap toggle|status|on|off|reload|settings|sent|tap down|up`

Unix socket `$XDG_RUNTIME_DIR/taptoyap.sock`, one line each way (see `control.rs`). Request
`toggle`; reply `ok state=listening elapsed_ms=0 engine=stub words=0 skipped=0` or `err <message>`. Clients are
short-lived runs, compositor binds and scripts. `toggle` while off is ignored (`state=off`).
`sent` (a compositor bind on Enter runs it) ends a running yap the way a tap does, and the
typist presses Enter after the text (the bind does not consume the key, so the app got one Enter
first, on whatever the field held); idle or off it does nothing. With no instance running,
`taptoyap sent` exits 0 silently.
`settings` makes the core publish `Event::Settings`, which the pop-up answers by showing the settings panel (one already open stays open); the tray's Settings item posts `settings toggle`, which also closes an open panel. `taptoyap open` is the launcher's verb (`share/applications/taptoyap.desktop`): it sends `settings` to a running instance, else starts the `taptoyap.service` user service when that unit exists, else `taptoyap run` detached.
`tap down` and `tap up` (binds on Super's press and release) hold the double-tap rule in the core
(`src/tap.rs`): a tap is an up at most 300 ms after its down; one tap ends a listening
yap, two within 400 ms (release to release) start one. The client stamps each event with its
own process start time (ms since boot, `/proc/self/stat` field 22), which is when the compositor
forked it, because a burst's processes reach the socket in any order: an up pairs with
the newest down at or before its stamp, one that has no down yet waits for it, and stamps older
than 5 s are dropped. A bind skips `tap up` when Super was used with a key or mouse button. Like
`sent`, both exit 0 silently with no instance running; `tap` with any other argument exits 2.
`taptoyap listen` runs one yap in its own process with words to stdout, no instance needed.

### States and process

States: `off`, `idle`, `listening`, `finishing`. Off is the tray's switch: triggers are ignored
and the earbud reader releases the earbud (so the tap plays music) while it holds; the tray icon dims. Turning
off during a yap ends that yap first. The loop starts `idle`.

`run` holds an `flock` on `$XDG_RUNTIME_DIR/taptoyap.lock` for its life before it touches the
socket; the newest instance wins, so a holder in another process gets TERM (KILL after `QUIT_WAIT` plus 5 s, so a hand-over that is allowed to finish is not cut) and is
replaced. It exits non-zero if the core thread ends or the typing thread panics. `listen` ends on quiet or SIGINT/SIGTERM/SIGHUP (it
never reads stdin), always through the transcriber's `finish`, so what was said is still read and printed.

#### Idle

With no yap and no fade nothing in the process runs on a clock of its own. The pop-up's thread blocks
on one inbox (the core's events, the tray's Settings and Quit items) and ticks a frame at a time only
while a yap shows or a fade runs; the settings stage ticks only while it moves; the core waits for a
message unless a yap runs (the stall check); the typist waits for a message unless it owes text, an
Enter or the clipboard. What still wakes is the trigger reader (a 200 ms tick and a 1 s rescan, on
purpose). The pointer is asked off the UI thread, and for the focused monitor once per yap.

Measured on a sandbox with headless sway, software Vulkan (lavapipe), the stub engine and the Full
card, all threads of the process summed (voluntary context switches are the wakeups; CPU seconds are
utime plus stime):

| | before | after |
|---|---|---|
| idle, 60 s, no window | 0.13 s CPU, 81 wakeups/s | 0.01 s, 7/s |
| idle, 30 s, settings open | 0.10 s, 81/s | 0.02 s, 7/s |
| 10 s yap, Full card | 0.75 s, 661/s | 0.50 s, 690/s |
| Hyprland socket asks in that yap | 22 cursor, 22 monitors | 23 cursor, 1 monitors |

The 7 a second left are the trigger reader (5) and the async runtime's blocking thread (2). After
the first yap the software rasteriser's threads wake about 6 a second each; that is lavapipe, not
measured on a real GPU.

### Capture and the local engines

Capture is `pw-cat --record` on the system default source (the earbud while one is connected),
16 kHz mono f32, 20 ms chunks; `audio.source` names another (the settings window lists the
choices from `pw-dump`: the `Audio/Source` nodes, by `node.name`). It sends nothing until the device
really captures (digital silence before the first real sample, as an earbud switching to call mode
delivers, is dropped), so the core's first chunk is the first real audio and the start click can
play off it. `TAPTOYAP_WAV=<16 kHz mono wav>` plays a clip at the speed of speech instead (then
silence, so quiet-end fires). No audio for 2 s (5 s before the first chunk) ends the yap with an
error.

**One judge of speech.** `phrase.rs` runs on the core's thread over every chunk (20 ms frames,
an adaptive floor that drops at once and rises 3 dB a second, speech 12 dB over it and above
-55 dBFS; Hex's numbers). A piece is words only if it holds a run of speech 260 ms long with
voiced frames in it (the last 60 ms repeat at a pitch lag, normalized autocorrelation 0.6 or more,
3 frames at least), so a click is not, and a breath is not however loud and long: it is level
without a pitch. A piece with no such run is not read (short words alone are not). A
phrase is sealed on the first frame that is not speech after 400 ms without the speaker talking
(never inside the next word), or, after 8 s, in the middle of the longest pause of its last two
seconds (at the quietest frame there if it has none). The yap has been quiet since the speaker last
talked: a run of speech at least 100 ms long (short words between long ones make that) not 20 dB or
more under a running mean of the yap's own word levels, kept across phrases and set by the first
50 word frames, so breath, clicks and a television 20 dB or more under the voice do not hold it open
and the short words between longer ones do not end it. Sound within 20 dB of the voice holds it
open until a tap or Enter, and is read. The core ends the yap once the quiet reaches
`audio.quiet_end`. The listening click, which sounds just after the
first sound, is passed in as `deaf`: kept, never speech.

**One reader.** Parakeet (CPU) and Whisper (Vulkan, CPU if the GPU will not load) run through
transcribe.cpp as an `Engine`: audio in, words out. Neither model streams, so the `Transcriber`
(`transcribe/worker.rs`) does the yap's work on one worker thread that owns the engine. A phrase
sealed while the yap runs is read once for the pop-up; the open piece is read about every 0.8 s as
a guess, and a guess that has not started when a newer one arrives is dropped, so the preview never
queues behind itself. Neither is typed. At the end the final reading takes the worker ahead of any
preview: the yap's speech is read once, in windows of at most 30 s cut between phrases, with the
first 60 words as Whisper's prompt, and that is the text that is typed. Only phrases that hold
speech are read, so the quiet before the first word and the quiet that ended the yap never are
(Whisper writes words such as "Thank you." for quiet it is made to read). A window that cannot be
read, or a worker that has died, gives the preview's words for its phrases (the last guess for a
phrase whose preview did not finish; across an 8 s cut a few words can repeat) and an error, and
a worker that died is built again for the next yap. A preview read that fails shows nothing in the
pop-up and the yap goes on; the final reading reports a failing engine. Models are the GGUF files in `nix/models.nix`; the binary reads
`$TAPTOYAP_MODEL_DIR/parakeet.gguf` and `whisper.gguf` (or `engine.model`). `TAPTOYAP_TRACE=1`
makes the worker log each reading's place, length, peak and text on stderr.

Everything reaches the core as a message on one channel, so states cannot interleave. Time is
counted in audio received, not by the clock (the stall check is the one wall-clock reading). The core waits for the final reading (a local model that has not answered in 10 s plus three times
the length of the speech is taken for hung (a bound for a hang, not a slow CPU): the preview's words are typed, the error shown, the model rebuilt for
the next yap and the stuck thread left behind) and runs the
tidy-up: a toggle waits behind them, so the tidy-up bounds its own time (`endpoint.timeout_secs`).

The server engine (`engine.name = "endpoint"`) reads the whole yap in one `/audio/transcriptions`
request (its model is `engine.model`, else `endpoint.model`; the tidy-up always uses `endpoint.model`) at the end and previews nothing: `Engine::whole_yap` tells the worker not to guess and not
to cut windows. Without an endpoint set, nothing opens a socket.

### Typing and clicks

The core hands the sink the yap's whole text once, after the yap is over (the engine's final
reading, then the tidy-up). `typing/`: `TypingSink` passes it to one worker thread that owns a
`Typist` (a state machine driven by the time passed in) over a `Desk` (compositor, clipboard,
virtual keyboard: `wl-copy`, `wl-paste`, `wtype`, `hyprctl` or `swaymsg`, each with a 2 s deadline,
from the package's PATH). A yap that heard nothing hands over nothing.

- **Paste key**: Ctrl+Shift+V in a terminal (by class, a list in `typing/mod.rs`), Ctrl+V elsewhere, or as `typing.paste_key`
  says; a terminal that list lacks goes in `typing.terminals` (window classes, any case), so only it gets the shifted key. On Hyprland it goes by `hyprctl dispatch` (`hl.dsp.send_shortcut` to the start window by
  stable id, focus checked in the same evaluation); elsewhere by
  `wtype`. Nothing is pasted until 250 ms after the last control command (the compositor bind
  fires on release and the command follows at once), so a Super still held cannot become
  Super+Ctrl+V.
- **Enter**: when Enter ended the yap and was pressed in the start window (the bind is global; an
  Enter in another window did its work there), Return follows the paste by 250 ms (the app is done
  taking it), sent the same way to the window the paste went to. It is dropped, never pressed
  elsewhere, when the text did not land. A yap with no words presses nothing: the Enter the bind did not consume has
  already reached the app.
- **Start window** (`typing.only_start_window`): on Hyprland and Sway the window focused at yap
  start is remembered; the text and the Enter wait while another has focus and go when it
  returns. While it waits the pop-up stays up and says so (`Event::Paste`, `Waiting`, naming the app by the last part of its window class); text still waiting 10 s after the yap ended goes to the clipboard with an error (the Problem cue) and the pop-up says "Not pasted: it's on your clipboard" for a few seconds.
  Elsewhere (no compositor answer) whatever has focus gets it.
- **Did it land** (`typing/serve.rs`): on a compositor with data-control (Hyprland, Sway and the
  other wlroots desks) the yap's text is offered by this process, not `wl-copy`, so it counts the
  reads (`Desk::offer`, `Desk::reads`). A read after the paste key went out is a program taking
  the paste; none within 2 s means it went nowhere: no Enter follows, the Problem cue plays and
  the pop-up says so, in red with the figure shocked. History tools skip the offer (the password
  hint), so their reads do not pass for a paste, and a desk that cannot count (`reads` is
  `None`, GNOME) takes every paste as landed, as before. A read proves a program took the
  words, not that a text field did (a browser view reads on Ctrl+V with no field), which is why
  the words stay on the clipboard whatever the verdict.
- **Clipboard**: the yap's text, marked sensitive so clipboard history skips it, stays on the
  clipboard after the paste, landed or not: a miss is one Ctrl+V away. The clipboard as it was
  before is neither kept nor put back (most dictation apps do the same). Words rescued to the
  clipboard (window never came back, paste failed, nobody read it) are not marked sensitive, so
  the history and the next yap keep them.
- **Quit**: the tray's Quit, or the first SIGTERM, SIGINT or SIGHUP (a service stop or restart, a
  logout, a newer instance's takeover; a second signal exits at once), ends a running yap, the pop-up leaves once the yap is handed over, and
  the process then waits (`TypingSink::settle`, at most 15 s) until the typist owes nothing: the
  text landed or went to the clipboard, and its paste has been judged.
- **Clicks** (`ui/sounds.rs`): listening on `Event::CaptureStarted` (the first non-silent chunk, never
  the trigger), done at `State::Finishing`, problem on `Event::Error`; synthesized, played by
  `pw-play`. The core passes the 300 ms after the first sound to the phrase judge as deaf: the click
  is not speech and does not hold the yap open, yet is kept, so no first word is lost.
- Typing settings (`paste_key`, `terminals`, `only_start_window`) reach the worker with each yap's
  `Sink::begin` (the core passes its current `typing` config); `sounds.clicks` applies as the
  Reload table says.

### `task try`

`task try` builds this checkout and runs `taptoyap run` in the foreground (`nix/try.sh`). An
installed Tap to Yap is stopped first and started again when the try ends, on quit, Ctrl+C, TERM
or a crash, and a try ends itself after 55 minutes. It touches no binds: the module's binds call
`taptoyap tap down|up` and `taptoyap sent`, which reach whichever instance owns the socket, so
with the service paused they drive the try. The binds run the installed binary as the client, so a checkout that changes the control grammar or the tap stamp gets dead binds (an `err` reply is not logged). On a machine without the module, add those binds
yourself. Under Hyprland the script finds the live instance by its socket when its launcher gave
no `HYPRLAND_INSTANCE_SIGNATURE`, so the app's typing reaches it.
