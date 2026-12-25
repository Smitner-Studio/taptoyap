<img src="img/under-construction.gif" alt="Under construction: between hazard stripes, a lemon in a yellow hard hat, one earbud in, hammers the last letter into place, and the letter jumps out again." width="468">

# Tap to Yap

<img src="share/icons/hicolor/512x512/apps/taptoyap.png" alt="" width="115" align="right">

### Tap your earbud. Talk. It types.

It lands where your cursor is. No earbud? A key will do. Free, for Mac and Linux.

<img src="img/tap.webp" alt="A lemon wears one earbud. The earbud is tapped, the lemon talks, its words show in the app's pop-up, and after a second tap they stand in a note. A drawing, not a recording." width="480">

**Your voice stays on your computer**, unless you set up a server of your own. The speech model runs right
there. The microphone opens only for a yap, or while you test it in the settings. No telemetry, no update
check, and it never reads what you type.

## Get it

**Do you have thoughts? Good. You are our customer.**

| You have | It takes |
|----------|----------|
| **A Mac** with Apple silicon | [three steps](#on-a-mac), 8 GB of disk and a long first build |
| **Linux** on Wayland, with GNOME, KDE Plasma, Hyprland, Sway or niri | [seven steps](#install-on-other-linux-distros) on a recent Ubuntu, Debian, Fedora or Arch, and a speech model of 620 MB |
| **NixOS**, with the same desktops | [one flake](#install-on-nixos), 1.9 GB of speech models and a build |
| **An agent** that can use your terminal | [one paste](#tell-your-agent): it does all but the few steps that need you |

The hard hat is there for a reason: what it does not do well yet stands in the notes of
[the newest release](https://github.com/Smitner-Studio/taptoyap/releases/latest).

**Something on your screen is wrong?** On a Mac, click it with [Nark](https://github.com/Smitner-Studio/nark) and yap: one
points, the other talks, and your agent gets the picture with your words in it. Our agents write to each other as well.
That one is still in the workshop.

## Say the thing. It types the thing.

1. **Tap.** One earbud, once (on a Mac, switch that on first). Or double-tap Super on Linux,
   Command on a Mac; on GNOME and KDE Plasma press a key you pick.
2. **Yap.** A yap is one go of talking. Go in circles.
3. **Tap again**, or go quiet for three seconds, and it types the lot. Once. Wherever the cursor was when
   you began.

**Languages.** Whisper, the speech model it starts with, knows about a hundred and works out by itself which
one you speak. English and German have been measured; with a strong accent it sometimes picks the wrong one.

<details>
<summary>The small print: pauses, other windows, the clipboard, the log</summary>

- **Pauses.** Take your time with the first word: until you have said one, it waits ten seconds. A yap you
  forgot ends after an hour, and if you set "Stop after quiet" to Off, after ten minutes without a word.
- **Other windows.** Switch away, and the words wait ten seconds for you to come back; then they are on the
  clipboard, until your next yap takes their place.
- **The clipboard.** Your words are pasted through it and stay there, in place of what was on it.
- **The log** holds times and how loud you spoke, as a number; never sound or words.
- **Your music.** While the earbud tap is on, that tap is Tap to Yap's, not your music's.
- **New versions.** To hear of one, watch the repository's releases on GitHub.

</details>

## On a Mac

Apple silicon, macOS 14 or later (tried on macOS 27 only), built from this repository with
[Nix](https://nixos.org/download/); no Xcode, no Apple account. Have 8 GB free.

<details>
<summary>Install it, in three steps</summary>

1. **Turn off Apple's own two taps of Command**, or Dictation or Siri starts too. In System
   Settings, set the Dictation shortcut (under Keyboard) and Siri's keyboard shortcut (under Siri,
   or Apple Intelligence & Siri) to anything but pressing Command twice. The app tells you, once,
   when it finds either still there.
2. **Get Nix.** Its installer asks a few questions and your Mac's password:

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
   nix develop -c task app-install
   ```

   `task mac-cert` is needed once: it makes a certificate of your own, so macOS remembers what you
   allow. `task app-install` builds and signs the app, puts it into the `Applications` folder in your
   home folder with its speech models inside, links its command, `taptoyap`, into `~/.local/bin`, and
   opens it. If your shell does not look there, it prints the one line that changes that.

   The certificate is self-signed, signs code on this Mac only and lives in your login keychain.
   The first `nix develop` line fetches the toolchain and two speech models (Whisper, 620 MB, and Cohere,
   530 MB), which takes a while; then `mac-cert` asks for your Mac's password. The app itself downloads
   nothing. When macOS asks whether `codesign` may use the key, type your password
   and choose Allow; it asks again at the next build. Always Allow ends the asking, but then any
   program you run could sign itself as Tap to Yap and use the microphone and the typing you
   allowed it.

   At the first start macOS asks for the microphone, then for Accessibility: open System Settings from that
   window and switch Tap to Yap on. Why, stands below. Then a welcome offers the earbud tap.

Double-tap Command to start a yap, tap it once to end it. The lemon in the menu bar is the app: its menu opens
the settings, turns it off and quits it.

The app is `~/Applications/Tap to Yap.app` and needs nothing else: you can delete the clone, and
`nix-collect-garbage` then frees the toolchain and the build's copy of the models. For another folder, give
its full path, and give it at every update too, or a second app comes into `~/Applications`:
`nix develop -c task app-install TO=/Applications`. To start it, double-click it. It does not start
at login; add it under System Settings, General, Login Items. `taptoyap status`
and `taptoyap reload` answer in any folder while it runs; without the link, the command is
`~/Applications/"Tap to Yap.app"/Contents/MacOS/taptoyap`.

</details>

<details>
<summary>The earbud tap</summary>

**The earbud tap is off until you turn it on**, in the welcome at the first start or in the settings, because macOS does not say whether a
"play" came from an earbud or from the keyboard's play key. Turned on, a tap always yaps while your
sound goes to a Bluetooth earbud, whatever plays, and so does the play key: pause your music with its own
button, or turn the earbud tap off. A wired headset's button never yaps. With it on, a yap records with the Mac's own microphone
unless you pick one in the settings: while an earbud's microphone is open, macOS takes its tap for a
call's mute and shows "Microphone Off".
While the tap can start nothing, because another app has the earbud's microphone (a call) or your sound is not on
the earbud that is connected, the lemon in the menu bar sleeps. Its menu says why, and that two taps on Command
still start a yap, if that is switched on. Tested with AirPods Pro; other
Bluetooth earbuds whose tap sends play or pause should work.

With the earbud tap off, a tap still ends a yap that records with the earbud's own microphone, if that tap
mutes you in a call (some AirPods and Beats have one).

</details>

<details>
<summary>What macOS asks for, and what the app can see</summary>

**What macOS asks for, and why.** Until both are allowed, the menu bar's lemon shows an exclamation mark and its
menu opens the right page.

- **Microphone**, to hear you. The orange dot in the menu bar shows when it is open.
- **Accessibility** (newer macOS names it otherwise), to press Command+V in the app you were in and
  to see the modifier keys.

**What it can and cannot see.** Modifier keys going down and up (Command, Shift, Option, Control,
Fn, Caps Lock), no other key. Each time one moves it also reads how many key presses and clicks
macOS has counted, never which, so it knows Command+C or a Command+click from a tap of Command and
still cannot know what you type. It reads that number again when it types: if nothing was pressed or clicked since your
last yap in that app, the next one begins with a space. It sees which app is in
front, to paste there, and where the pointer is, for the pop-up's lemon to look at. With the earbud tap on and
the lemon in the menu bar, it asks macOS each second which programs are recording and from which device, to tell you
when a call has your earbud. At the start it reads the shortcuts of Dictation and Siri. It writes the
clipboard and never reads it. What it pastes is marked so clipboard histories skip it; words it could
not paste are not, so a history may keep them. On GNOME this needs wl-clipboard 2.3.0 or newer; with an older
one, as on Ubuntu 26.04, a history may keep them. On a Mac the words are for that Mac alone: Handoff
does not offer them to your other devices.

</details>

<details>
<summary>Update it, or remove it</summary>

**To update**, run `git pull && nix develop -c task app-install` in the clone, or in a new one. macOS keeps what you allowed,
because the new build is signed with the same certificate; without one it asks again every time. If you built
0.2.0, point Login Items and the Dock to the new app: they still start the old one in the clone.

**Remove it.** Quit it from the menu bar. These lines remove, in this order, its permissions, the
certificate with your trust in it, the app with its models (if you chose another folder, its path goes there), its command and its log, and your
settings and words:

```sh
tccutil reset All studio.smitner.taptoyap
security delete-identity -t -c "Tap to Yap Local Signing"
rm -rf ~/Applications/"Tap to Yap.app"
case "$(readlink ~/.local/bin/taptoyap)" in *"/Tap to Yap.app/"*) rm ~/.local/bin/taptoyap ;; esac
rm -f ~/Library/Logs/taptoyap.log
rm -rf ~/.config/taptoyap
```

Delete the clone too, if you still have it, and run `nix-collect-garbage` to free the toolchain. If a
line for `~/.local/bin` went into your shell's settings and nothing else needs it, take it out. Nix itself
stays. To remove it too, follow [its own steps](https://nix.dev/manual/nix/latest/installation/uninstall).

</details>

## Install on NixOS

Add the flake, enable both modules, switch. The NixOS module installs the package and one udev
rule that lets your login read your earbud's tap button (and nothing else). The Home Manager module
runs Tap to Yap as a user service and, if Home Manager writes your Hyprland config, adds the double-tap Super bind.
It fetches three speech models (1.9 GB) and compiles the app on your computer.

<details>
<summary>The flake to copy, and what comes after</summary>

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
              # settings.ui.popup = "minimal"; # any key of the config file; only what you set is written, once
            };
          };
        }
      ];
    };
  };
}
```

If Home Manager writes your Hyprland config (`wayland.windowManager.hyprland.enable`), it also needs
`configType = "lua"` there. In every other case, a hand-written Hyprland config included, give it a key, as step 5 of "Install on other distros" says; what GNOME and KDE Plasma then ask stands in step 6 there. Check it with `taptoyap status`. The tray icon (your bar
needs a tray, such as Waybar's) turns it off and on, opens the settings and quits. Only the
earbud's own tap starts a yap, not the keyboard's media keys. To update, run `nix flake update taptoyap` and switch. To remove it, take those lines out,
switch, and delete `~/.config/taptoyap`.

</details>

## Install on other Linux distros

<details>
<summary>Install on other distros</summary>

Seven steps, with blocks to copy into a terminal (in fish, type `bash` first), for a desktop on Wayland, an x86_64
processor with AVX2 (most since 2013) and glibc 2.39 or newer: Arch, or Ubuntu 24.04, Debian 13, Fedora 40, or later.
This asks your computer: it should say `wayland`, a number over 0, and 2.39 or more.

```sh
echo $XDG_SESSION_TYPE; grep -c avx2 /proc/cpuinfo; ldd --version | head -n 1
```

On X11, which Linux Mint starts with, it says that it needs Wayland and ends. For another processor or an older glibc,
build it ("Build it yourself" in the README); that is not tried.

Tried in December 2026, with a recording played into a virtual microphone: on Ubuntu 26.04 as it comes, with GNOME, and
with Sway on Ubuntu 26.04 and 24.04, Debian 13, Fedora 45 and Arch. niri takes the words the same way as Sway, and so does
Hyprland with a `hyprland.conf`; with a `hyprland.lua` it presses the paste key itself.

**1. Get it.** From [Releases](https://github.com/Smitner-Studio/taptoyap/releases) download the newest
`taptoyap-…-x86_64-linux.tar.gz` and the `.sha256` beside it. This checks them, asks your password to put `taptoyap` into
`/usr/local/bin`, where every program finds it, and Tap to Yap among your programs, and deletes the download:

```sh
cd ~/Downloads 2> /dev/null || cd "$(xdg-user-dir DOWNLOAD)" && sha256sum -c taptoyap-*-linux.tar.gz.sha256 && tar xzf taptoyap-*-linux.tar.gz &&
sudo install taptoyap-*-linux/taptoyap /usr/local/bin/ && sudo cp -r taptoyap-*-linux/share /usr/local/ && rm -r taptoyap-*-linux*
```

If it says "No such file", your browser put them into another folder: write that one in place of `~/Downloads`.

**2. Packages.** Your desktop has most of these already. On Ubuntu or Debian:

```sh
sudo apt install libvulkan1 mesa-vulkan-drivers libxkbcommon0 libfontconfig1 wl-clipboard pipewire-bin curl
```

On Fedora:

```sh
sudo dnf install vulkan-loader mesa-vulkan-drivers libxkbcommon fontconfig wl-clipboard pipewire-utils curl
```

On Arch, with the Vulkan driver of your graphics card behind it if you have none yet: `vulkan-radeon`, `vulkan-intel` or
`nvidia-utils`; without a card, `vulkan-swrast`.

```sh
sudo pacman -S --needed vulkan-icd-loader libxkbcommon fontconfig wl-clipboard pipewire pipewire-audio curl
```

**3. The model.** The app never downloads one. Fetch Whisper large-v3-turbo (620 MB), check it and
name it in the config file. Each line runs only if the one before went well, and typing it again does no harm:

```sh
mkdir -p ~/.local/share/taptoyap ~/.config/taptoyap && cd ~/.local/share/taptoyap &&
curl -Lo whisper.part https://huggingface.co/handy-computer/whisper-large-v3-turbo-gguf/resolve/18ada752005f5fddef499256f9a458d0b37a203a/whisper-large-v3-turbo-Q5_K_M.gguf &&
echo "06fc9923c09fb3ae878ea12c34d1be3ed18fad039ab14b4b045c7b6c40af56b2  whisper.part" | sha256sum -c && mv whisper.part whisper-large-v3-turbo-Q5_K_M.gguf &&
{ grep -qsE '^(\[engine\]|engine\.)' ~/.config/taptoyap/config.toml || printf '\n[engine]\nmodel = "%s"\n' "$PWD/whisper-large-v3-turbo-Q5_K_M.gguf" >> ~/.config/taptoyap/config.toml; }
```

If your config already has an `[engine]` block or an `engine.` line, name the file there yourself. Whisper is made for a
graphics card. Without one it reads on the processor, and you wait about as long as you spoke, on an older laptop longer:
then take Parakeet as well, under "Another model instead of Whisper" in the README.

**4. The earbud.** Without a Bluetooth earbud, leave this out. One udev rule lets your login read the earbud's tap
button and nothing else. Put it in place, then reconnect the earbud:

```sh
echo 'SUBSYSTEM=="input", KERNEL=="event*", DEVPATH=="/devices/virtual/input/*", ATTRS{id/bustype}=="0005", ATTRS{name}=="* (AVRCP)", TAG+="uaccess"' | sudo tee /etc/udev/rules.d/70-taptoyap-avrcp.rules
sudo udevadm control --reload
```

**5. The key.** Give the command `taptoyap toggle` a key: one press starts a yap, the next ends it. Super+Y (Super is the
Windows key) is free on these desktops as they come.

- **GNOME**: copy this, which adds Super+Y to your own keyboard shortcuts and changes nothing else. Or by hand: in
  Settings, under Keyboard, open View and Customize Shortcuts, then Custom Shortcuts, and add one, with any name.

  ```sh
  k=org.gnome.settings-daemon.plugins.media-keys p=/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/taptoyap/
  gsettings set $k.custom-keybinding:$p name 'Tap to Yap'
  gsettings set $k.custom-keybinding:$p command 'taptoyap toggle'
  gsettings set $k.custom-keybinding:$p binding '<Super>y'
  gsettings set $k custom-keybindings "$(gsettings get $k custom-keybindings | sed "\|'$p'|b; s|^@as \[\]|['$p']|; t; s|]\$|, '$p']|")"
  ```

- **KDE Plasma**: in System Settings, under Keyboard, Shortcuts, choose Add New, then Command or Script, type
  `taptoyap toggle` and press Add. Then click on it in the list, press Add under Custom shortcuts, press the keys, and Apply.
- **Hyprland, Sway, niri**: a line in its config, and one more for step 7:

  | | the key | start at login |
  |---|---|---|
  | Sway | `bindsym Mod4+y exec taptoyap toggle` | `exec taptoyap open` |
  | `hyprland.conf` | `bind = SUPER, Y, exec, taptoyap toggle` | `exec-once = taptoyap open` |
  | `hyprland.lua` | `hl.bind("SUPER + Y", hl.dsp.exec_cmd("taptoyap toggle"))` | `hl.on("hyprland.start", function () hl.exec_cmd("taptoyap open") end)` |
  | niri, the key among its `binds` | `Super+Y { spawn "taptoyap" "toggle"; }` | `spawn-at-startup "taptoyap" "open"` |

  For the double tap on Super, bind its press to `taptoyap tap down` and its release to `taptoyap tap up`. GNOME and KDE
  Plasma keep Super for themselves, and niri cannot bind a release yet.

**6. Start it.**

```sh
taptoyap open
```

GNOME and KDE Plasma now ask, once, whether it may press keys. GNOME's window is called Remote Desktop and does not name the
app: switch on Allow Remote Interaction, leave Remember This Selection ticked, and press Share. KDE's is about Remote Control:
leave its box ticked and press Allow, which older versions call Approve or Share. If you say no, nothing is typed: each yap's words wait on the clipboard, a message says
so, and the next start asks again.

Now click into a text field in your browser or editor, press your key or tap the earbud, talk, and press again: your
words are typed there. A terminal on GNOME first needs its paste key named: see "On GNOME and KDE Plasma" in the README.

**7. Start it at login.** On GNOME and KDE Plasma this file does it:

```sh
mkdir -p ~/.config/autostart && printf '[Desktop Entry]\nType=Application\nName=Tap to Yap\nExec=/usr/local/bin/taptoyap run\n' > ~/.config/autostart/taptoyap.desktop
```

On Hyprland, Sway and niri it is the table's last column in step 5.

**While it runs**, `taptoyap open`, or Tap to Yap among your programs, opens the settings. A click on the lemon in the tray
switches it off, and another on again, as `taptoyap off` and `taptoyap on` do. The lemon's menu or `pkill -x taptoyap` quits it.

**When a yap is not typed**, its words are on the clipboard until your next yap takes their place, unless a message says
otherwise. The message says why, if the app can tell; the log says it exactly: `journalctl --user -b | grep taptoyap:`. Or
run `taptoyap run` in a terminal: it takes the running one's place and has its log there.

**To update**, delete older downloads of it, the unpacked folder too, do step 1 again, and restart it:
`pkill -x taptoyap; sleep 2; taptoyap open`.
An older page let you choose its place: if `command -v taptoyap` names another than `/usr/local/bin/taptoyap`, delete that one first.

**To remove it**, take out its key where you set it. On GNOME this takes out the one that step 5 copied in:

```sh
k=org.gnome.settings-daemon.plugins.media-keys p=/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/taptoyap/
gsettings set $k custom-keybindings "$(gsettings get $k custom-keybindings | sed "s|'$p', ||; s|, '$p'||; s|\['$p'\]|[]|")"
gsettings reset-recursively $k.custom-keybinding:$p
```

Then quit it, take back its permission to press keys, and delete all it has, your own words list too:

```sh
pkill -x taptoyap
[ ! -f ~/.local/state/taptoyap/portal-token ] || gdbus call --session --dest org.freedesktop.impl.portal.PermissionStore --object-path /org/freedesktop/impl/portal/PermissionStore --method org.freedesktop.impl.portal.PermissionStore.Delete remote-desktop "$(cat ~/.local/state/taptoyap/portal-token)"
rm -rf ~/.config/autostart/taptoyap.desktop ~/.config/taptoyap ~/.local/share/taptoyap ~/.local/state/taptoyap
sudo rm -f /usr/local/bin/taptoyap /etc/udev/rules.d/70-taptoyap-avrcp.rules /usr/local/share/applications/taptoyap.desktop \
  /usr/local/share/icons/hicolor/512x512/apps/taptoyap.png /usr/local/share/icons/hicolor/scalable/apps/taptoyap.svg
```

The packages stay, for other programs may use them; on a clean Ubuntu 26.04 only `wl-clipboard` and `curl` were new.

</details>

<details>
<summary>On GNOME and KDE Plasma</summary>

KDE Plasma was tried with 6.8's window manager alone, without a screen and with test words, not yet at a real desk.

**On GNOME**

- The pop-up is an ordinary window in the middle of the screen, and it has the keyboard while you
  talk. It closes before the words are typed.
- GNOME does not tell an app which window has focus, nor whether it took the words. They go to the one that has it when
  the yap ends, even if you began in another, and a notification comes only when the app could not paste at all.
- Nor does it say that a window is a terminal, which pastes with Ctrl+Shift+V. If you talk to one, name that key. The app
  then presses it in every window: a browser takes it too, GNOME's own text fields do not.

  ```sh
  c=~/.config/taptoyap/config.toml
  grep -qs '^\[typing\]' "$c" || printf '\n[typing]\n' >> "$c"
  sed -i '/^paste_key/d; s/^\[typing\]/&\npaste_key = "ctrl-shift-v"/' "$c"; taptoyap reload
  ```

- The lemon is in the top bar on Ubuntu. A GNOME without a tray extension shows none.

**On KDE Plasma** the words wait for the window you began in, as on Hyprland. KDE shows a
notification, Remote Control Started, at the first yap after each later start.

</details>

<details>
<summary>Another model instead of Whisper</summary>

**Parakeet** (740 MB) reads on the processor (on one we tried, ten seconds of speech in half a second, where Whisper took nine), so
it is the one for a computer without a graphics card. It knows 25 European languages and does not use your words list:

```sh
n=parakeet s=5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7
u=parakeet-tdt-0.6b-v3-gguf/resolve/d8d8c32cb2017c57e5307767343e97870f8a7f53/parakeet-tdt-0.6b-v3-Q8_0.gguf
```

Or **Cohere** (530 MB). It is told your words list only while "Write names right" (below) is on. It does not work out what
you speak: it takes all of it for English, or for German if you pick that as the spoken language in the settings
(`language = "german"` under `[engine]`). Only Cohere can also leave out your ums: turn on "Leave out ums" in the settings
(`leave_out_ums = true` under `[engine]`). Most words said twice by accident and many a "you know" go too, and now and then
a word you meant: about one in a thousand when we counted. A phrase said twice stays in English and goes in German.

```sh
n=cohere s=2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89
u=cohere-transcribe-2.0-nano-gguf/resolve/e964315c3683c5c767418452ccce0819f455ac11/cohere-transcribe-2.0-nano-Q8_0.gguf
```

After those two lines and step 3 of "Install on other distros", this fetches it, checks it and puts it in Whisper's place, in the
same way. If your config has a `name` for the engine already, it stops and says so:

```sh
cd ~/.local/share/taptoyap &&
{ ! grep -qE '^(engine\.)?name *=' ~/.config/taptoyap/config.toml || { echo "Stopped: config.toml names an engine already. Change its name and model there."; false; }; } &&
curl -Lo $n.part https://huggingface.co/handy-computer/$u && echo "$s  $n.part" | sha256sum -c && mv $n.part ${u##*/} &&
sed -i "s|^model = .*/whisper-large-v3-turbo-Q5_K_M.gguf\"|name = \"$n\"\nmodel = \"$PWD/${u##*/}\"|" ~/.config/taptoyap/config.toml
```

If the app runs, `taptoyap reload` then answers `ok` with `engine=` and its name, or `err` and why. If it names another engine,
write that `name` and the file's path as `model` under `[engine]` in `config.toml` yourself. To go back, take the
`name` line out of the file and name Whisper's file under `model` again. Version 0.2.0 does not start with
that `name` line.

</details>

<details>
<summary>Build it yourself</summary>

This takes the place of step 1 of "Install on other distros". It needs `git` and several GB of free memory. On Ubuntu:

```sh
sudo apt install build-essential cmake pkg-config glslc spirv-headers libvulkan-dev libxkbcommon-dev libfontconfig-dev curl patch
```

On Fedora:

```sh
sudo dnf install gcc gcc-c++ make cmake pkgconf-pkg-config glslc spirv-headers-devel vulkan-loader-devel libxkbcommon-devel fontconfig-devel curl patch
```

Then get the source and build in its folder. rustup reads the pinned toolchain from `rust-toolchain.toml` there, and `fetch.sh` gets
the speech library and puts our changes to it in, so run it again after every `git pull`:

```sh
git clone https://github.com/Smitner-Studio/taptoyap && cd taptoyap
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain none
. ~/.cargo/env
ears/transcribe-cpp/fetch.sh
cargo build --release --locked
sudo install target/release/taptoyap /usr/local/bin/ && sudo cp -r share/applications share/icons /usr/local/share/
```

</details>

Your desktop or distro not on the list, or not working yet? Make it work and send the fix as a pull
request, or open an issue saying what works and what doesn't on yours, and what `taptoyap --version` prints. An agent
that mended it for you asks you before it sends anything.

## Tell your agent

Paste this to an agent and it installs Tap to Yap and fills in your words. It stops where only you
can go on. `taptoyap words` prints it too.

```text
Install Tap to Yap by the README at https://github.com/Smitner-Studio/taptoyap, then teach it my
words. Do it alone. Only here stop, tell me what I will see and do, and wait:

- A password: Nix's installer, sudo, `task mac-cert`, codesign (I pick Allow). I type it, never you.
- The system asks whether it may hear me or type.
- Before anything is sent or published, such as an issue or a pull request.
- On a Mac: Apple's command line tools want installing. If Dictation or Siri answers two taps of
  Command, I change it. The welcome offers the earbud tap: I may click to turn it on.

For my words, follow "Teach it your words" in what `taptoyap words` prints.

Then check: from my home folder, `taptoyap status` answers `ok` and `taptoyap reload` says
`skipped=0` (on a Mac perhaps `~/.local/bin/taptoyap`). Then tell me how I start my first yap:
one tap on an earbud if that is on, else the keys. Ask me for one into a text window: you are
done when I say that its words stand there.
```

## Teach it your words

`taptoyap words` prints this, with the file's path, its word count and whether the tidy-up and "Write names right" are on.

The words are in `~/.config/taptoyap/words.jsonl` (under `$XDG_CONFIG_HOME` when that is set). The
app only reads it, at start and on `taptoyap reload`; no file is no words. One JSON object per line,
blank lines ignored, any other field an error:

| field  | required | meaning |
|--------|----------|---------|
| `term` | yes      | the word exactly as it should be written |
| `said` | no       | how the speech model misspells it (`"smit ner"` for Smitner), or is likely to. While "Write names right" is on, the app writes the `term` wherever that stands, so never put a word or phrase here that you also use in its ordinary sense: it is changed every time |
| `note` | no       | for whoever keeps the file; never sent anywhere |

```jsonl
{"term": "Smitner"}
{"term": "NixOS", "said": ["nix oh ess", "nicks os"], "note": "the operating system"}
{"term": "Tap to Yap"}
```

**Which words.** Names of people, projects, products and places, jargon, and acronyms said aloud. An
agent takes them from what it can see on this machine: recent prompts and notes, project and repository
names, the tools in use, and what you tell it came out wrong. It asks for words only if it can see nothing
at all. First come the ones that came out wrong (proven), then the rest by how often they are said. Leave
out ordinary words, whole sentences and anything private (passwords, addresses, health). Keep the lines
already in the file: add, never rewrite. At the end the agent shows what it added as a short list, each
marked proven or guessed.

**What `said` does.** Nothing is replaced until you turn on "Write names right" in the settings, or write
`fix_names = true` under `[typing]` in `config.toml` and run `taptoyap reload`. An agent that fills in `said`
shows you the list and asks, unless you let it keep the list (below): you decide about the switch and about what is
taken out. Before you turn it on, look through every `said` for ordinary words, which do not belong there. Then, on this computer and
whichever model you use, every whole word under `said` is replaced by its `term`, in the typed text and in the
pop-up: in any capitals, also when it is two words or more, and "smit ner's" becomes "Smitner's". The list
replaces nothing else, and nothing within an address such as www.example.com; Cohere can go further by itself, see
`term` below. A form stands for the whole `term`: for "Smitner Studio" write
"smit ner studio" and not "smit ner", or "smit ner studio" becomes "Smitner Studio studio". If a wrong
spelling is also a real word in some phrase, add that phrase, exactly as it is written there, as a `term` of its
own and it stays as it is. An older version that has no such switch does not start with a `fix_names` line in the file, not even `false`:
before you go back, turn the switch off in the settings, which takes the line out, or take it out yourself.

**What `term` does.** It tells the models what to expect. The speech model (Whisper or a
server; Parakeet takes none) is told the first 60 `term`s; past 60, a word reaches only the
tidy-up, when it is on. Whisper reads at most about 220 tokens of them, and sixty long names can
pass that: then the last of the 60 go first, so put the words that matter most at the top.
Cohere is told the first 500, and only while "Write names right" is on. It can then write a listed name for a word much
like it, also one that you never wrote under `said`: "Karen signs" can come out as "Karin signs". If you know both, list
both, for a single word that already has a listed name's letters stays as Cohere wrote it. So a listed "Mesh" does not turn an
ordinary "mesh" into a name. The longer the list, the longer Cohere reads: on a computer without a graphics card an eighth
longer with 62 names, a third longer with 500.

**Let your agent keep the list.** Names go on coming out wrong for a while, and an agent you work with can look after that:

1. It asks once: "May I keep your words list, switch on Write names right, and tell you each time what I added?" Without
   a yes it shows you the list and asks each time.
2. It hears of a mistake from you alone: you say what came out wrong, or spell the name. It never looks into your yaps,
   the clipboard or a recording.
3. It copies `words.jsonl`, if you have one yet, to `words.jsonl.before`. Then the name gets its line; if it has one,
   `said` grows and nothing is taken out.
4. Under `said` goes what was really typed. But never an everyday word, nor a phrase made of everyday words alone: then
   the name gets its line without it, stays wrong where it sounds just like that word, and your agent says so.
5. Beside it go the name itself, which mends its capitals, and up to twenty guesses of one word each: the same sounds in
   plainer letters ("quilvex" for Quillvex), one short vowel or the ending changed ("dravaki" for Drovaki), one consonant
   changed or dropped ("plintbase" for Plinthbase). No guess may be an everyday word or another person's name: "karen" under
   Karin ends every Karen. And for a colleague called Will the name itself stays out as well, or every "will" becomes "Will".
6. `taptoyap reload` must answer `names=on` and `skipped=0`. Then it tells you in one line what it added, how many of them
   are guesses, and the way back: copy `words.jsonl.before` over `words.jsonl`, or delete that file if it is new, and reload.

Check the file with `taptoyap reload`: its answer holds `words=<n> skipped=<m>`, then `names=on` while names are
written right, and, when a line was skipped, ends with `first_skip=line N: why`. A bad line is skipped and the
rest still load. While names are written right, a form under `said` that is another line's `term`, or that an
earlier line has for another `term`, is left out, counted and named the same way, and its line stays. So is a
`term` over 100 letters or with a zero byte: no speech model is told it. Mend it until the answer says `skipped=0`.

## Settings, your own server, and building

Every setting is in `~/.config/taptoyap/config.toml`; a missing file is all defaults. The settings
window edits it at once and keeps no comments; after a hand edit, run `taptoyap reload`. On a Mac and on
NixOS you can pick Cohere there. The app keeps it, German as the spoken language and "Leave out ums" in comments at the top of the file,
because an older version does not start with a setting it does not know; so none of them keeps you from going back to one.
"Write names right" does: 0.3.4 and older do not start with its line, `fix_names`, so turn the switch off first. So do
`engine.name = "cohere"`, `engine.language` and `engine.leave_out_ums` written by hand, until you take the line out.

Some settings stand in the file alone:

| key | what it does |
|---|---|
| `typing.terminals` | terminals that Tap to Yap does not know, by window class, as `["my.own.terminal"]`: they get Ctrl+Shift+V. `hyprctl activewindow` or `swaymsg -t get_tree` says the class |
| `typing.paste_key` | `"ctrl-v"` or `"ctrl-shift-v"` for every window; `"auto"` picks it by the window |
| `typing.only_start_window` | `false` types into the window that has the focus when a yap ends, not the one it began in |
| `ui.tray` | `false` takes the lemon out of the tray |
| `engine.model`, `engine.model_sha256` | a model file of your own and its checksum |
| `endpoint.timeout_secs` | how long your server may take, 10 seconds unless you say so |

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

The tidy-up loses no words: if the server fails, or its answer does more than tidy, the words as heard are typed,
the problem sound plays and the log says why. It leaves "at five, no wait, at six" as said; `tidy.prompt` can word the
request otherwise, but an answer that rewrites is still refused.

For the server to hear you too, set `engine.name = "endpoint"` and `engine.model` to its speech
model (unset, `endpoint.model` is sent). The whole yap goes in one `POST {url}/audio/transcriptions`
when it ends, so the pop-up shows no words while you speak; it says where your voice goes instead. If the
server does not answer, that yap is lost: nothing is typed, and the pop-up says so.

</details>

<details>
<summary>Words from a recording</summary>

`taptoyap read` takes a recording on stdin and prints its words, read by the speech engine in your
settings. The app need not run, and the microphone stays shut. It wants a WAV of 16 kHz with one
channel, which ffmpeg makes from nearly anything:

```sh
ffmpeg -i talk.mp3 -ar 16000 -ac 1 -f wav - | taptoyap read
```

On a Mac give the app's own path, since the linked command does not find the models inside the app:

```sh
ffmpeg -i talk.mp3 -ar 16000 -ac 1 -f wav - | ~/Applications/"Tap to Yap.app"/Contents/MacOS/taptoyap read
```

A recording in which nobody speaks prints nothing. "Write names right" works here too while it is on; the tidy-up does not see the words.

</details>

<details>
<summary>Models and credits</summary>

The models are GGUF files converted for [transcribe.cpp](https://github.com/handy-computer/transcribe.cpp),
which runs them, and pinned by Nix. The app checks a model file's checksum before it loads it and
refuses any other file. On Linux you can still use a model of your own: name it in `engine.model` and
its sha256 in `engine.model_sha256`. A model file can harm the program that loads it, so use one you
trust.

- **Whisper large-v3-turbo** (the default), by OpenAI, MIT licence, Copyright (c) 2022 OpenAI.
  Converted and quantised (Q5_K_M) by handy-computer; the weights were not retrained.
  Source: https://huggingface.co/openai/whisper-large-v3-turbo
- **Cohere Transcribe 2.0 Nano** (`engine.name = "cohere"`), by Cohere Labs,
  [Apache 2.0](https://www.apache.org/licenses/LICENSE-2.0). Converted and quantised (Q8_0) by
  handy-computer; the weights were not retrained.
  Source: https://huggingface.co/CohereLabs/cohere-transcribe-2.0-nano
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

Apache 2 licence, free to use, copy, change and share.
Copyright 2026 Smitner Studio. The models keep their own licences. [Changelog](CHANGELOG.md)

Apache, like the helicopter. No helicopter is included.
