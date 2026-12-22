<img src="img/under-construction.gif" alt="Under construction: hazard stripes, Glen in a hard hat, a lemon." width="468">

# Tap to Yap

<img src="share/icons/hicolor/scalable/apps/taptoyap.svg" alt="" width="96" align="right">

**Do you have thoughts? Good. You are our customer.**

Tap an earbud once. Yap. It types, wherever your cursor is, on your own computer. Nothing leaves
it unless you say where.

## Say the thing. It types the thing.

1. **Tap.** One earbud, once (on a Mac, switch that on first). Or double-tap Super on Linux,
   Command on a Mac.
2. **Yap.** All of it. Go in circles.
3. **Any app.** Wherever the cursor is. Who cares which.

Tap again, or go quiet for three seconds, and it types the lot. Once.

<img src="img/tap.webp" alt="Glen taps the earbud in his ear, once, pleased." width="480">

For a Mac with Apple silicon, and Linux on Wayland (Hyprland, Sway, niri, GNOME or KDE Plasma): NixOS,
or any other distro (folded under NixOS). Install it below, or paste "Tell your agent" to an agent and it does the lot.

**Languages.** The speech model knows about a hundred and works out by itself which one you speak. Only
English has been measured; with a strong accent it sometimes picks the wrong one.

**What it hears.** The microphone opens only for a yap, or while you test it in the settings. The
speech model runs on your computer, and nothing is sent anywhere unless you name a server of your
own: no telemetry, no update check. It never reads what you type. Your words are pasted through the
clipboard and stay there, in place of what was on it. While the earbud tap is on, that tap is Tap to
Yap's, not your music's.

## On a Mac

Apple silicon, macOS 14 or later (tried on macOS 27 only), built from this repository with
[Nix](https://nixos.org/download/); no Xcode, no Apple account. Have 7 GB free.

1. **Turn off Apple's own two taps of Command**, or Dictation or Siri starts too. In System
   Settings, set the Dictation shortcut (under Keyboard) and Siri's keyboard shortcut (under Siri,
   or Apple Intelligence & Siri) to anything but pressing Command twice. The app tells you, once,
   when it finds either still there.
2. **Get Nix.** Its installer asks a few questions:

   ```sh
   sh <(curl --proto '=https' --tlsv1.2 -L https://nixos.org/nix/install)
   ```

   Then open a new terminal, turn on two features of Nix, and get Apple's command line tools (for
   `git`). Wait for their installer to finish; if you have them already, it says so:

   ```sh
   mkdir -p ~/.config/nix && echo 'experimental-features = nix-command flakes' >> ~/.config/nix/nix.conf
   xcode-select --install
   ```

3. **Build it.** `nix develop -c` runs a step with the project's pinned tools, `task` among them:

   ```sh
   git clone https://github.com/Smitner-Studio/taptoyap && cd taptoyap
   nix develop -c task mac-cert
   nix develop -c task app
   ```

   `task mac-cert` is needed once: it makes a certificate of your own, so macOS remembers what you
   allow. `task app` builds, signs and opens the app.

   The certificate is self-signed, signs code on this Mac only and lives in your login keychain.
   The first build fetches the toolchain and the 620 MB speech model and takes a while; the app
   itself downloads nothing. When macOS asks whether `codesign` may use the key, type your password
   and choose Allow; it asks again at the next build. Always Allow ends the asking, but then any
   program you run could sign itself as Tap to Yap and use the microphone and the typing you
   allowed it.

Double-tap Command to start a yap, tap it once to end it; the menu bar's lemon does the rest.

**To update**, run `git pull && nix develop -c task app` in the clone. macOS keeps what you allowed,
because the new build is signed with the same certificate; without one it asks again every time.

**The earbud tap is off until you turn it on** in the settings, because macOS does not say whether a
"play" came from an earbud or from the keyboard's play key. Turned on, it works while your sound
goes to a Bluetooth earbud and no other app plays, and during that time the play key starts a yap
too. A wired headset's button never does. With it on, a yap records with the Mac's own microphone
unless you pick one in the settings: while an earbud's microphone is open, macOS takes its tap for a
call's mute and shows "Microphone Off".

Ending needs no switch: the tap that mutes you in a call (some AirPods and Beats have one) ends any
yap, however it began.

The app is `target/Tap to Yap.app` in the clone, and needs the clone where it is. It does not start at login: double-click it, or
run `nix develop -c task app-open`. Its command line is
`"target/Tap to Yap.app/Contents/MacOS/taptoyap"`.

**What macOS asks for, and why.** Until both are allowed, the menu bar's lemon shows an exclamation mark and its
menu opens the right page.

- **Microphone**, to hear you. The orange dot in the menu bar shows when it is open.
- **Accessibility** (newer macOS names it otherwise), to press Command+V in the app you were in and
  to see the modifier keys.

**What it can and cannot see.** Modifier keys going down and up (Command, Shift, Option, Control,
Fn, Caps Lock), no other key. Each time one moves it also reads how many key presses and clicks
macOS has counted, never which, so it knows Command+C or a Command+click from a tap of Command and
still cannot know what you type. It sees which app is in
front, to paste there, and where the pointer is, for the pop-up's figure to look at. It writes the
clipboard and never reads it. What it pastes is marked so clipboard histories skip it; words it could
not paste are not, so a history may keep them. On a Mac the words are for that Mac alone: Handoff
does not offer them to your other devices.

**Remove it.** Quit it from the menu bar. These lines remove, in this order, its permissions, the
certificate with your trust in it, and your settings and words:

```sh
tccutil reset All studio.smitner.taptoyap
security delete-identity -t -c "Tap to Yap Local Signing"
rm -rf ~/.config/taptoyap
```

Delete the clone, which holds the app, and run `nix-collect-garbage` to free the toolchain and
the model.

## Install on NixOS

Add the flake, enable both modules, switch. The NixOS module installs the package and one udev
rule that lets your login read your earbud's tap button (and nothing else). The Home Manager module
runs Tap to Yap as a user service and, on Hyprland, adds the double-tap Super bind.

```nix
# flake.nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";
    home-manager = {
      url = "github:nix-community/home-manager/release-26.11"; # the release that matches nixpkgs
      inputs.nixpkgs.follows = "nixpkgs";
    };
    taptoyap.url = "github:Smitner-Studio/taptoyap";
  };

  outputs = { nixpkgs, home-manager, taptoyap, ... }: {
    nixosConfigurations.myhost = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        ./configuration.nix # your machine, with your user "you"
        taptoyap.nixosModules.default
        home-manager.nixosModules.home-manager
        {
          programs.taptoyap.enable = true;
          home-manager.users.you = {
            imports = [ taptoyap.homeManagerModules.default ];
            home.stateVersion = "26.11"; # Home Manager's own required line: your NixOS release
            programs.taptoyap = {
              enable = true;
              settings.ui.persona = "linda"; # any key of the config file; only what you set is written, once
            };
          };
        }
      ];
    };
  };
}
```

On Hyprland, Home Manager needs `wayland.windowManager.hyprland.configType = "lua"`; elsewhere bind
Super yourself, as step 5 of "Install on other distros" says. Check it with `taptoyap status`. The tray icon (your bar
needs a tray, such as Waybar's) turns it off and on, opens the settings and quits. Only the
earbud's own tap starts a yap, not the keyboard's media keys. To remove it, take those lines out,
switch, and delete `~/.config/taptoyap`.

<details>
<summary>Install on other distros</summary>

Hyprland, Sway and niri work as they are. GNOME and KDE Plasma ask you first: see "On GNOME and KDE
Plasma" below.

**1. Get it.** On x86_64, download the tarball and its `.sha256` from
[Releases](https://github.com/Smitner-Studio/taptoyap/releases), check it
(`sha256sum -c taptoyap-*.tar.gz.sha256`), unpack it and put `taptoyap` on your `PATH`. Elsewhere,
build it (step 2).

**2. Packages.** To run it (a Wayland desktop has most of these already):

```sh
# Ubuntu
sudo apt install libvulkan1 mesa-vulkan-drivers libxkbcommon0 libfontconfig1 wl-clipboard wtype pipewire-bin
# Fedora
sudo dnf install vulkan-loader mesa-vulkan-drivers libxkbcommon fontconfig wl-clipboard wtype pipewire-utils
```

To build it too, about four minutes (rustup reads the pinned toolchain from `rust-toolchain.toml`):

```sh
# Ubuntu
sudo apt install build-essential cmake pkg-config glslc spirv-headers libvulkan-dev libxkbcommon-dev libfontconfig-dev curl
# Fedora
sudo dnf install gcc gcc-c++ make cmake pkgconf-pkg-config glslc spirv-headers-devel vulkan-loader-devel libxkbcommon-devel fontconfig-devel curl

curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain none
. ~/.cargo/env
cargo build --release --locked
```

The program is then `target/release/taptoyap`.

**3. The model.** The app never downloads one. Fetch Whisper large-v3-turbo (620 MB), check it and
name it in a new config file:

```sh
mkdir -p ~/.local/share/taptoyap ~/.config/taptoyap && cd ~/.local/share/taptoyap
curl -LO https://huggingface.co/handy-computer/whisper-large-v3-turbo-gguf/resolve/18ada752005f5fddef499256f9a458d0b37a203a/whisper-large-v3-turbo-Q5_K_M.gguf
echo "06fc9923c09fb3ae878ea12c34d1be3ed18fad039ab14b4b045c7b6c40af56b2  whisper-large-v3-turbo-Q5_K_M.gguf" | sha256sum -c
printf '[engine]\nmodel = "%s"\n' "$PWD/whisper-large-v3-turbo-Q5_K_M.gguf" >> ~/.config/taptoyap/config.toml
```

**4. The earbud.** One udev rule lets your login read the earbud's tap button and nothing else. Put
it in place, then reconnect the earbud:

```sh
echo 'SUBSYSTEM=="input", KERNEL=="event*", DEVPATH=="/devices/virtual/input/*", ATTRS{id/bustype}=="0005", ATTRS{name}=="* (AVRCP)", TAG+="uaccess"' | sudo tee /etc/udev/rules.d/70-taptoyap-avrcp.rules
sudo udevadm control --reload
```

**5. Start it and bind the keys.** Run `taptoyap run` at login (your compositor's autostart; on
Sway, `exec taptoyap run` in its config) and check it with `taptoyap status`. Bind Super's press to
`taptoyap tap down` and its release to `taptoyap tap up`; where your desktop cannot bind a lone
Super, bind `taptoyap toggle` to a key instead. `taptoyap settings` opens the settings, and
`taptoyap off` pauses it.

**To remove it**, delete the binary, the binds, `/etc/udev/rules.d/70-taptoyap-avrcp.rules`,
`~/.config/taptoyap`, `~/.local/share/taptoyap` and `~/.local/state/taptoyap`.

</details>

<details>
<summary>On GNOME and KDE Plasma</summary>

Tried on GNOME 51 and on KDE Plasma 6.8's window manager, both without a screen and with test words,
not yet at a real desk.

**Allow it to type, once.** Both let an app press keys only with your permission, so the first start
asks. GNOME's window is called Remote Desktop and does not name the app: switch on Allow Remote
Interaction, leave Remember This Selection ticked, and press Share. KDE's is called Remote Control
Requested: press Share. The next start does not ask. If you say no, nothing is typed: each yap's
words wait on the clipboard, the pop-up says so, and the next start asks again.

**On GNOME**

- The pop-up is an ordinary window in the middle of the screen, and it has the keyboard while you
  talk. It closes before the words are typed.
- GNOME does not tell an app which window has focus. The words go to the one that has it when the
  yap ends, even if you began in another, and the app cannot tell when a paste went nowhere.
- For the same reason it cannot tell a terminal, which pastes with Ctrl+Shift+V. If you talk to
  terminals most, put `paste_key = "ctrl-shift-v"` under `[typing]` in the config file.
- There is no tray icon without a tray extension; `taptoyap settings` opens the settings.

**On KDE Plasma** the words wait for the window you began in, as on Hyprland. KDE shows a
notification, Remote Control Started, at the first yap after each later start.

</details>

## Tell your agent

Paste this to an agent and it installs Tap to Yap and fills in your words, in one go.
`taptoyap words` prints it too.

```text
Install Tap to Yap for me, then teach it my words. Do the whole job without asking me questions,
except the one in step 1.

1. Install. In the README at https://github.com/Smitner-Studio/taptoyap follow "On a Mac" on a
   Mac, "Install on NixOS" on NixOS, or "Install on other distros" on any other Linux; then check
   that `taptoyap status` answers. If the install is blocked on this machine, clone the repository,
   make it work here anyway, then ask me (with your interactive question tool, if you have one)
   before offering the fix back as a pull request.
2. Find my words: names of people, projects, products and places, jargon, and acronyms I say
   aloud. Take them from what you can see on this machine: my recent prompts and notes, my project
   and repository names, the tools I use, and any dictation of mine that came out wrong. Ask me
   only if you can see nothing at all.
3. Write them to ~/.config/taptoyap/words.jsonl as the README's "Teach it your words" says. Put the
   ones that came out wrong first (proven), then the rest by how often I say them: the speech model
   reads only the first 60. Leave out ordinary words, whole sentences and anything private
   (passwords, addresses, health). Keep the lines already in the file; add, never rewrite.
4. Run `taptoyap reload` until its answer says skipped=0.
5. Show me what you added as a short list, each marked proven or guessed.
```

## Teach it your words

`taptoyap words` prints this, with the file's path, its word count and whether the tidy-up is on.

The words are in `~/.config/taptoyap/words.jsonl` (under `$XDG_CONFIG_HOME` when that is set). The
app only reads it, at start and on `taptoyap reload`; no file is no words. One JSON object per line,
blank lines ignored, any other field an error:

| field  | required | meaning |
|--------|----------|---------|
| `term` | yes      | the word exactly as it should be written |
| `said` | no       | how the speech model misspells it (`"smit ner"` for Smitner). Only the tidy-up (an optional pass through a chat model of your own) reads it, to put it right, so leave it out unless you saw the mistake |
| `note` | no       | for whoever keeps the file; never sent anywhere |

```jsonl
{"term": "Smitner"}
{"term": "NixOS", "said": ["nix oh ess", "nicks os"], "note": "the operating system"}
{"term": "Tap to Yap"}
```

The words tell the models what to expect and never rewrite the text. The speech model (Whisper or a
server; Parakeet takes none) is told the first 60 `term`s; past 60, a word reaches only the
tidy-up, when it is on. Whisper reads at most about 220 tokens of them, and sixty long names can
pass that: then the last of the 60 go first, so put the words that matter most at the top.

Check the file with `taptoyap reload`: its answer ends `words=<n> skipped=<m>` and, when a line was
skipped, `first_skip=line N: why`. A bad line is skipped and the rest still load.

## Settings, your own server, and building

Every setting is in `~/.config/taptoyap/config.toml`; a missing file is all defaults. The settings
window edits it at once and keeps no comments; after a hand edit, run `taptoyap reload`.

<details>
<summary>Your own server (optional)</summary>

The tidy-up removes fillers and fixes punctuation after a yap, through any OpenAI-compatible chat
server you run. On NixOS it needs `programs.taptoyap.allowNetwork = true;` in the Home Manager block,
even for a server on this machine.

```toml
[tidy]
on = true
# prompt = "..."             # your own instruction; unset uses the built-in one

[endpoint]
url = "http://host:8000/v1"   # plain http only: see below
model = "your-model"           # the tidy-up's chat model
key_file = "/path/to/key"     # the file holds the key; the key is never in the config
```

**The connection is not encrypted.** Whoever is on the network between you and the server can read
what is sent (your words or your voice, your words file and the key) and change the answer. Use a
server on this computer or on a network you trust; for one further away, run a proxy or a tunnel that
encrypts on this computer and give its address.

It never loses words: if the server fails, the words as heard are typed and one error shows. It
leaves "at five, no wait, at six" as said; a big enough model can be asked to apply it in
`tidy.prompt`.

For the server to hear you too, set `engine.name = "endpoint"` and `engine.model` to its speech
model (unset, `endpoint.model` is sent). The whole yap goes in one `POST {url}/audio/transcriptions`
when it ends, so the pop-up shows no words while you speak; it says where your voice goes instead.

</details>

<details>
<summary>Models and credits</summary>

Both models are GGUF files converted for [transcribe.cpp](https://github.com/handy-computer/transcribe.cpp),
which runs them, and pinned by Nix. The app checks a model file's checksum before it loads it and
refuses any other file. On Linux you can still use a model of your own: name it in `engine.model` and
its sha256 in `engine.model_sha256`. A model file can harm the program that loads it, so use one you
trust.

- **Whisper large-v3-turbo** (the default), by OpenAI, MIT licence, Copyright (c) 2022 OpenAI.
  Converted and quantised (Q5_K_M) by handy-computer; the weights were not retrained.
  Source: https://huggingface.co/openai/whisper-large-v3-turbo
- **Parakeet TDT 0.6B v3** (`engine.name = "parakeet"`; packaged on NixOS), by NVIDIA,
  [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Converted and quantised (Q8_0) by
  handy-computer; the weights were not retrained, so the changes are the format and the reduced
  precision. Source: https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3

</details>

<details>
<summary>Build and test</summary>

`nix develop` opens a shell with the pinned toolchain, go-task and the checks. In it:

- `task build` runs `cargo build`, and `task test` runs `cargo test`.
- `task lint` checks formatting, clippy, licences and advisories (`deny.toml`).
- `task --list` shows the rest.

</details>

Apache 2 licence, free to use, copy, change and share. Not valid inside the helicopter.
Copyright 2026 Smitner Studio. The models keep their own licences. [Changelog](CHANGELOG.md)
