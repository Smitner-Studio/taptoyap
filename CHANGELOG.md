# Changelog

All notable changes to Tap to Yap are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

A change adds its line under Unreleased; a release moves them into the new version's block and
bumps the RustSec advisory database that `task lint` audits against (`nix flake update
advisory-db`, then `task lint`).

## [Unreleased]

## [0.4.0] - 2026-12-26

**Your names come out as you write them, and your ums stay out.**

### Added

- **Cohere is told your words list while it reads**, the first 500, as long as "Write names right" is on: more of your names come out right, also in a spelling you never listed. It can also write a listed name for another one much like it: if you know a Karen and a Karin, list both, for a single word that already has a listed one's letters stays as it was written. Now and then the plural of a name gets an apostrophe. The longer the list, the longer Cohere reads: on a computer without a graphics card an eighth longer with 62 names, a third longer with 500. Its speech library is patched as in `ears/transcribe-cpp`; `nix develop` and the package put it in the place of the crate, and `Cargo.lock` stays as it is. If you build the app yourself without Nix, there is one command more, in the README.
- **On a Mac a yap right behind another gets its space**: if you pressed no key and clicked nowhere since the last one was typed into the same app, the next begins with a space. Until now the two ran together, like "I think so.And then".
- **Cohere can hear German**: pick the spoken language in the settings, English or German. It stays English until you do. Whisper works out the language by itself, as before, and shows no such setting.
- **"Leave out ums", a new switch in the settings for Cohere, off until you turn it on**: Cohere then writes no "um" and no "uh", neither in the pop-up nor in the text, and leaves out most words you said twice by accident and many a "you know"; a phrase said twice ("I think, I think") stays in English and goes in German. Now and then it leaves out a word you meant, too: about one in a thousand in 120 English messages that we counted, fewer in 98 German ones. With the other speech engines the switch is not there.
- **"Write names right", a new switch in the settings, off until you turn it on**: when the speech model keeps writing a name wrongly, put the wrong spelling under `said` in `words.jsonl`, and the app types the name in its place, whichever model you use, on this computer. It can miss. A spelling that you did not list stays as heard, unless Cohere finds the name by itself (above), and so does a listed one with another ending ("smit ners") or with a full stop or comma inside it. And it cannot tell a name from a word: what is listed is replaced every time, so list no word or phrase that you also use in its ordinary sense, and look through every `said` before you turn it on. `taptoyap words` says whether it is on, and `taptoyap reload` says how many spellings it leaves out because two lines have them, and which is the first. Version 0.3.4 and older do not start with a `fix_names` line in the config file, not even `false`: before you go back, turn the switch off in the settings, which takes the line out, or take it out yourself.
- For who works on the code: `task check-hyprland` uses the app on a Hyprland desk, as `task check` does on Sway: the double tap
  by the lines of the Home Manager module, the words into Ghostty, Firefox and an X11 program. It needs no graphics card.

### Changed

- **The app's icon is round and lit**, like the lemon that talks in the pop-up: on the Mac, in Linux launchers and in the
  README. Where it is smallest, as in a list in the Finder, the flat one stays, because its mouth is easier to see there. In
  a Linux launcher the icon now has a margin, as GNOME asks for.
- **With Cohere your text is often there when you tap**: once nothing has sounded for half a second, the app reads what is left as if you were done. If nothing is heard after that, it is your text; if you go on, the end is read after the tap, as before. In a loud room, and on a computer where Cohere is slow, nothing changes.
- **With Cohere your words come a little sooner after every tap**: it no longer works out when each was said, which the finished text never used. The words stay the same.
- **With Cohere the settings panel is taller**, so that its rows for the language and the ums fit in it. On a small screen it scrolls, as before.
- **The tidy-up may take more of the "like"s that mean nothing**: "in front of like the car" and "she had like this little dog" too. Before, one such "like" that your tidy-up server left out had the whole yap typed as you said it.
- **The README opens on one page**: what the app is in one line, eight seconds of it, what stays on your computer, and one way in for each system. The manual is folded up below, with every command as it was.
- **The README says how your own agent can keep your words list**: it asks you once, hears of a mistake from you alone, also writes down how a name is likely to be misheard, and tells you each time what it added and how to take it back.
- The README points to Nark, our program for a Mac that marks what is wrong on the screen: click with the one, talk with the other.

### Fixed

- **In a loud room the pop-up shows all that is typed**: a voice that was not much louder than the noise was typed and never stood there, and some people saw an empty line.
  The words of a song in the room can stand there now, as they can be typed.
- **Your last word is cut less often when you tap while you still say it**: the app then listens until you have stopped talking, mostly a tenth of a second and never more than three tenths. Of 354 English yaps that ended a tenth of a second too early the last word was right in 320, before in 301. A second press of your key in that time is left out. A tap after a pause ends the yap at once, as before, unless somebody talks near you just then; so does any tap in a yap of up to three seconds.
- **One odd entry in the words list no longer stops a speech model**: a `term` with a zero byte in it made Whisper refuse every yap. Such a term, or one of over 100 letters, is now told to no speech model. Its line stays, for what is under `said`, and `taptoyap reload` names it.
- **The tidy-up leaves a name from your words list whole**: a name of several words, such as "Duran Duran", no longer comes back as half of it, or with one of its words made into another name of the list.
- **With Cohere, a single short word such as "okay" is typed far more often**, also when you say it at once and tap right after it. Until now it was often lost. This is for a yap of up to three seconds that you end with a tap; Whisper and Parakeet work as before.
- **With Cohere, a cough or a knock in such a short yap is far more seldom typed as a word.** The pop-up then says "I heard no words". To be sure, the app has Cohere read a yap that short a second time.
- **Your first words are no longer lost behind a change made while you talked**: if the settings or the words list changed in the middle of a yap, the speech model was loaded again only at your next tap, and what you said in that time was gone. Now that is done as soon as the yap is over.
- **The log quotes nothing from your words list**: it says how many of its lines were skipped, and `taptoyap reload` says which is the first and why.
- **A third press of the key, right behind the two that begin a yap, does not end it on a computer that stalls just then either**: each press counts by its own time, not by when the app came to it.

## [0.3.4] - 2026-12-25

**On Linux you get from the download to your first yap without knowing the app.**

### Added

- **`taptoyap open` says how the first yap begins** once it has started the app, on Linux, and what the app reports from then on is kept in the system's journal: `journalctl --user -b | grep taptoyap:`. Until now that was thrown away.
- **On Linux Tap to Yap stands among your programs**: the download now has the entry for the menu and its icon. The README's step 1 puts them and the program below `/usr/local`; if yours lies elsewhere, delete that one when you update.
- **Your key answers while the app is off, or does not run**: the pop-up says "It's off. The lemon switches it on", or a notification how to start it. Until now a press did nothing.
- **`taptoyap read` writes the words of a recording**: a WAV goes in on stdin, its text comes out on stdout. The app need not run. The README's "Words from a recording" says how.

### Changed

- **Every speech engine is used in the same way**: each picks what it reads from the yap's whole sound and the places in it where somebody spoke, and gives back the words. The check for nonsense, so far Cohere's alone, now looks at the words of Whisper, Parakeet and a server of your own as well: they are typed as before, and the pop-up says to check them.
- **Linux needs one package less**: the app presses the paste key itself, without `wtype`.
- **The tidy-up tells your server that your words are "names and terms"**: until now it called them by a name of ours, which says nothing to a model.
- **A model that hangs no longer holds the app for long**: Cohere gets at most two minutes for each part of a yap it reads. Until now a Cohere that hung on a yap of ten minutes held the app for half an hour.
- **Your words come sooner after a long yap with Cohere**: it reads what you said for good while you still talk, at a pause after every 20 seconds or more, so after the tap only the end is left to read. The text is still typed once, when the yap is over.
- **If the end of a long yap cannot be made out, the pop-up says to check the words**, instead of leaving them out without a word.
- **One broken character no longer spoils a long yap**: if a speech model wrote a single one, shown as "�", the app took all of the text for nonsense. In a text of twenty words or more it now stays as it is, and you see the spot.
- **A yap you forgot ends by itself**: if you switched off "Stop after quiet", it ends after ten minutes without a word, and any yap ends after an hour, for instance when a television keeps talking. What was said is typed, as after a tap. Before, the microphone stayed open and the app took 4 MB more memory each minute.
- **On GNOME and KDE Plasma the settings no longer show "Double-tap Super"**: these desktops keep Super for themselves, so the switch did nothing there. In its place stands how to give Tap to Yap a key of your own.
- **What turns speech into words is a crate of its own** (`ears/`), without the window and the config, so that another app can use it. Nothing changes for you.
- **The README** says at its top that your voice stays on your computer, unless you set up a server of your own. And its part for Linux distros leads from the download to the first yap in seven steps, with a block to copy for each system where they differ. New in it: how to give it a key on GNOME, with one paste, and on KDE Plasma, what a terminal on GNOME needs, a line each for Sway, Hyprland and niri, the start at login, the driver of your graphics card on Arch, Parakeet for a computer without a graphics card, a table of the settings that stand in the file alone, where the reason stands when a yap is not typed, and how to take everything away again.
- **"Tell your agent"** has the agent ask you for one yap into a text window before it says that it is done.
- `task check`, the walk that uses the app as a person does before a change goes in, now speaks into a microphone too. Until now it put a recording in the microphone's place, so an app that could not open one passed. It also leaves the window for good once, and reads in the small pop-up where the words are then. And no word of the yap may stand in what the app prints.

### Fixed

- **On Linux the pop-up says why a yap was not typed**, for instance "wl-copy is missing", and where your words are. Until now it nearly always said "Went nowhere!". On GNOME a notification says it, for there the pop-up took the keyboard just when you wanted to press Ctrl+V. And the small pop-up no longer cuts the sentence.
- **A press that is meant to stop a yap no longer starts an empty one**: a yap ends by itself after three seconds of quiet, and on a slow computer its words are then still being read for some seconds. A press in that time began a new yap as soon as they were read; on GNOME its window took the keyboard, and the words were not typed. Now it begins nothing. Behind a yap that you ended yourself, a press still begins the next one.
- **On Hyprland 0.54 to 0.56 with a `hyprland.conf` your words are typed**: the app asks Hyprland to press the paste key, in Lua, which it takes there for an unknown command. Every yap ended with "Not typed". Now the app presses the key itself then, as on Sway.
- **On Sway your words are typed into programs that still speak X11 too**, as many for chat and for code do. Until now these heard Ctrl+Escape for the paste key, and the pop-up said "Went nowhere!". niri, and Hyprland with a `hyprland.conf`, get the key in the same way.
- **GNOME and KDE Plasma ask only once whether the app may type**: they keep your answer under the app's name, and took for that whatever had started it. So after a start from a terminal the next login asked again, at the first yap, which was not typed. Now the app says its name. It needs a desktop of 2025 or newer, and one last question may come after this update.
- **On GNOME a yap that begins while the last one is still being read no longer costs that one its words**: the new yap's window opened just before the paste key went out, and took it. Nothing was typed, and nothing said so. Now the window comes once the words are typed. If that takes longer than a second, they are on the clipboard, and a notification says so.
- **On GNOME "Quit" in the lemon's menu waits for a yap that is still being read**, and its words are typed, as after `pkill`. Until now the app was gone at once, and the words with it.
- **On an X11 desktop, as Linux Mint starts with, the app says that it needs Wayland, and ends**; on a processor without AVX2 it says that. Until now it said that it had started, and then there was nothing to see and no word was typed.
- **On Linux the settings window fits on a laptop's screen**, so "Done", which closes it, is always in sight. Until now only Hyprland told the app how tall the screen is; everywhere else the window could be taller than that.
- **On Linux the settings no longer end the app** if they are the first thing you open with the mouse and no key was pressed since it started.
- **Starting the app from the launcher just as it quits starts it anew**, and `taptoyap toggle` then says that it is not running. Until now either could end with "Connection reset by peer".
- **On Linux the first yap does not wait for PipeWire's `pw-cat` to say which one it is**: the app asks when it starts, and waits at most two seconds for an answer, for the list of microphones too. The pop-up shows `pw-cat`'s own error also where another program's warning came before it, and an app whose terminal is gone keeps its microphone.
- **A speech model on this computer forgets a yap when it is over**: until now it held the last sound and its words until the next yap.

## [0.3.3] - 2026-12-25

**On Ubuntu's own desktop, GNOME, your words are typed.**

### Fixed

- **On Ubuntu's own desktop, GNOME, no yap was ever typed**: every one was heard right, and then the pop-up said "Went nowhere!". The app hands the words to `wl-copy` there and asks it to keep them out of the clipboard history, with a switch that wl-clipboard has only since 2.3.0; Ubuntu 26.04 brings 2.2.1, which refuses it. Now the words go without that switch then. Sway, Hyprland, niri and KDE were never touched.

### Changed

- **The README** says that on GNOME a clipboard history may keep your words where wl-clipboard is older than 2.3.0.

## [0.3.2] - 2026-12-24

**The microphone opens on Ubuntu 24.04 too.**

### Fixed

- **On Ubuntu 24.04, and on any Linux with a PipeWire older than 1.4, the app never heard a word**: every yap ended at once with "Microphone stopped: is PipeWire on?". The app records with PipeWire's own `pw-cat` and gave it an option that the older ones refuse; now it asks `pw-cat` first. It was so in every version up to 0.3.1. We had tried those on Ubuntu 24.04 with a recording in place of the microphone, and so did not see it. NixOS, where the package brings its own `pw-cat`, and the Mac were never touched.
- **A microphone that does not open says why**: that PipeWire does not answer, or in `pw-cat`'s own words what it did not like. Before, the pop-up asked whether PipeWire is on, whatever had happened.

### Changed

- **The README** says how the Linux download is tried now: with a recording played into a virtual microphone, so that it goes the way your voice goes.

## [0.3.1] - 2026-12-24

**A mend for made-up endings with Cohere, the lemon's own words in yellow, and a tidy-up that only tidies.**

**You may have to act:** if you wrote a `tidy.prompt` that asks for more than tidying, such as another style or a
translation, its answers are now refused and you get your words as you said them.

**Known limits:**

- With the automatic end switched off, Cohere may still make up words around a word that comes after a very long
  pause, over about 20 seconds.
- The tidy-up can take out a "like" that you meant, as in "my kids like cheese".

### Added

- **`taptoyap --version` says which commit it was built from**, as in `taptoyap 0.3.1 (1a2b3c4)`, so that a report of a fault can name the exact build.

### Fixed

- **Cohere made up words at the end of a long yap**, such as "And then we have the, the, the". It happened in yaps of a little over 30, 60 or 90 seconds: Cohere hears a long yap in parts, and wrote words for a part in which nobody spoke. Now every part has speech in it. We tried 140 recordings with three seconds of silence at the end: 0.3.0 made up an ending in 12, this version in none. The longest sound we tried was 145 seconds. With Whisper nothing changes.
- **A yap you end before the microphone is open is no error**: the pop-up says "Too short to hear", without the red and the problem sound. If you end a yap after two seconds or more without any sound, it still says that none came from the microphone; if you do not end it, it says so after five.
- **On Linux a word you say loudly is bold in the pop-up, as on a Mac.** On a desktop without the font the pop-up asks for first, which is most of them, every word looked the same.

### Changed

- **What the app itself says is yellow and stands where the voice meter was**: "I heard no words", "Go back to your app" (it was "Waiting for your app: go back to it", too long for its new place) and the like no longer stand where your words do. White is yours, yellow and a little heavier is the lemon's, and red still means that something failed.
- **The tidy-up may only tidy**: this is for you if a chat server of your own cleans up your words; without one, nothing changes. Its answer is now compared with what you said, word by word. It may take out fillers and repeated words, change punctuation and capitals, and put right a name from your words list. If it does more, such as losing a "not" or changing a number, you get your words as you said them, and the problem sound plays each time. That goes for a number written another way too, "12" for "twelve"; the built-in instruction now asks the server to leave numbers alone.
- **The README** says that the Linux download was tried on Arch and Ubuntu 24.04 too and does not start on Debian 12, and that you wait two seconds after quitting the old version before you put the new one in its place. It no longer compares the two speech models.

## [0.3.0] - 2026-12-24

**The earbud tap you can rely on, a lemon that listens, and a second speech model.**

**For everyone, Linux included:**

- The lemon is in the pop-up and moves with your voice. Your words pass beside it as you speak, in a long yap
  too.
- A yap waits ten seconds for you to begin.
- When a yap fails, the pop-up says why.
- You can choose a second speech model, Cohere, which runs on your computer like Whisper. On 255 public recordings
  of English speech, some noisy or accented, Cohere got 5.7 words in 100 wrong and Whisper 9.8. We used these
  recordings while we worked on the app. Whisper stays the default.

**On a Mac:**

- One tap of an earbud starts a yap and the next ends it, also while music plays. Switch it on in the welcome or in
  the settings.
- The app no longer needs the folder it was built in.

**You may have to act:**

- If you built 0.2.0 on a Mac, run `nix develop -c task app-install` in place of `task app`, and point Login Items
  and the Dock to the new app: they still start the old one.
- With the earbud tap on, a tap no longer pauses your music, and the keyboard's play key starts a yap too. Use the
  music's own button, or turn the earbud tap off.

**Known limits:**

- Cohere understands English and no other language, and does not read your words list.
- A very soft voice can be taken for silence, and in loud noise words can be missing.
- A single short word, such as "okay", is often not typed. The pop-up then says "I heard no words".
- A song that starts in the middle of a yap can show in the pop-up, and its words can be typed.

**Not tried yet:** a macOS older than 27, earbuds other than AirPods Pro, the permissions and the welcome on a fresh
Mac account, starting at login from Login Items, and GNOME and KDE at a real desk.

### Added

- **The welcome on a Mac offers the earbud tap**: it says what the tap changes, and one button turns it on. If you saw the welcome in 0.2.0 it does not come again; the switch is in the settings.
- **The Mac app stands alone**: `task app-install` builds it, puts it into the `Applications` folder in your home folder with its speech models inside, and links `taptoyap` into `~/.local/bin`. If that is not on your PATH, it prints the line that changes it. You can delete the clone afterwards. The app that 0.2.0 left in the clone's `target` folder is no longer needed.
- **A second speech model to choose: Cohere Transcribe 2.0 Nano**, on this computer like Whisper. It understands English and no other language and does not read your words list; the settings say so while it is chosen. If it writes nonsense, such as one phrase over and over, the app reads the speech again in parts and tells you to check the words. On a Mac and on NixOS you pick it in the settings, and 0.2.0 still starts afterwards, with Whisper. On other distros the README says how to fetch it; 0.2.0 does not start with the `name` line that this puts into the config file.
- **On a Mac the menu bar's lemon sleeps while your earbud's tap can start nothing**: another app, such as a call, has the earbud's microphone, or your earbud is connected and the sound goes elsewhere. Its menu says which, and whether two taps on Command still work. This shows while the earbud tap is on.
- **The log says how long each yap took**: one line with the times and how loud the speech was, without the words. On a Mac it also says why two taps of Command started nothing. With `TAPTOYAP_TRACE=1`, for development, the log holds the text too, as before.
- **For contributors: `task check` tries the whole app** on a Linux desk without a screen: a recording goes in, and the words must come out in a real text field. It fails if the app calls an address outside the computer. `task check-red` shows that the check notices a broken app.

### Changed

- **On a Mac, with the earbud tap on, a tap yaps whatever plays**: another app could take the tap and keep it, so Tap to Yap takes it back every second. The price is above, under "You may have to act". During a call that uses the earbud's microphone the tap still belongs to the call.
- **The face in the pop-up is the lemon**, in place of Glen and Linda. It wakes when you speak, moves with a quiet voice as well as a loud one, and on a Mac and on Hyprland it looks at your pointer. The choice of a figure is gone; a settings file that names one still loads. The bars are yellow, and the words "on the record" and "standing by" are gone. With "Reduce motion" on in a Mac's settings, the lemon's body keeps still and the line of words does not glide.
- **The words in the pop-up flow** as one calm line at the speed of your speech, with the newest word in sight. When the yap ends they stand still. With Whisper the line moves in larger steps, because Whisper takes longer for each look.
- **A yap waits ten seconds for you to begin**, where three seconds of quiet ended it. Once you have spoken it ends as before. A yap started by mistake therefore listens longer, and may type what somebody nearby says.
- **On a Mac the words are pasted a quarter of a second sooner**: the wait after the tap was for a held key, which cannot disturb a paste there.
- **The lemon in the menu bar and in the Linux tray keeps its colour while you yap**; its open mouth shows it.
- **The Mac settings say which earbud was tested**: AirPods Pro; other Bluetooth earbuds should work.
- **"Tell your agent" says where the agent stops for you**: at a password, at the system's questions, before it publishes anything, and on a Mac at a clash with Dictation or Siri and at the offer of the earbud tap. It ends with a check that the agent makes itself.
- **Install on other distros covers Debian and Arch**, says on which systems it was tried, and asks for your fix or report if yours is missing.

### Fixed

- **The pop-up keeps up in a long yap**: a phrase said more quietly than your loudest one stayed away from it. On a fast computer new words are also looked for more often. Measured on an M3 Pro while reading aloud, five yaps each: with Cohere nine of ten words stood there within half a second of being said; with Whisper 9 words in 100 never showed before the yap ended, in 0.2.0 it was 46. If the final reading fails, the pop-up's words are typed, as before.
- **On a Mac an earbud's tap ends a yap at once**: with the earbud tap on, a running yap ignored it, and the words came after three seconds of quiet. For a second after a yap, another tap starts no new one.
- **A third press no longer loses the yap**: whatever comes in the opening 0.3 seconds, from the key, the earbud or a menu, does not end it. The exception is a yap on a Mac that records with the earbud's own microphone, which the earbud's tap ends at any time.
- **A yap that ends without words says so**: the pop-up reads "I heard no words", or "No sound came from the microphone" if none did.
- **A slow speech model is free more often when you tap**: reading along for the pop-up kept it busy nearly all the time, and your text waits for the read that runs. Now it rests as long as it read before it guesses again. Where a read takes over 0.3 seconds the words come in fewer, larger steps for that; a fast model does as before.
- **A slow computer no longer loses a yap that ends early**: a first reading of more than some twelve seconds was taken for a model that hangs. `taptoyap toggle` and a newer copy of the app now wait for such a reading too.
- **A yap that fails says why, on every system**: on Linux a double tap without `pw-cat`, or with PipeWire off, showed nothing. Now a microphone or a speech model that fails is one short sentence in the pop-up, such as "No pw-cat: install PipeWire's tools", and beside "Hear me" in the settings. On GNOME, where the pop-up would take the keyboard, it is a notification. The log keeps the exact text.
- **On Linux an app that cannot start says why in a notification**, if the desktop shows notifications: started from the launcher it ended without a word.
- **Whisper no longer draws words at random**: when it was unsure, the same recording could give another text each time. This makes no bad reading better.
- **Install on other distros: a damaged model file is not put to use**: the lines that fetch it went on after a failed check, and typed twice they broke the config file.
- **On a Mac, `task app-open` replaces the app that runs**, also one from another folder: it said that all was well and the old one stayed.
- **The Mac app builds with a space in the home folder's name.**

## [0.2.0] - 2026-12-22

**Now on the Mac too.** Double-tap Command, talk, and your words are typed where the cursor is. It
needs Apple silicon and macOS 14 or later, and for now you build it yourself: "On a Mac" in the
README.

**For everyone, Linux included:**

- It hears you in a noisy room. On 255 public recordings kept aside while we worked, wrong words fell
  from 19 in 100 to 12, and in the noisy ones from 49 to 24.
- It types on GNOME and KDE Plasma, once you allow it.
- A graphics error no longer silences it until you restart it.
- The icon is a laughing lemon.
- **You may have to act:** Enter no longer ends a yap. If you made a bind for `taptoyap sent`, remove it.
  If `engine.model` names a model of your own, add its sha256 as `engine.model_sha256`.

**Not tried yet:** a macOS older than 27, and GNOME and KDE with a real voice at a real desk.

### Added

- **GNOME and KDE Plasma: the words type**: neither has the virtual keyboard the typing used, so there the paste key goes through the desktop's own remote-input permission, asked once at the first start and remembered in the state directory. A no, or a question not answered yet, leaves the words on the clipboard and the pop-up says which it was. On GNOME, which has no layer for it, the pop-up and the settings are ordinary windows, and the pop-up closes before the words are typed. On KDE the words wait for the window the yap began in, and a terminal gets Ctrl+Shift+V. Nothing changes on Hyprland, Sway and niri.
- **Install on other distros**: the README has a section for Ubuntu and Fedora (and anything like them): the packages to run it and to build it, rustup, `cargo build --release --locked`, the speech model's address and checksum with where to put it, the udev rule for the earbud, and the binds.
- **A release tarball for each version**: pushing a `v*` tag builds the x86_64 Linux binary on Ubuntu 24.04 (the Vulkan build, for any CPU with AVX2) and attaches a tarball (binary, licence, the install text) and its checksum to a draft GitHub release, which a person then publishes, using only the workflow's built-in token.
- **It builds on macOS** (Apple silicon, no Xcode needed): `nix develop` has a macOS shell, the tests pass, Whisper runs on Metal and the settings window opens (`task settings` shows it on canned words with a throwaway config). On Linux the build and dependencies are the same; Enter is the one change there (see Removed).
- **The microphone on macOS**: the system's own audio queue records the default input or the one picked in the settings, in the engine's format. macOS asks once whether the app may listen; until then a yap says where to allow it.
- **Double-tap Command on macOS** starts a yap and one tap ends it, by the same rule as Super on Linux. The app listens for modifier-key changes only, so no letter and no other key press ever reaches it; another key in between cancels the double-tap. macOS wants the app trusted for accessibility first.
- **Typing on macOS**: the words go into the app you were in, by the clipboard and Command+V, once the yap is over. They stay on the clipboard, on this Mac only (Handoff offers them to no other device) and marked so clipboard histories skip them; a paste that could not be sent says so, and its words are not marked.
- **The pop-up and a menu bar item on macOS**: the same pop-up, above the Dock on the display you are on, never taking the keyboard or a click; and a lemon in the menu bar, whose menu starts and stops a yap, switches the app off, opens the settings and quits. It also says what macOS still has to allow.
- **The Mac app speaks for itself, without a terminal**: once macOS has allowed what a yap needs, it says one time how to start and end one; and if it cannot start, a window says why.
- **The licence notices of everything built in**: the Linux tarball carries them in `THIRD-PARTY-LICENSES.txt`.
- **A Mac app**: `task app` builds, signs and opens `Tap to Yap.app`, and `task mac-cert` makes the free certificate that lets macOS remember its permissions between builds.
- **The earbud tap on macOS**: while it is in use, Tap to Yap takes the play control, since macOS gives an earbud's tap to the app that is playing; off, or with the app Off, it lets go.
- **A notice when macOS answers the same double tap**: if Apple's Dictation or Siri also comes up on two taps of Command, the app says so once and names the setting to change. It reads those settings and never changes them. It replaces the line about Dictation that `task app-open` printed.

### Changed

- **With the earbud tap on, a yap on a Mac records with the Mac's own microphone** when the default one is an earbud's: an earbud whose microphone is open is in a call, so the tap that ended a yap also brought up Apple's "Microphone Off" notice, and one just after a yap was lost. Pick the earbud's microphone in the settings to use it anyway. Without the earbud tap nothing changes.
- **The icon is a laughing lemon**, on the Mac and in Linux launchers, and the mark in the menu bar and the tray.
- **`taptoyap status` says `earbud=on` on a Mac** while the earbud tap is switched on and the app is not Off, so a music player that holds the earbud's tap can leave it to a yap, with `taptoyap toggle`. Any other player keeps its tap.
- **The earbud tap on a Mac is off until you turn it on**: macOS does not tell an app whether a "play" came from an earbud or from the keyboard's play key, so with it on by default, pressing play to resume music started a yap. Turned on in the settings, it works only while your sound goes to a Bluetooth earbud and no other app is playing, and then the play key starts a yap too; with the speakers or a wired headset, neither does. Nothing changes on Linux.

- **The agent prompt no longer stops off NixOS**: it points at "Install on other distros", and if the install is blocked on the machine it tells the agent to clone the repository, make it work there, and ask before offering the fix back as a pull request. The README's "Tell your agent" block and the website's copy are the same text.

- **The README reads for a stranger on a Mac or on Linux**: the Mac part says, in order, to turn off Apple's own two taps of Command, how to get Nix and the command line tools, which two permissions macOS asks for and why, what the app can and cannot see, and how to remove everything; the agent prompt points a Mac at it. Every command runs as written (`task app-open` inside `nix develop`, the model named in the config by one line), Linux says how to remove it, and the text says each thing once and is shorter. The microphone question on a Mac now says it also opens while you test it in the settings.

- **A dropdown terminal's window class is no longer built in**: the list of terminals the app pastes into with Ctrl+Shift+V names no one's dropdown. A terminal whose class that list and the "term" rule miss goes in `typing.terminals` in the config file, as the settings in the Nix module do for a fresh file; until it is listed it takes a plain Ctrl+V, which a terminal reads as a raw `^V`.

### Fixed

- **The pop-up shows less that was not said**: a song or other voices in the room no longer appear in it as words while you speak, only a voice that stands clear of the room does, and the first words of a phrase wait for a little more sound (1.2 seconds in place of 0.8). What is typed is the same.
- **Dictation in a noisy room is no longer lost**: with a fan, an air conditioner, a copier or other voices behind you, the app could take your speech for the room, end the yap after three seconds and type nothing. A voice is now told from the noise by its pitch, so it is heard when it is only a little louder.
- **A graphics error no longer silences the app**: when the graphics chip failed once, even by another program's fault, every yap after it lost its words until the app was restarted. The speech model is now loaded again at once and reads the same recording, so nothing is lost.
- **An earbud's tap ends a yap on a Mac**: while an app records, macOS 14 and later turn the tap of some AirPods and Beats into a mute gesture, and Tap to Yap had not asked for it, so the second tap brought up Apple's message that the app does not support it. That tap now ends the yap, however the yap began and with the earbud tap on or off, and the next yap hears you again.
- **Quick shortcuts no longer open the microphone on a Mac**: Command+C then Command+V, or two Command+clicks, within 0.4 seconds counted as a double-tap of Command, and one shortcut ended a yap. The app now reads how many key presses and clicks macOS has counted, never which, each time a modifier key moves: if the count moved, it was no tap. A real double-tap is as quick as before and needs no new permission.
- **A long words list no longer loses its first words**: Whisper keeps only the last 223 tokens of its prompt, and sixty everyday names and tools came to 225, so the cut took the top of `words.jsonl`, the words the README says to put first. The prompt now lists them last first, so a cut takes the words at the bottom of the 60 instead. The same holds for a server engine that cuts the same way.
- **niri: the words land only in the window the yap started in**: the start-window guard asked only Hyprland and Sway which window has focus, so on niri a yap typed into whichever window had focus when it ended. It now asks niri (`niri msg --json focused-window`) too.
- **KDE Plasma: the paste verdict works**: KWin offers the standard data-control protocol (`ext`) and not the wlroots one, so the app fell back to `wl-copy` and could not tell a paste from nothing; it now serves the clipboard offer over either, and a paste that went nowhere is told as such on KDE too.
- **`task test-land` is back**: one entry that runs the whole unit suite within a time budget and prints one verdict line (`test-tier: ok ...`, red, or over budget), which the merge pipeline reads; the release had dropped it, so changes went in without a test run.

### Security

- **The pop-up says where your voice goes**: while a server reads your yaps, the line of words names it, and so do the settings; if a server only tidies your words, it is named once the yap is over. The settings and the README also say that the connection is not encrypted.
- **A model file is checked before it is loaded**: a changed or damaged one is refused, by its checksum. If `engine.model` names a model of your own, put its sha256 in `engine.model_sha256`; the message prints it. The Mac app loads only the two models it knows.
- **No other program can load its code into the Mac app** and so borrow the microphone and the typing you allowed it: it is signed with the hardened runtime. It also starts macOS's own helpers by their full path, and `listen`, which shows no window, does not run as the app.
- **The release job's right to write is kept from the build**: the code of the dependencies runs in a job that can only read the repository.

### Removed

- **Enter no longer ends a yap**, on any system: a yap ends on a tap or after quiet, and the app never presses Enter after the paste. The `taptoyap sent` verb is gone, and so are the Home Manager module's Enter and keypad Enter binds; a bind of your own that still runs `taptoyap sent` now gets the usage line and exit 2, so remove it.

## [0.1.2] - 2026-12-22

**Two security fixes. If you use 0.1.0 or 0.1.1, update.** On NixOS: `nix flake update taptoyap`
in your configuration, then switch. Your config and your words stay as they are.

### Security

- **Enter no longer runs what was heard**: if you ended a yap by pressing Enter, the app pasted the words and then pressed Enter itself. In a terminal, the shell ran them at once, before you had read them, and they could be misheard, or said by somebody else in the room or on a television. This affects everybody who ends yaps with Enter, on 0.1.0 and 0.1.1. Enter still ends the yap, but the app now never presses it: the words wait in the window until you press Enter yourself, so a chat message needs that second Enter too. Until you have updated, end a yap in a terminal with a tap or by going quiet, never with Enter.
- **Hidden characters no longer reach the window**: text that came from a server was pasted with any control characters it held. A server, or somebody on the network between you and it (the connection is not encrypted), could use them to make some terminals run a command as the words arrived, without any Enter. This affects you only if you set a server of your own, to read your yaps or to tidy them; with neither, which is the default, it does not. Every text is now one line of visible characters before it is pasted, and what `taptoyap listen` prints is too. Until you have updated, do not yap into a terminal with a server set.

## [0.1.1] - 2026-12-21

### Added

- **A live check of the tidy-up against a real model**: `cargo test --test live_tidy -- --ignored --nocapture` runs the real tidy-up on twenty transcripts (fillers, a trailing "um", names from the words list, numbers, an instruction inside the text, German, a long one) against the endpoint named by `TAPTOYAP_TIDY_URL`, `TAPTOYAP_TIDY_MODEL` and, optionally, `TAPTOYAP_TIDY_KEY_FILE`, and prints each answer with its time and whether the guard took it.

### Fixed

- **An earbud's thump or a hard key press at the end of a yap is no longer read with the last words**: the last piece is cut after the last stretch of speech that holds a pitch, not after any sound as long as a word, so a thump of 100 ms or more (it has no pitch) that came within the pause that ends the yap no longer gives the speech model something to write "Okay." or "Thank you." for.
- **The tidy-up keeps a dictation whose names the words list puts right**: "ask glenn and lindah about the hyperland config" tidied to "Ask Glen and Linda about the Hyprland config." was refused as losing content words, so the words as heard were typed; a name respelled from the words list now counts as a said word kept.

## [0.1.0] - 2026-12-20

The first release: tap an earbud or double-tap Super, speak, and the words are typed into the
window you were in. Linux on Wayland (NixOS), Apache-2.0.

### Added

#### Yapping

- **Start and stop a yap**: tap the play/pause button of a Bluetooth earbud, or double-tap Super.
  A yap ends on a tap, on Enter, or after 3 seconds of quiet (`audio.quiet_end`, or `"off"`).
  `taptoyap toggle`, `on`, `off` and `status` drive a running instance from a script (with none
  running they say `taptoyap is not running` and exit 1), and `taptoyap reload` re-reads the config
  file.
- **The earbud tap** reads only a Bluetooth AVRCP input device: the bus, name and keys are checked
  in sysfs, so no keyboard, mouse or other device is ever opened, and a Bluetooth keyboard's media
  keys never start a yap. While the app is on, the earbud is grabbed so the tap does not also play
  or pause music; switching the app off gives it back. An earbud that connects later is picked up
  without a restart. `trigger.bluetooth_tap = false` turns it off.
- **Double-tap Super and Enter** come from compositor binds that call `taptoyap tap down`,
  `tap up` and `sent`; the app counts the taps (Super up within 300 ms of down, two within
  400 ms), and Super with another key or the mouse is no tap. Enter ends a running yap, types the
  text, then presses Enter for you. Nothing ever reads the keyboard. The verbs send their line and
  exit at once, and exit silently when the app is not running.
- **The yap is typed once, when it ends**: the pop-up shows your words as you speak, but nothing
  reaches the app until the yap is over. Then the whole yap is read once more with all its context
  and pasted in one go, so a mid-yap mishearing is never typed and left behind. The text goes in by
  clipboard plus paste key (Ctrl+Shift+V in a terminal, Ctrl+V elsewhere), umlauts intact. The
  words stay on the clipboard after every paste, landed or not, so a miss is one Ctrl+V away; the
  clipboard as it was before is replaced by the last yap, as in most dictation apps. Any window
  class containing "term", and Tilix, counts as a terminal; one the built-in rules miss, such as a dropdown terminal, goes in
  `typing.terminals`, a list of window classes. On Hyprland only the window the yap started in
  receives it. While you are in another app the pop-up stays up ("Waiting for firefox: go back to
  it") and fades when the words land.
- **A paste that lands nowhere stays on your clipboard, with a message**: on Hyprland, Sway and
  other desks with data-control, Tap to Yap offers the text itself and sees whether a program
  read it. None within half a second, or the start window never came back, and the words stay on
  the clipboard, no Enter follows, the problem sound plays and
  the pop-up says "Went nowhere! Paste it from your clipboard." The pop-up's edge and that line
  turn red in both styles, and in the Full pop-up the figure throws both hands up, head tilted and
  mouth open (one more frame per figure, about 12 KB each), so a lost yap pulls the eye. Text from
  a server is joined onto one line, so a newline never sends a chat message mid-yap. "Went nowhere"
  is right with a clipboard history running: a history's own read of the words no longer counts as
  the paste.
- **Speech engines** through transcribe.cpp, with the models pinned and built in by Nix (the app
  downloads nothing at run time): Whisper large-v3-turbo on the GPU through Vulkan is the default
  and falls back to the CPU if the GPU will not load it; Parakeet TDT 0.6B v3 on the CPU is
  `engine.name = "parakeet"`; `engine.name = "endpoint"` sends the whole yap to your own
  OpenAI-compatible transcription server (the pop-up then shows only the level and time).
  `engine.model` names the server's model, or a model file that replaces the packaged one.
- **Words that were said, and only those**: a pause detector decides what is speech, and a run
  of sound counts as words only when it is voiced (the last 60 ms repeat at a pitch, as a vowel
  does and a breath does not, however loud or long). Quiet, breath, room noise and the click of
  the tap that ended the yap never reach the model, a long sentence is cut in a pause and not in a
  word, and Whisper is told to drop segments it judges non-speech, so a yap that held only a
  breath reads nothing instead of "Thank you.", "Hey" or "Let me see."
- **Quiet clicks** for listening (once the microphone really delivers sound), done and problem,
  played with `pw-play`; `sounds.clicks = false` turns them off.
- **A hung model does not freeze the app, and a slow one is not taken for hung**: each reading of
  a local model is judged by its own length, 10 s plus three times its audio; one that takes
  longer is given up, the words the pop-up showed are typed, the error is shown and the model is
  loaded again for the next yap. A yap with no speech queues no final reading, and speech the
  engine reads as no words says "it heard no words" with the problem sound instead of ending as
  done with nothing typed. A change to the engine, the words or the microphone loads the model
  right then, not at the next tap, so the first words of the next yap are heard. `taptoyap`
  commands give up after 30 s without an answer.
- **A stop does not lose the yap**: `taptoyap run` answers SIGTERM, SIGINT and SIGHUP like the
  tray's Quit. The yap in progress is ended and typed and the process exits 0, so a service
  restart or a logout loses no words; a second signal exits at once. Quit
  waits for the yap to be typed rather than dropping it. If the typing thread ever crashes, the
  app says so and exits non-zero so the service starts it again.
- **Idle costs nothing**: between yaps the app sleeps until something is said, about 7 wakeups
  over a minute instead of about 80 a second.

#### The pop-up and tray

- **The Full pop-up** (default, `ui.popup = "full"`): a card with a figure standing by, Glen or
  Linda (`ui.persona`), dark between words and lit while you talk, with a voice wave, the timer
  and your newest words beside it. On Hyprland the head follows the mouse pointer smoothly, up to
  30 degrees each way and 15 up or down, and faces front without Hyprland. It opens on the screen
  the yap started on. The figures are baked images (a grid of 9 by 3 head poses, about 770 KB), so
  the app carries no 3D engine.
- **The preview shows how you said it** (both styles): the newest words are dimmer and settle to
  full when the next arrive, a word said loudly (6 dB over the yap's own median) is bold, and a
  word the model was unsure of has a dotted underline. Nothing on the line moves when a word turns
  bold. With Parakeet each word is measured and scored by the model; with Whisper, which gives no
  word places or confidence, emphasis is per refresh and nothing is underlined. The typed text is
  unchanged. The thresholds come from one spoken sentence and are worth re-checking on real
  speech.
- **The Minimal pop-up** (`ui.popup = "minimal"`): a slim capsule at the bottom centre with the
  wave, the timer and one line of words. Both are layer-shell overlays that are click-through and
  never take focus.
- **The tray**: a microphone icon, dimmed while off, red while yapping. A left click switches Tap
  to Yap on or off; the menu says "Start yapping" or "Stop yapping", opens Settings and quits. With
  no tray host the app runs without an icon.
- **A launcher entry** (`taptoyap open`) starts Tap to Yap again after a quit, or opens its settings
  when it is already running.

#### Settings and words

- **A settings window**, from the tray or the launcher: a floating panel in the screen corner that
  follows your system's light or dark theme. It sets the engine, the triggers, stop-after-quiet,
  the pop-up style and figure (shown live; "Hear me" opens the microphone for the stage until you
  click it again, the quiet that ends a yap passes, a real yap starts or the window closes, and
  types nothing), the clicks, the microphone and the tidy-up server. It shows no file path and no
  word list; words are taught through the README's one agent prompt. The panel closes when you
  click away from it, and nothing in it changes size while you use it. On Hyprland it fits a short
  screen (its sections scroll inside it) and counts a turned monitor's width and height the right
  way round. There is no save button: each change is checked, written to `config.toml` and applied at once, and a value the
  config refuses shows its reason and leaves the file as it was. It writes only values that differ
  from the defaults, so a later default reaches you; it rewrites the file whole, so comments and
  key order are not kept.
- **One config file**, `~/.config/taptoyap/config.toml`, every key with a default. A mistyped key
  is an error, not a silent no-op, and every key takes effect on `taptoyap reload`; a speech model
  is loaded again at the next yap only when the change can reach it.
- **Your words** live in `words.jsonl` beside it: one JSON object per line with `term` and
  optionally `said` and `note`, checked by `words.schema.json`. The speech model is told the first
  60 terms, the tidy-up all of them. A bad line is skipped with one message naming file, line and
  field. `said` is the wrong spellings the speech model writes for a word; only the tidy-up reads
  it, so it does nothing with the tidy-up off.
- **Tell your agent**: the README's one prompt installs Tap to Yap (on NixOS, or says plainly that
  it is NixOS on Wayland for now) and teaches it your words in one go: it finds your names,
  projects, products, jargon and acronyms from what it can see without asking, puts the ones that
  came out wrong first (only the first 60 reach the speech model), leaves out ordinary words and
  anything private, keeps the lines already in the file, reloads until nothing is skipped and shows
  what it added as proven or guessed. The website's agent block is this text. `taptoyap words`
  prints it with the file's reference, where the file is, how many words each model reads,
  whether the tidy-up is on and the lines skipped, without the app running, and `taptoyap reload`
  (and `status`) answer `words=<n> skipped=<m>` and, when a line was skipped,
  `first_skip=line N: why`, so an agent checks its own work in one command.

#### The tidy-up (optional)

- **Tidy-up through your own server**: `tidy.on = true` sends the whole yap once, when it ends,
  to an OpenAI-compatible chat server (`endpoint.url`, `model`, and a key read from
  `endpoint.key_file` on every call, never stored or logged), which removes fillers and fixes
  punctuation. Plain `http://` only; put a local proxy in front of a cloud service. A yap under
  four words is not sent. It leaves a spoken self-correction as said. On any error, timeout or an
  answer that lost or added words, the words as heard are typed with one error. An answer whose
  last word is none of the speaker's last three (a closing "Okay." or "Thank you." added after the
  words) is refused the same way, however long the dictation; a trailing filler it strips ("um",
  "you know") still passes.

#### Install and build

- **NixOS and Home Manager modules**: `programs.taptoyap.enable = true;` in each. The NixOS module
  installs the package and one udev rule that lets your login read your earbud's AVRCP input and
  nothing else. The Home Manager module runs `taptoyap run` as a user service and, on Hyprland
  (Lua config), binds double-tap Super and Enter. `settings` seeds `config.toml` once and never
  overwrites it, and the service opens no internet socket unless `allowNetwork = true`.
- **Privacy**: no telemetry, no update check, no model download, and nothing leaves the machine
  unless an endpoint is configured, and then only to that address.
- **A Nix package** built with crane: the dependencies (GPUI, transcribe.cpp) are their own
  derivation, so a change to the app rebuilds only the app, and a new version (a release) reuses
  the dependency build, because it is built with the app's own version held fixed. The build
  compiles at most 6 crates at once (peak memory near 4 GiB).
- **A short README a stranger can follow**: the characters, the one prompt to paste to an agent,
  and "Install on NixOS" as one complete `flake.nix`. The config, your own server, the models and
  their credits, and the build are collapsed blocks at its end, and an under-construction banner
  opens it (`img/under-construction.gif`, 9 KB). There is no `docs/` folder: `AGENTS.md` is what
  an agent working on the code needs, and its "How the code fits" maps the code. The README names
  the copyright holder.
- **For contributors**: `task lint` (formatting, clippy, the dependency licence check and a
  `size:` line), `task test`, and `task try` (runs this checkout, pausing an installed instance and
  restoring it; `task try-build` builds what it builds, alone, so a revision built ahead starts at
  once). `task lint` also audits the dependencies against a RustSec advisory pin (`cargo audit`,
  offline) and fails on an `unsafe` block without a `// SAFETY:` comment.

### Known limits

- **Whispered speech is not taken for words.** It has no pitch, so the voiced-speech check treats
  it like a breath and a whispered yap reads nothing. Speak at a normal voice.
- **A paste that lands nowhere stays on your clipboard.** Some apps ignore a pasted yap, and a desk
  without data-control cannot tell: there the pop-up says nothing. The words are on your clipboard
  either way, and where it can tell the pop-up says so.
- **A yap finished with the pointer over another app waits.** The words wait for you to go back to
  the window it started in; a Wayland app only takes the clipboard when it has focus.
- **Went nowhere can miss an app that reads the clipboard** without a text field to put it in, such
  as a media player or a browser page with no field focused.
