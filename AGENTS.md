# Tap to Yap

A dictation app: tap an earbud or double-tap Super (Command on a Mac), speak, and the words are
typed into the window you were in. Rust, GPUI for the pop-up, ksni for the tray, transcribe.cpp for
the speech engines (Whisper by default; Cohere and Parakeet to choose). Linux on Wayland (NixOS first; no
X11) and macOS on Apple silicon ("macOS" below). "How the code fits" below maps the code.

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
  double-tap comes from compositor binds that call `taptoyap tap`.
  macOS has no such binds, so there the app listens for modifier-change events only
  (`NSEventMask::FlagsChanged`): no letter and no other key press ever reaches it. At each change it
  reads macOS's count of key presses and clicks (`CGEventSourceCounterForEventType`), a number that
  never says which, and nothing more revealing. It reads the same number around a paste, to know whether the
  cursor still stands right behind the last yap.
- The keyboard's media keys are no trigger. macOS cannot tell its play key from an earbud's tap, so
  there the earbud tap is off until chosen.
- Nothing leaves the machine unless an endpoint is configured, and then only to that address. No
  telemetry, no update check, no model downloads from the app.
- The pop-up shows the words as you speak (a server is asked only at the end, so it
  shows none). The whole yap is typed once, when it ends: on a tap or after a few
  seconds of quiet. If another window has focus the pop-up stays and says so. The words stay on
  the clipboard after every paste, landed or not, and the clipboard as it was before is not put
  back; if they did not land, the pop-up says why.
- It never writes the desktop's own settings (a key, a start at login): the README has the lines, and the person
  or their agent runs them.
- No hard-coded phrase lists or text patches to hide model mistakes; fix the cause. The one replacement is
  the person's own, off until they turn on `typing.fix_names`: a whole word they wrote under `said` in
  `words.jsonl` becomes its `term`, for every engine alike, once, over the final reading. Never by likeness, never guessed, nothing learned by itself.
  (Cohere is told the `term`s besides, and what it then hears can be a listed name for a word much like it.)
- The tidy-up through an endpoint fails open: on any error the words as heard are kept.

## Gates

Inside `nix develop`: `task lint` and `task test`, each with its exit code seen. A build that
compiles GPUI or transcribe.cpp needs several GB of memory; run one at a time. Two checkouts never share
one `CARGO_TARGET_DIR`: cargo tells our own crates apart by time alone there and links the other checkout's
`ears`. Every change adds a line in `CHANGELOG.md` under Unreleased, one to `android/` in `android/CHANGELOG.md`.

On Linux `task mac-check` says whether the macOS part still compiles, its tests too, with clippy's warnings as errors:
run it before you push a change to `src/macos`, to code that a Mac shares or to a crate. It needs no Mac, and it links
and runs nothing: whether the app works there only a Mac can say.

On Linux `task check` uses the packaged app as a person does, with no screen, microphone or graphics
chip needed (`nix/check/check.py` says how): run it when a change touches the way from captured audio
to the text field. Its first yaps go through the app's own `pw-cat` and a microphone that PipeWire makes up; the later
ones, whose times are judged, have a recording in its place (`TAPTOYAP_WAV`). It checks no real microphone, no other
system's PipeWire (0.3.1 was deaf on Ubuntu 24.04 and green here), no earbud,
no desktop other than Sway, and, without a graphics chip, no speed. `task check-hyprland` walks the app on a Hyprland,
which presses the paste key itself and gets the double tap from the Home Manager module: run it before a version goes
out, and when a change touches either. `ENGINE=cohere` walks both with
another speech engine than the default. It also records every address the app and what it runs call, with
the config as it comes, and is red on any that is not on this machine. What its first start and the speech library
print, with no variable of ours set, may hold no word of the yap. A change to that check is
shown to work by `task check-red`. On a Mac nothing like it runs unseen: `taptoyap run` there puts its
pop-up and menu bar item on the screen in use.

A version is one commit: the number in `Cargo.toml` and `Cargo.lock`, its block in `CHANGELOG.md`, a newer advisory
database, every task above green on it. Its tag has `.github/workflows/release.yml` build the Linux download with cargo
and without Nix, as the README's "Build it yourself" does. So whatever a build needs beside the crates has to be there
without `nix develop` too, as `ears/transcribe-cpp/fetch.sh` sees to the patched speech library.

This repository is public. Nothing in it names a person, a home directory, a host, a ticket or a
private tool. The README is the user's whole manual: it says each thing once, and every command in
it runs as written. What stands above its "Say the thing" is for a stranger with ten seconds; anything
new goes into the folds below that. Its "Tell your agent" block is copied on the website; change both together.

## How the code fits

One binary, one process, one config file (ruled: "dead simple, the UNIX philosophy"). Std threads
and channels, no async runtime (nothing here waits on many things at once: the core has one
channel, each other part has one thread). Crates: `serde`, `serde_json` and `toml` for the config
and the wire, `transcribe-cpp` for the local engines (in the `ears` crate), `gpui` for the pop-up and settings window,
`ksni` for the tray, `libc` for the earbud grab, and on macOS the `objc2` crates for Apple's
frameworks.

No hold-to-talk, ever: a tap starts a yap; a second tap, or quiet, ends it.

Everything the build reads lives under `src/` and `ears/` (the pop-up's frames included) but for the README, whose "Tell your agent" and "Teach it your words" sections `taptoyap words` prints, so the package's file list, `Cargo.toml`, `Cargo.lock`, `README.md`, `ears`, `src`, `tests`, cannot drift from the build.

### Modules

The concerns (capture, phrase, transcribe, tidy, type, triggers, ui) around one core, each in its own file or directory, each reaching the core only
through the seam named below (the core's `Handle` and `Bus`, `Engine`, `Capture`, `Sink`). A new config field goes in `config.rs`, the schema every part shares.
A test sits beside the code it judges; `tests/loop.rs` runs the whole loop on the stubs.

**`main.rs`** owns the verbs (`run`, `open`, `toggle`, `status`, `on`, `off`, `reload`, `settings`, `tap`,
`listen`, `read`, `words`) and wires the parts together: it builds `core::Parts` from the config, starts the
typist, the clicks, the triggers and the UI, and on Quit waits for the typist to settle. Its seam
is the control socket for the short-lived verbs. `read` is the shortest way through the app: a WAV on stdin, the
judge, the engine, the rule for names, the text on stdout, with no core, no tidy-up and no running instance; its text is what a yap
of the same sound gets, but that no preview stands in when the engine fails. `--version` names the commit as well:
`TAPTOYAP_COMMIT`, which the flake, `bundle.sh` and the release workflow set when they build; a plain `cargo build` has
none. No test of its own: `tests/loop.rs` drives the same wiring, and `read` as a program.

**`core.rs`** (with `event.rs` and `control.rs`) is the one thread that owns the yap loop and the
state, `off`, `idle`, `listening` or `finishing`. Everything reaches it as one message on one
channel, so states cannot interleave. Its seams are `Handle` (`send` takes any `Command`, `toggle` and
`status` are the shorthands; `post` is fire-and-forget and the only call a UI thread makes; `hear` opens the
microphone for the settings window to watch, with no state change, click or text) and the `Bus`,
which publishes `Event`s (state, capture started, level, elapsed, talking, words, error, failed, config) to
subscribers, the first being the current state and nothing else replayed. Whatever keeps a yap from
starting, stops it or leaves words unread is one `Event::Failed`, which the pop-up shows, and on GNOME, where it would take the keyboard, a notification (words that were not typed, `Paste::Unpasted`, are told in the same way); its
sentence comes with the error (`Error::say`, at the place that knows the cause), and an `Event::Error` before it
has the exact text for the log. Before there is a pop-up, a start that fails tells the same sentence in a
notification on Linux (`notify.rs`) and in a window on a Mac (`macos/notice.rs`). `control.rs` is the line
protocol over the Unix socket. Tested by `tests/loop.rs` (toggle and status over a real socket,
auto-end on quiet, off and on, reload, the text reaching the sink once, talking announced for
speech and not for the room, listening for the settings window showing the preview but typing and clicking
nothing, a yap ending it and it refused during a yap and while off) and by the unit tests of
the bus and the protocol parser.

**`config.rs`** is the schema of the one config file: every field, each with a default; unknown
fields are an error. `Config::load` reads it, `Config::save` validates and writes it. Tested by
its parse, default, refusal and round-trip tests.

**`capture/`** owns where audio comes from. Its seam is `Capture::start`, which gives a guard
and pushes 16 kHz mono chunks through the core's `AudioTx` until the guard is dropped. The
microphone (`pipewire.rs`, which runs `pw-cat`; on macOS `macos/microphone.rs`), a recorded clip (`TAPTOYAP_WAV`) and a stub all fit it. Tested by the clip
reader's unit test; the stub drives the loop test.

**`ears/`** is a crate of its own, `taptoyap-ears`, for any app that turns speech into words: the judge (`phrase.rs`), the `Engine`
seam and the local engines behind it (`local.rs`, opened from a `Spec`), the check for nonsense, the calm line of words
(`steady.rs`), how each word was said (`said.rs`), the words list's format and what puts its names right (`words.rs`), and the one error type. It knows no config, no window and no desktop, and
it is global in nothing: it starts no thread, writes no file and opens no socket. When a yap is over, the app has the engine forget it (`Engine::forget`), after the words are told. Its features `metal` and `vulkan` choose the graphics chip. `task ears-android` builds it for a phone, in the library the Android app loads (`android/engine/`, a workspace of its own); `task ears-arm` runs both on an arm64 processor. When to guess is the caller's. The app takes the crate's names through its own modules (`capture`, `transcribe`, `words`, `phrase`).
That library is given the person's list of names with each yap (`Yap::begin`: the text of a words file, or names alone, one to a line, and whether to leave out ums), tells them to the engine before every read (`Engine::expect`) and puts them right by the same rule,
in the line and in the text, always from the words as they were heard. Without a list nothing is replaced. The list is a part of its yap and never a static, and the engine is told an empty one when the yap is dropped (`yap::forget`), so it is gone with it; a line that cannot be
read is left out and nobody is told, for an error would quote it (`android/engine/tests/list.rs`).
What is spoken goes with the yap too (`Yap::language`): English until it is told, German, or either, which the model then finds out for
each part with a second of speech or more. A change in the middle of a yap reads it again.

**`ears/src/phrase.rs`** is the one judge of speech and quiet, with no model and no I/O. Its seam is
`Phrases` (`push`, `sealed`, `open`, `paused`, `sounds`, `quiet`, `in_word`, `chunk_talking`, `parts`, `hushed`, `key_down`, `ended`), fed by the core over every chunk, one
per yap. It decides what is a phrase, what is words, and how long the yap has been quiet; a phrase is told as its place in the yap's sound, which the core keeps. Tested
by its own unit tests on synthetic audio.

**`transcribe/`** owns the yap's way from speech to words, by one path for every engine. Its seam is the ears' `Engine`: `pieces(sound, speech)` names
what it wants to read of a yap's whole sound and the spans of it in which the judge heard speech, `read(piece) -> text` reads one, each within a bound of its own,
and `other_pieces` names what is worth a second read, if anything is. One that says `in_parts` reads the judge's finished parts while the yap goes on, and `pieces` names what it reads of the rest. What a model needs beyond that is in its own file, and what the settings, the core and
`taptoyap words` must know of the engine in use they ask of `mod.rs` (`choices`, `languages`, `can_leave_out_ums`, `limits`, `untold`, `changed`): no `match` on the
engine's kind stands outside `config.rs` and this directory. `Transcriber` (`worker.rs`) is the worker thread that owns the one engine and
does the yap's reading: previews while it runs, the final reading at the end. How pieces are read and judged for nonsense, and when a yap is read once more, is the ears' (`reading.rs`); the worker gives each piece its time.
A preview is read with `Engine::hear`, which also gives each word's confidence and place in the audio where the model times its words (`said.rs`; the worker then measures each word's loudness over its place, or, for a model that times none, gives a refresh's new words the loudness of the audio that came in since the last refresh), and the pop-up's line of words (`ui/line.rs`) draws them: the newest words dimmer, a loud word bold, a word the model was unsure of underlined, every word in a slot as wide as its bold form so no change of its look moves it; the typed text is the plain `read`, which has Cohere leave out its word times, for they are work of their own and change no word (the phone's line draws every word alike, so its guesses are a `read` too). Engines are
transcribe.cpp Whisper, Cohere and Parakeet (in the ears, opened from a `Spec`: kind, model file, checksum, words, language, whether to leave out ums, threads; `build` fills it from the config), a server that is asked once, at the end, and hears no
previews (`server.rs`, over the `endpoint/` client), and a stub. Tested by
the worker's unit tests against engines made of a closure, the server engine's against a one-shot stub server.

**`tidy/`** owns the tidy-up. Its seam is
`Tidy::run(text) -> Result<text>`: the core holds an `Option<Tidy>` built from the config (and
rebuilt on reload), calls it once per yap over the final text, and on any `Err` types the words as
heard and reports the problem; the answer guard (`guard.rs`) lays the answer beside what
was said and takes it only when every difference is on its short list: fillers and repeated words
gone, marks and capitals, a listed name put right (numbers are not read, so "12" for "twelve" is refused). `endpoint/`, a directory of its own, is the OpenAI-compatible client both the tidy-up and the
server engine use: one authenticated POST, the key read from `key_file` on every call, no socket
without `endpoint.url`. `words/`, likewise, is the one place `words.jsonl` is read (its lines are parsed in the ears; the first 60 terms are Whisper's and the
server engine's prompt; Cohere leans towards the first 500 while `typing.fix_names` is on, for which its library is patched, `ears/transcribe-cpp`, and a single word that already has a name's letters stays as it wrote it, so a listed "Mesh" makes no name of an ordinary "mesh", and no more than 12 near words of a text get its second look, for each costs a pass over the whole text; a term over 100 letters or with a zero byte is told to no speech model; the tidy-up takes terms and `said`, and so does its guard). What replaces a `said` by its `term` is the ears' too
(`words/replace.rs`, `Spelling`): the core runs it over the final reading, before the tidy-up, which so reads the right names, and over
the pop-up's words, sure and guessed; a term that is in the text already is left whole, so a phrase in the list guards the words in it. `Config::load` reads the file
onto `Config::words`, so a changed file rebuilds like a changed engine. Tested by the tidy-up's unit tests (it is built only when
asked for, and fails open on a bad status, a bad body, an unfinished answer, a timeout and a closed
port), the guard's, the key test of `endpoint/` and the words tests (bad lines, the cap, the parser against `words.schema.json`), all against a one-shot stub
server.

**`typing/`** owns where the yap's text goes. Its seam is `Sink` (`triggered`, `begin`,
`end`), called by the core's thread with the whole yap once it is over. `TypingSink` is the app's
sink: one worker thread that owns a `Typist` (a state machine driven by the time passed in) over
a `Desk` (compositor, clipboard, virtual keyboard); `settle` waits until it owes nothing. If the
worker panics the process says so and exits non-zero, like the core's death, so the service restarts.
`StdoutSink` is `listen`'s: the text on one line. Both pass it through `plain` first: one line, no control character, direction mark or invisible character, whichever engine or server wrote it. Tested by the typist's unit tests against a
stand-in desktop and by `tests/live_typing.rs`, which is opt-in (it needs a Wayland session).

**`trigger/`** owns the Bluetooth earbud reader (`evdev.rs` decides which devices count). It
touches the core through `Handle` and the event stream. The double-tap rule for Super is the
core's (`tap.rs`, pure state, driven on `tap down|up`). Tested by the unit tests of the device
filter, the tap rule and the reader.

**`ui/`** owns everything shown or heard: the pop-up (`popup.rs` is its window and its fade; the card it
draws, `card.rs`, is the one drawing of the pop-up, which the settings panel's stage calls as well; two
styles: the minimal capsule,
and the Full card with its lemon: `lemon.rs` computes the picture (one pure function: no 3D engine, no
picture files), `full.rs` keeps the picture, and `feel.rs` is how it and the bars move, every number of it in
one block. The feel takes the loudness of each 20 ms (`Event::Level`) and not the phrase judge's word, which
comes too late for a mouth; it keeps its own floor of the room and its own idea of how loud this person is, from
one yap to the next. So a steady noise moves nothing (a very loud room does for a moment at the start), and a short one does. The
lemon sleeps in the dark, wakes with a sound, opens its eyes when the speaker pauses, and turns its
head toward the pointer on a critically damped spring. The line of words is one calm stream (`slide.rs`): the newest word is fully in sight in the frame that brings it, in a part of the room that stays free, and the line flows at the speed of the speech, whose changes are gentle; at the yap's end all stand still. The pointer is asked of Hyprland's own socket every
frame by `pointer.rs` off the UI thread (no Hyprland or any error: it faces front). A face that has not
changed is not drawn again, and a replaced picture is given back to GPUI, which else keeps 64 MB of them)), the tray
(`tray.rs`), the settings panel (`settings.rs`, the one writer of the config file: a layer-shell panel in the
screen's bottom right corner above the bar (an ordinary window where the compositor has no layer-shell, GNOME: `wl.rs` reads the registry once, `ui::kind` picks), which the tray's Settings item opens and closes, and which closes when
the keyboard leaves it; it asks for the keyboard only once the desk has told the app a key map, without which GPUI
would end the app; only Hyprland tells the screen's height, elsewhere it is small enough for a laptop's; on
GNOME and KDE Plasma, which keep Super for themselves (`wl::desktop`, by `XDG_CURRENT_DESKTOP`), a line on how to
give `taptoyap toggle` a key stands in place of the double-tap's switch; its model box asks the tidy-up server's `/models` off the UI thread; at its top the stage
draws the pop-up and "Hear me", which, clicked on, has the core open the microphone so it moves with your voice (the core keeps no more of that sound than the phrase being spoken),
until a second click, the yap's quiet, a real yap or the window ends it) and the three
quiet clicks (`sounds.rs`). It touches the core through the event stream and `Handle::post`. Tested by the
settings window's unit tests (a valid change lands and reloads, an invalid one leaves the file
alone), the feel's (it moves as `feel.json` says for a loud, a normal and a quiet voice), the slide's (it flows as `stream.json` says, the newest word is in the room in every frame, words never overlap, at rest nothing moves), the lemon's (the mouth
opens for every voice the judge hears and for no steady noise, at rest it asks
for no picture, the head turns past a dead zone and never overshoots), the
card's (the bars wake with a sound and rest, words land and a new yap clears them) and
the pointer reader's (an offset from the focused monitor's centre) and the clicks' (the cue each event sounds, a reload
switches them, a click is a short quiet file).

### macOS

The whole loop runs there (Apple silicon), built and signed on the Mac it runs on. The Linux parts are
behind `cfg(target_os = "linux")` at the seams above, their crates in Cargo's Linux table, and
`macos/` holds what stands in for them, over Apple's frameworks through the `objc2` crates.

| Seam | On macOS |
|---|---|
| Trigger | `trigger.rs`: double-tap Command; `clash.rs`: what else answers it; `earbud.rs`: the earbud tap; `asleep.rs`: when that tap can start nothing |
| Capture | `microphone.rs`: an input Audio Queue, which converts to 16 kHz mono f32 itself, opened on its own thread so the pop-up does not wait for an earbud; `audio.source` holds a device's UID |
| Desk | `desk.rs`: the frontmost app, the pasteboard (for this Mac only; a paste is marked concealed for clipboard histories, a rescue is not), a synthesized Command+V; `typing.paste_key` and `typing.terminals` do nothing |
| Pop-up | `ui/popup.rs`: a non-activating panel, click-through, bottom centre of the active display above the Dock |
| Tray | `menu_bar.rs`: a menu with the tray's actions, under the lemon of `ui/mark.rs`, whose mouth follows the voice; `ui.tray` shows and hides it |
| Pointer | `pointer.rs` |
| Messages | `notice.rs`: a window of macOS's own, for who opened the app from Finder: a start that failed, what else answers the double tap, and once how to use it, with the offer to turn the earbud tap on (`welcomed`, beside the config) |

**What macOS is asked for.** Two things: the microphone, and to be trusted for accessibility (its name in
System Settings differs between versions). The trust covers the paste and the double-tap. macOS gives
what a bare binary asks for to the terminal that started it, so only the app bundle asks for
anything, presses a key or watches a modifier (`macos::bundled`): `cargo test`, `task settings` and
`taptoyap run` from a terminal do none of it, and there the words go to the clipboard with an error.
The questions come at the start, one after the other, never in the middle of a yap; while an answer is
missing the menu bar's lemon shows an exclamation mark and the menu opens the right list. Without the microphone a yap
says so on the pop-up, as every failed one does. A grant belongs to the code signature: ad hoc, every build is a new app.

**The double-tap** is an AppKit event monitor whose mask holds modifier changes and nothing else. It
turns them into `TapDown`, `TapUp` and, when anything else takes part, `TapCancel`, and the core
applies the same rule as on Linux. Apple documents that key-related events reach a monitor once the
app is trusted for accessibility, so Input Monitoring is not asked for. The monitor is installed only
while the trigger is on, the app is not Off and the trust is there (looked for every 2 s while it is
missing). A letter pressed in between is invisible by design; that something was pressed shows in macOS's
count of key-downs and clicks of every button, read at each change (`presses`), which needs no permission of its
own. If it moved since the last change, the taps so far are cancelled. Apple does not count modifiers,
repeats, or some keyboards' volume and brightness keys. The count is read when the change is handled:
should the main thread stall between Command going down and that, a key pressed meanwhile is missed.

**Apple's own double tap.** Dictation and Siri can answer two taps of Command too. When the double-tap
starts to be watched, `clash.rs`, the one judge of that, reads their shortcuts (it never writes them) and
shows a notice that names each and where to change it. The notice's title is kept in `told`, beside the config
file, so the same one is not shown twice. A value it does not know is taken as no clash.

**The earbud tap.** macOS lets no app see the earbud; it hands the tap, like the keyboard's play key and
a headset's button, to the one app that is "now playing", as an `MPRemoteCommandEvent`, which holds the
command and the time and no source. So `trigger.bluetooth_tap` is off by default there. While it is on,
the app is not Off and the default output is a Bluetooth device, a tap always yaps: Tap to Yap claims to be
that app and takes play, pause and toggle, from the play key too; otherwise it holds nothing. A yap counts as
playing and the wait as paused, but an earbud's tap arrives as play in both, so play starts a yap and ends
one; a bare pause only ends one. Within a second of a yap's end a tap starts none (`earbud::counts`). Any app can take the role in passing and keeps it when it stops, one that makes no sound
too, and no public call says who has it, so Tap to Yap takes it back every second (`earbud::again`), whatever plays. Who
has it, and where each tap went, is in the system log:
`/usr/bin/log show --last 10m --predicate 'process == "mediaremoted" AND eventMessage CONTAINS "sendRemoteControlCommand"'`.
A player that wants to leave its tap to a yap can ask
`status`, which says `earbud=on` while the trigger is on, and pass the tap on with `toggle`; Tap to Yap
knows no player.

**When that tap can start nothing** `asleep.rs` says so in the menu bar: a dimmer lemon with lowered lids, and
in the menu why, and that two taps on Command still start a yap, if they do. Two reasons: another app records
from the earbud, which is then in a call and has its tap as the call's mute (nothing the app does brings it
back), or a Bluetooth device that can play is connected and the sound goes elsewhere. With none connected the
icon stays awake: a lemon asleep all day would look like an app that is off. It asks CoreAudio once a second
which processes record and from which device, which needs no permission and opens nothing, and only while the
trigger and `ui.tray` are on, the app is not Off and no yap runs. A helper is named as its app; macOS's own
listeners do not count; a page in Safari and a FaceTime call record through parts of macOS that do not say for
whom, so they are "Another app". Off, a yap and a missing permission go before it on the icon.

**With the earbud's own microphone open** the tap that ends a yap comes another way. While an app records with it, macOS makes an earbud's tap a mute
gesture (`AVAudioApplication`, macOS 14 and later; looked up by name, so macOS 13 goes without), and
refuses it with a banner in an app that did not opt in. That takes two things: observing
`AVAudioApplicationInputMuteStateChangeNotification`, begun after the shared `AVAudioApplication` exists
(an earlier observer does not count: measured on macOS 27.0.1), and a handler. The system log shows both:
`/usr/bin/log show --last 5m --info --predicate 'process == "audiomxd" AND eventMessage CONTAINS "audio app property"'`
prints `PrefersBluetoothAccessoryMutingMacOS, value: 1` and `HasInputMuteHandlerSetMacOS`; a refused tap
prints `isOptedIn` and `hasHandler`. `microphone.rs` observes once and sets a handler at each recording, so
the tap ends the yap whatever started it and whether or not `trigger.bluetooth_tap` is on
(`AudioTx::end`, which can only end the yap it belongs to). macOS then holds the app muted, and unmutes
it only while a handler is set: so the handler stays, and the mute is taken back when the microphone
closes and again before it opens. This signal is the earbud's alone, never the play key's, but it exists
only while the microphone is open: nothing like it can start a yap.

macOS answers that gesture with its own "Microphone Off" notice and a chime. The app is asked only
whether the mute worked; no public call or Info.plist key found turns the notice off, and it is up before
the app could end the recording. What decides is the earbud: with its microphone open it is in a call,
and stays so for some seconds after. So with `trigger.bluetooth_tap` on and no `audio.source`, a yap whose
default microphone is a Bluetooth one records with the Mac's own (`microphone::own`), and the tap should
stay play or pause, which `earbud.rs` takes. An earbud's microphone picked in the settings is used, notice
and all.

**Differences.** macOS tells nobody that a program read the pasteboard, so a paste whose key went out is
taken to have landed; only a paste that could not be sent is told as one that was not typed. The start
window is the start app; Tap to Yap's own window takes no paste. A yap that goes on right behind the one before
begins with a space (`Desk::right_behind`): the same app, and macOS's count of presses is what it was once the last
paste's own key was in it. No Linux desktop tells an app that much without the keyboard, so there two yaps stand side by side. A second `run` is refused instead of replacing the first (there is no
`/proc/locks`). The settings window is an ordinary window; closing it hides the app, which gives the
keyboard back to the app before it. AppKit ends the process when the UI quits, so whatever sends
`ui::Wake::Quit` waits for the typist first: the menu's Quit raises SIGTERM and takes that road
(`main.rs`). With no `XDG_RUNTIME_DIR`, the socket, the lock and the clicks are in the system's
per-user temporary directory. Clicks play through `afplay`.

**Building.** `task app-install` is the way for a person: the app goes into `~/Applications` with its models
inside (`Contents/Resources/models`, which go before the environment: `macos::models`), so it runs without the
checkout, and `taptoyap` is linked into `~/.local/bin` (`share/macos/install.sh`). For work on the code, `task app` builds `target/Tap to Yap.app`, signs it and opens it (`share/macos/bundle.sh`,
which enters `nix develop` itself); `task app-build` stops before opening and `task app-open` opens what is built. No Xcode is needed: GPUI's
shaders (`runtime_shaders`) and transcribe.cpp's are compiled at run time, Whisper on Metal. That bundle
finds its model through `LSEnvironment`, a link in `target/` that keeps it in the Nix store.
`task mac-cert`, once, makes the self-signed certificate the build signs with.

**What guards the permissions.** A program of the same user has neither the microphone nor the trust, so the app
must not lend it them. The hardened runtime (`bundle.sh`) refuses `DYLD_INSERT_LIBRARIES`, a debugger and any
library that is not Apple's, a self-signed app's own included, so the bundle links Apple's alone; its one
entitlement is the microphone. `open --env` still sets any other variable, so helpers are named by full path, a model
is checked against a pinned checksum (`ears/src/checksum.rs`), the `TAPTOYAP_` variables for tests do nothing
(`debug_var`) and `listen` is refused. All that hangs on the running code's signature (`signed_as_app`), not on
`bundled`, which a start through a link evades. What stays open: whoever can use the certificate's key can sign as the
app (only an Apple Developer ID closes that); a copy of a build from before the hardened runtime, signed with the same
certificate, is the same app to macOS, until a new certificate; and a program that rewrites the config can name a
server, which the pop-up then says.

### Config: `$XDG_CONFIG_HOME/taptoyap/config.toml`

Cohere, picked in the settings, is written as a comment in the first line, and German as one under it, whichever engine is
chosen; `load` reads both: older versions refuse unknown names and keys and would not start. A name, model or language that the file sets goes first.
So is "Leave out ums", under those two: a version that knows them looks no further than the second line.

The settings window owns this file. Home Manager's `programs.taptoyap.settings` only seeds it, once,
when it is absent (an activation step, no store link), so the app and a hand edit can always write
it. The service's network limit (no TCP socket, `AF_UNIX` only) is the module's `allowNetwork`
option, not something read from the file.

Read at start and on `taptoyap reload`; absent means defaults; unknown fields are an error. The API
key is never in it: `[endpoint]` names `key_file` (a path, read on every call). Sections: `engine`
(whisper|cohere|parakeet|endpoint|stub; `model`, and `model_sha256` for a file that is no pinned model; `language` english|german, the two measured with Cohere, which alone is told it; `leave_out_ums`, off, which it alone can), `audio` (`quiet_end` seconds or `"off"`, default 3), `typing`,
`sounds`, `trigger`, `ui` (`popup` full|minimal; `persona`, read for older files and unused), `tidy` (`on`,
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
| `audio.quiet_end`, `tidy`, `typing.fix_names`, `said` in `words.jsonl` | core (reload) | at once |
| `engine`, `audio.source`, `endpoint`, `words.jsonl` | core (reload) | rebuilt at the next yap boundary, but only when the change can reach the engine: `endpoint` for the server engine alone, `words.jsonl` for the engines that are told the words (what they are told is fixed when the engine is built), which is not Parakeet, and Cohere only while `typing.fix_names` is on, `engine.language` and `engine.leave_out_ums` for Cohere alone (`transcribe::changed`) |
| `typing.paste_key`, `typing.terminals`, `typing.only_start_window` | typing worker, handed over by the core in `Sink::begin` | from the next yap, never mid-yap, and the first yap after a reload already uses them |
| `sounds.clicks` | `sounds` thread | at once |
| `trigger.bluetooth_tap` | earbud reader | off: once no yap is listening or finishing, earbuds are closed (which releases the grab), so the tap that ends a yap still reaches the app; on: picked up at the next scan (within 1 s) |
| `ui.tray` | tray thread | icon shown or removed at once |
| `ui.popup` | pop-up | from the next yap: the window opens per yap and keeps its style and size until it closes |
| `trigger.super_double_tap` | core (`tap down\|up`) | at once: the binds are always installed, and the core ignores their verbs while it is off |

Off is not persisted: the app starts on.

### Control: `taptoyap toggle|status|on|off|reload|settings|tap down|up`

Unix socket `$XDG_RUNTIME_DIR/taptoyap.sock`, one line each way (see `control.rs`). Request
`toggle`; reply `ok state=listening elapsed_ms=0 engine=stub words=0 skipped=0` (and `names=on` while `typing.fix_names` is on) or `err <message>`. Clients are
short-lived runs, compositor binds and scripts. `toggle` while off is ignored (`state=off`).
`settings` makes the core publish `Event::Settings`, which the pop-up answers by showing the settings panel (one already open stays open); the tray's Settings item posts `settings toggle`, which also closes an open panel. `taptoyap open` is the launcher's verb (`share/applications/taptoyap.desktop`): it sends `settings` to a running instance, else starts the `taptoyap.service` user service when that unit exists, else `taptoyap run` detached, with the journal as its log where there is one (`journal` in `main.rs`; GNOME's and KDE's autostart gives it the same, Hyprland and niri give what they start none, so their login line runs `open` too), so `journalctl --user -b | grep taptoyap:` has the reasons whatever started it. On Linux it says, once it has started one, how a yap begins.
`tap down` and `tap up` (binds on Super's press and release) hold the double-tap rule in the core
(`src/tap.rs`): a tap is an up at most 300 ms after its down; one tap ends a listening
yap, two within 400 ms (release to release) start one. What comes in the first 300 ms of a yap, from any trigger, still belongs to the gesture
that began it and does not end it (`core::GESTURE`, from the time of the one tap to the time of the other, however late the core comes to them); `off` and a quit do. The log then has one line, `did not end the yap`, with the trigger and the ms, and the pop-up stays. An earbud's tap that ends a yap less than a second old is logged too, with the ms and whether there were words. Nor does anything begin a yap that was asked while the last word of the one before was still heard out, nor an earbud's tap within the same 0.3 s after a tap that ended one: macOS can tell one tap several times. And nothing asked while a yap that had ended by itself is still being read begins one: it was meant to end that yap (`Core::meant_to_end`, by the time of the asking; the log has a line). Behind a yap that a tap ended it is for the next. One thing ends even the youngest yap, the mute of an earbud whose own
microphone records (`AudioTx::end`): macOS holds the app muted after it, and whether that can be taken back in the middle of a recording is not known, so the yap could go on deaf. The client stamps each event with its
own process start time (ms since boot, `/proc/self/stat` field 22), which is when the compositor
forked it, because a burst's processes reach the socket in any order: an up pairs with
the newest down at or before its stamp, one that has no down yet waits for it, and stamps older
than 5 s are dropped. A bind skips `tap up` when Super was used with a key or mouse button.
Both exit 0 silently with no instance running; `tap` with any other argument exits 2. `toggle` with none fails and says so in a
notification as well, since a key has no terminal.
`taptoyap listen` runs one yap in its own process with words to stdout, no instance needed, and `taptoyap read` reads a recording from stdin (exit 1 when it is no 16 kHz mono WAV or could not be read; no speech in it is no output).

### States and process

States: `off`, `idle`, `listening`, `finishing`. Off is the tray's switch: triggers are ignored
and the earbud reader releases the earbud (so the tap plays music) while it holds; the tray icon is struck through. A
`toggle` is told so by the pop-up (`Event::Unheard`), two taps on Super are not, for they can come by chance. Turning
off during a yap ends that yap first. The loop starts `idle`.

On Linux `run` and `open` first ask for what they cannot do without (`runs_here` in `main.rs`): Wayland, where there is an X11
display, and AVX2, where the speech library was built for it. What is missing is said as every failed start is, and that is the end.

`run` holds an `flock` on `$XDG_RUNTIME_DIR/taptoyap.lock` for its life before it touches the
socket; the newest instance wins, so a holder in another process gets TERM (KILL after `control::TERM_GRACE`, 150 s: a read that hangs is given up first, `control::BUSY`, and a hand-over that is allowed to finish is not cut) and is
replaced. It exits non-zero if the core thread ends or the typing thread panics. `listen` ends on quiet or SIGINT/SIGTERM/SIGHUP (it
never reads stdin), always through the transcriber's `finish`, so what was said is still read and printed.

#### Idle

With no yap and no fade nothing in the process runs on a clock of its own. The pop-up's thread blocks
on one inbox (the core's events, the tray's Settings and Quit items) and ticks a frame at a time only
while a yap shows or a fade runs; the settings stage ticks only while it moves; the core waits for a
message unless a yap runs (the stall check); the typist waits for a message unless it owes text or
the clipboard. What still wakes is the trigger reader (a 200 ms tick and a 1 s rescan, on
purpose). The pointer is asked off the UI thread, and for the focused monitor once per yap.

Measured once on headless sway with software Vulkan (lavapipe), all threads summed: idle, 0.01 s
CPU a minute and 7 wakeups a second (the trigger reader 5, the blocking thread of the async-io
runtime the tray and GPUI share 2), with or without the settings window open.

### Capture and the local engines

Capture is `pw-cat --record` on the system default source (the earbud while one is connected),
16 kHz mono f32, 20 ms chunks; `audio.source` names another (the settings window lists the
choices from `pw-dump`: the `Audio/Source` nodes, by `node.name`). It sends nothing until the device
really captures (digital silence before the first real sample, as an earbud switching to call mode
delivers, is dropped), so the core's first chunk is the first real audio and the start click can
play off it. `TAPTOYAP_WAV=<16 kHz mono wav>` plays a clip at the speed of speech instead (then
silence, so quiet-end fires). No audio for 2 s (5 s before the first chunk) ends the yap with an
error. A `pw-cat` from before PipeWire 1.4 (Ubuntu 24.04 has 1.0.5) refuses `--raw`, and without it gives the
raw sound that a newer one gives only with it, so its own help is asked which it is
(`pipewire::wants_raw`), first when the microphone is set up, so that no yap waits for a program's first start.
If it ends by itself, a line of its stderr tells the person why.

**One judge of speech.** `phrase.rs` runs on the core's thread over every chunk (20 ms frames,
an adaptive floor that drops at once and rises 3 dB a second, speech 12 dB over it and above
-55 dBFS, the numbers of the Hex dictation app; a voiced frame is speech at 4 dB over it, or a fan behind the speaker
would hide the words). A piece is words only if it holds a run of speech 180 ms long with
voiced frames in it (the last 60 ms repeat at a pitch lag, normalized autocorrelation 0.6 or more,
5 frames at least), so a click is not, and a breath is not however loud and long: it is level
without a pitch. A piece with no such run is not read (short words alone are not). A
phrase is sealed on the first frame that is not speech after 400 ms without the speaker talking
(never inside the next word), or, after 8 s, in the middle of the longest pause of its last two
seconds (at the quietest frame there if it has none). The yap has been quiet since the speaker last
talked: a run of speech at least 100 ms long (short words between long ones make that) not 20 dB or
more under a running mean of the yap's own word levels, kept across phrases and set by the first
50 word frames, so breath, clicks and a television 20 dB or more under the voice do not hold it open
and the short words between longer ones do not end it. Sound within 20 dB of the voice holds it
open until a tap, an hour at most, and is read. The core ends the yap once the quiet reaches
`audio.quiet_end`; before the first words (`Phrases::spoke`: what the judge takes for speech, so no click and
no breath) it waits 10 s, or that setting if it is longer. A forgotten yap ends too (`over`): with the setting off after ten
minutes without words, and with any after an hour. The listening click, which sounds just after the
first sound, is passed in as `deaf`: kept, never speech.

A tap that comes while the speaker talks, or less than 0.1 s after that (`Phrases::in_word`), does not end the yap on the spot: the
core hears on (`hear_out`) until nobody has talked for 0.1 s, 0.3 s of sound at
most. Many a person taps while the last word still sounds, and sound comes late from a microphone. No other sound in the room is waited for, nor the knock of the tap's own key where nothing had sounded for half a second before it, and a yap of up
to 3 s has no such wait: its own reading (below) turns by chance with a little more sound. What else is asked for meanwhile
waits, as behind the final reading. An earbud's mute ends the yap at once, for no more sound comes. The log then says how
many ms `behind its tap` the yap ended; its quiet is the 0.1 s that were waited for, and `done` counts from the tap.

With an engine whose words for it are judged as well (Cohere, below), a yap of up to 3 s that a tap ends and in which the judge that runs along heard no words is judged once more, as a whole (`short_word`). That only adds:
what the first judge heard is never refused here. Alone it lets more coughs through, so Whisper, Parakeet and a server do without. While it runs the
judge is deaf to its beginning and takes the first sound for the room. Here the room is the level a tenth of the yap's
frames stay under, at most -45 dBFS (a yap can be all word), and in the first 0.4 s a frame is our click if its energy lies in the click's two tones. A word is one
run of at least 140 ms, 12 dB over the room at least once and 60 ms of it with a pitch, which carries a fifth of the run's
energy or goes on for 120 ms. The pitch is looked for over 40 ms, in the low tones, and must peak inside the range of
voices, not at its edge. The numbers were chosen on public recordings; a change needs new ones. The quiet, `off` and a
broken microphone end a yap as before.

Cohere writes words for any bare second of sound, a cough too, and tells nothing of its doubt; with silence around the sound
it can write none. So a yap of up to 3 s that a tap ends is read once more with 0.5 s of silence before and after it
(`Engine::needs_silence`), its ums never left out, and only if words come then as well is the first text typed, unchanged. Else, or if none came the first time, the yap ends as one
without words and not as a failure. If the second reading fails the words are typed. The 0.5 s were chosen on public recordings; a change needs new ones.

In the pop-up white words are the person's and yellow ones, a step heavier, the app's own. A calm message (nothing heard, a wait, where the words go) stands in
the meter's place once the yap is over, in the minimal capsule in the timer's too, and the words' line is empty. While the person talks the meter
stays, since it shows them that they are heard, and the one message of that time (a server gets the voice) stands in the words' line. A failure is red, in that line.

Every yap that ends without words, whatever ended it but `off`, is `Event::Unheard`: the pop-up says so for two seconds, in no
red and with no sound, unless a failure was told. One ended before any sound came was too short to hear, and is told as
calmly; after 2 s without a sound it is a failure (`Event::Failed`) and says that.

**One path.** Whisper and Cohere (Vulkan, CPU if the GPU will not load), Parakeet (CPU) and the server are each an
`Engine`: it names the pieces of a yap's sound it wants to read, and gives back the words of each. None streams, so the `Transcriber`
(`transcribe/worker.rs`) does the yap's work on one worker thread that owns the engine. A phrase
sealed while the yap runs is read once for the pop-up; the open piece is read as a
guess after every 0.3 s of new speech, from 0.6 s on, and once more when the words pause. A guess that has not started when a
newer one arrives is dropped, so the preview never queues behind itself, and a phrase sealed with the sound its last guess had is
not read again. A guess that runs cannot be stopped: the last one starts about 0.1 s after the last word, and a tap that comes while it reads waits for its end. So an engine whose
last read took over 0.3 s rests as long as that read took before the next guess (`Worker::rest`), and its last words do not wait for a second guess. Finished phrases never wait for
this; where a read takes as long as a phrase they fill the engine alone, and the line moves by them. What stands on the line stays (`steady.rs`): a guess's last word,
often half heard, waits for a second guess that has it too or for a pause, a guess changes only the newest two words, and a correction further left
waits for the finished phrase. Neither is typed. At the end the final reading takes the worker ahead of any
preview: the engine reads each sound of the yap once for good, but for Cohere's early readings of the end (below), and that is the text that is typed. A yap in which the judge heard no speech
is not read at all. What each does with it:

- Whisper and Parakeet read the speech alone, in windows of at most 30 s cut between phrases: Whisper takes as long
  over any shorter sound, and writes words such as "Thank you." for quiet it is made to read. The first 60 words are Whisper's prompt.
- Cohere reads the whole sound, its quiet too, for with the pauses cut out it gets more words wrong. It gets it in parts (`Engine::in_parts`), which the judge
  cuts (`Phrases::cut_part`): after 20 s with at least 2 s of talking in them (`Phrases::talked`; noise before a word is in its phrase and no talking), in the next pause of 0.5 s, and at 35 s at the latest, between two phrases, for a longer sound the library cuts itself. A part is read
  for good as soon as it is over, ahead of the preview, so after the tap only the end is left to read, and any part that failed or came back without a word (if it does so again, or the end behind a part has no word, the pop-up says to check the words). If nothing but the quiet room follows the last part, no sound however faint, nothing is read after the tap. If the end holds less than 2 s of talking, or its
  first phrase and the quiet around it do not fit into 35 s, it is read together with the part before (`Phrases::ended`). What is left at the end is read in pieces of at most 35 s of like
  length, cut in a pause (`with_pauses`; only of a pause of over 27 s can some be left out). After 35 s with less than 2 s of talking there are no more parts, and all from there on is read at the end. Every part and piece has speech in it, for a piece that is all quiet Cohere wrote words
  nobody said. The text is still typed once, when the yap is over.
  What is left is also read early, as if the yap were over: once in each quiet, when nothing has sounded for half a second (`Phrases::hushed`; with less of the room behind it
  Cohere leaves out a last word more often). If nothing sounds after that, this is the text, and the tap waits for nothing, or for the end of that reading; else the end is read
  after the tap as ever, and the next quiet is read anew. To sound is not to talk alone but whatever stands 6 dB out of the room (`Phrases::sounds`), for a last word can be soft. What is
  fainter is the room: taken for a sound, too, it had 49 of 100 yaps read early by 1 s behind the last word, not 65, and saved no last word. Where the
  words stand less than 14 dB over the room the judge does not hear such a word, so there nothing is read early, nor on a computer whose last guess took over 0.3 s, for the tap would
  wait for it. What sounds within 0.4 s after the tap's key went down is that key (`Phrases::key_down`), unless somebody talks there; an earbud's tap tells no going down, so a thump with it is a sound, and the end is read after it. These numbers were chosen on public recordings.
  It is told the language, `engine.language`: left to find it, it took short German words for English ones.
  A short yap that a tap ends it reads a second time, amid silence (above), told the same language.
  With `engine.leave_out_ums` it is asked for its own style "clean" (`TranscriptStyle`), in every read but the second one of a short yap, so the pop-up shows the words that are typed. That is an option of the
  model and no list of ours. Of 19,288 English words said it left out every um, 85 of 109 words that stood twice in a row, 13 of 20 "you know", and 18 words that were meant, of which 8 are gone without it, too (it had
  written "uh" for them); a phrase said twice stays. Of 17,237 German ones it left out every um, 35 of 59 words that stood twice in a row, 19 of 20 phrases said twice, and 11 words that were meant, of which 6 are gone
  without it. Under one word in a thousand would have to be certain for a default, and is not, so it stays off until chosen.
- The server is sent the speech alone, in one request.

**One way to fall back.** A reading has failed if the engine gives an error or the text is nonsense (`nonsense.rs`: a loop, more words than can be said, broken characters).
Then a yap is read once more only where that is a different read (`Engine::other_pieces`): Cohere's, from the speech alone in windows of at most 30 s.
The others have read just that, so their nonsense is typed as it is: a wrong text can be mended, lost words cannot. Both ways the pop-up says to check the words.
A second reading that fails too, an error where there is no second, or a worker that has died gives the whole preview's words instead, those of the pop-up's judge (the last guess for a phrase whose preview did not finish; across an 8 s cut a few words can
repeat) and an error. A preview that fails or is nonsense shows nothing and the yap goes on. A worker that died is built again for the next yap.

The pop-up's phrases have a judge of their own
(`Phrases::shown`), to which a voice is one by the same rule as in the text, so that what is typed stands on the line first. A stricter one, which asked
a voice to stand 10 dB over the room and so kept a song off the line, left it empty for people who spoke in a loud room. So the words of a song in
the room can stand there, as they can be typed. Its phrase goes on over pauses of up to 800 ms, or a quiet word between two of them would never be seen. Models are the GGUF files in `nix/models.nix`; the binary reads
`$TAPTOYAP_MODEL_DIR/parakeet.gguf`, `whisper.gguf` and `cohere.gguf` (or `engine.model`). A local model that breaks
(after a graphics error Metal refuses every read until its backend is made anew) is loaded again within the same read,
which then reads the same audio once more. `TAPTOYAP_TRACE=1`
makes the worker log each reading's place, length, peak and text on stderr. Without it too the core logs one line of
times per yap with no words in it (`a yap ended after`): the quiet before the end, how far in the first
words came, how loud the speech was (the mean over what the judge took for the speaker, in dBFS) and how far over the room, how long after the last yap this one ended (after a rest a model can be slower), the yap's sound, the wait before the
final reading, that reading with the model's encoder and decoder in it (0 ms if all was read before the tap), the second reading of a short yap (`read again`), and the time from the yap's end (its tap, where a word was heard out) to its text at
the typist. On a Mac `task app-open` keeps that log in `target/taptoyap.log`, `task app-install` in `~/Library/Logs/taptoyap.log`. About 3 s of quiet in a yap
with words (10 s without) that was ended by hand means that the tap never arrived.

Everything reaches the core as a message on one channel, so states cannot interleave. Time is
counted in audio received, not by the clock (by the clock go the stall check and, for a microphone that stopped, `hear_out`). The core waits for the final reading. An engine that has not
answered in the time it is given (`Engine::patience`; a local model gets 30 s plus three times the length of the sound for each piece it reads, and never more than a full window's 120 s, `LONGEST_READ`, on which `control.rs` builds its waits:
a bound for a hang, not a slow CPU) is taken for hung: the preview's words are typed, the error shown, the model rebuilt for
the next yap and the stuck thread left behind. Then the core runs the
tidy-up: a toggle waits behind them, so the tidy-up bounds its own time (`endpoint.timeout_secs`).

The server engine (`engine.name = "endpoint"`) sends the yap's speech in one `/audio/transcriptions`
request (its model is `engine.model`, else `endpoint.model`; the tidy-up always uses `endpoint.model`) at the end and hears no previews. Without an endpoint set, nothing opens a socket.

### Typing and clicks

The core hands the sink the yap's whole text once, after the yap is over (the engine's final
reading, the `said` words put right if `typing.fix_names` is on, then the tidy-up). `typing/`: `TypingSink` passes it to one worker thread that owns a
`Typist` (a state machine driven by the time passed in) over a `Desk` (compositor, clipboard,
virtual keyboard: `wl-copy`, `hyprctl`, `swaymsg` or `niri msg`, each with a 2 s deadline, from the package's PATH, and
our own keyboard or the portal). A yap that heard nothing hands over nothing.

- **Paste key**: Ctrl+Shift+V in a terminal (by class, a list in `typing/mod.rs`), Ctrl+V elsewhere, or as `typing.paste_key`
  says; a terminal that list lacks goes in `typing.terminals` (window classes, any case), so only it gets the shifted key. On Hyprland it goes by `hyprctl dispatch` (`hl.dsp.send_shortcut` to the start window by
  stable id, focus checked in the same evaluation), unless it refuses the Lua, as one with a `hyprland.conf` does; there and elsewhere by
  a keyboard of our own (`typing/keys.rs`), plugged in for that chord, so that a key held on the person's does not mix in.
  Its map has Ctrl, Shift and V where a PC keyboard has them: from one that had V alone, in Escape's place, programs
  that speak X11 took Ctrl+Escape. Where the compositor has no virtual keyboard (GNOME, KDE), it goes by the desktop's remote-input
  portal (`typing/portal.rs`): asked once, on a thread of its own, under the name of our desktop file (the portal keeps the
  answer by the app's name, and else takes one from what started the app), and its restore token kept in
  `$XDG_STATE_HOME/taptoyap/portal-token` (0600). GNOME shows a dot while a session is open, so each paste
  opens and closes its own; KDE notifies at each opening, so there one is held. A no holds until the
  next start. Whatever keeps the key from being sent, a no and an open question too, is told in one sentence (`Paste::Unpasted`): why, as the error says it, and that the words are on the clipboard. On Linux nothing is pasted until 250 ms after the last control command (the compositor bind
  fires on release and the command follows at once), so a Super still held cannot become
  Super+Ctrl+V.
- **An ordinary pop-up window** (GNOME) is given the keyboard when it opens, wanted or not. So it closes,
  with no fade, when the yap ends, and the paste waits for that (`wl::POPUP_HAS_KEYBOARD`). And the next yap's opens behind
  that paste: `Sink::begin`, after which the core says `listening`, comes back when the typist has done what came before it,
  or after 1 s. A paste key that is later still is not pressed, and a notification says where the words are.
- **Start window** (`typing.only_start_window`): on Hyprland, Sway, niri and KDE (`typing/kwin.rs`: a
  one-line KWin script over D-Bus) the window focused at yap
  start is remembered; the text waits while another has focus and goes when it
  returns. While it waits the pop-up stays up and says so (`Event::Paste`, `Waiting`, naming the app by the last part of its window class); text still waiting 10 s after the yap ended goes to the clipboard with an error (the Problem cue) and the pop-up says "Went nowhere! It's on your clipboard." for a few seconds.
  Elsewhere (no compositor answer: GNOME) whatever has focus gets it.
- **Did it land** (`typing/serve.rs`): on a compositor with data-control (Hyprland, Sway and the
  other wlroots desks) the yap's text is offered by this process, not `wl-copy`, so it counts the
  reads (`Desk::offer`, `Desk::reads`). A read after the paste key went out is a program taking
  the paste; none within 2 s means it went nowhere: the Problem cue plays and
  the pop-up says so, in red with the figure shocked. History tools skip the offer (the password
  hint), so their reads do not pass for a paste, and a desk that cannot count (`reads` is
  `None`, GNOME) takes every paste as landed, as before. A read proves a program took the
  words, not that a text field did (a browser view reads on Ctrl+V with no field), which is why
  the words stay on the clipboard whatever the verdict.
- **Clipboard**: the yap's text, marked sensitive so clipboard history skips it (not on GNOME with a
  wl-clipboard older than 2.3.0, whose `wl-copy` has no such mark), stays on the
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
`taptoyap tap down|up`, which reaches whichever instance owns the socket, so
with the service paused they drive the try. The binds run the installed binary as the client, so a checkout that changes the control grammar or the tap stamp gets dead binds (an `err` reply is not logged). On a machine without the module, add those binds
yourself. Under Hyprland the script finds the live instance by its socket when its launcher gave
no `HYPRLAND_INSTANCE_SIGNATURE`, so the app's typing reaches it.
