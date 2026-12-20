<img src="img/under-construction.gif" alt="Under construction: hazard stripes, Glen in a hard hat, a lemon." width="468">

# Tap to Yap

<img src="img/lemon.webp" alt="" width="96" align="right">

**Do you have thoughts? Good. You are our customer.**

Tap an earbud once. Yap. It types, wherever your cursor is, on your own computer. Nothing leaves
it unless you say where.

## Say the thing. It types the thing.

1. **Tap.** One earbud, once. Or double-tap Super (what is Super? It has always been on your keyboard).
2. **Yap.** All of it. Go in circles.
3. **Any app.** Wherever the cursor is. Who cares which.

Tap again, press Enter, or go quiet for three seconds, and it types the lot. Once.

<img src="img/tap.webp" alt="Glen taps the earbud in his ear, once, pleased." width="480">

Linux on Wayland, NixOS for now. Everyone else: later, politely.

## Tell your agent

Paste this to an agent and it installs Tap to Yap and fills in your words, in one go. It is the
one prompt: the website's "Tell your agent" block is this text, and `taptoyap words` prints it.

```text
Install Tap to Yap for me, then teach it my words. Do the whole job without asking me questions.

1. Install. Tap to Yap runs on Linux with Wayland, and for now on NixOS. If this machine is not
   NixOS on Wayland, say so plainly and stop. Otherwise follow "Install on NixOS" in the README at
   https://github.com/Smitner-Studio/taptoyap, switch to the new configuration, and check that
   `taptoyap status` answers.
2. Find my words: names of people, projects, products and places, jargon, and acronyms I say
   aloud. Take them from what you can see: my recent prompts and notes, my project and repository
   names, the tools I use, and any dictation of mine that came out wrong. Ask me only if you can see
   nothing at all.
3. Write them to ~/.config/taptoyap/words.jsonl as the README's "Teach it your words" says. Put the
   ones that came out wrong first (proven), then the rest by how often I say them: the speech model
   reads only the first 60. Leave out ordinary words, whole sentences and anything private
   (passwords, addresses, health). Keep the lines already in the file; add, never rewrite.
4. Run `taptoyap reload` until its answer says skipped=0.
5. Show me what you added as a short list, each marked proven or guessed.
```

## Teach it your words

This is how the words file works, for an agent teaching Tap to Yap someone's words (the steps are
in "Tell your agent" above). It is all here, and `taptoyap words` prints it with the file's
path, the word count, how many words each model reads and whether the tidy-up is on above it.

The words are in one file, `words.jsonl`, beside `config.toml`: `$XDG_CONFIG_HOME/taptoyap/words.jsonl`,
by default `~/.config/taptoyap/words.jsonl`. The app only reads it, at start and on `taptoyap
reload`; a missing file is no words. Nix does not write it. It is JSON Lines: one JSON object per
line, blank lines ignored, any other field an error.

| field  | required | meaning |
|--------|----------|---------|
| `term` | yes      | the word exactly as it should be written |
| `said` | no       | a list of the wrong spellings the speech model writes for it in a transcript, spelled the way the model spells them (`"smit ner"` for Smitner). The tidy-up reads it to put them right; the speech model is never told it, and with the tidy-up off it does nothing, so leave it out unless you saw the mistake |
| `note` | no       | for whoever keeps the file; never sent anywhere |

```jsonl
{"term": "Smitner"}
{"term": "NixOS", "said": ["nix oh ess", "nicks os"], "note": "the operating system"}
{"term": "Tap to Yap"}
```

The words are vocabulary, not a find-and-replace: they tell the models what to expect and never
rewrite the text. The speech model (Whisper, or the server engine; not Parakeet, which takes none)
is told the first 60 `term`s as a prompt, so the ones that go wrong most often go first. Past 60, a
word reaches only the tidy-up, and only when it is on, together with its `said` and the tidy-up's
guard; the settings window shows the count and says when some do not reach the speech model.

Check the file with `taptoyap reload`: its answer ends `words=<n> skipped=<m>` and, when a line was
skipped, `first_skip=line N: why` (the same message goes to stderr as `words file ..., line 7:
unknown field "trem"`). A bad line is skipped and the rest still load.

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

Home Manager needs `configType = "lua"` on Hyprland. On Sway or any other compositor add three
binds: Super's press runs `taptoyap tap down`, its release `taptoyap tap up`, Enter `taptoyap sent`.
A server of your own needs `programs.taptoyap.allowNetwork = true;`.

The earbud has to send play/pause itself; keyboard media keys do nothing. The tray icon switches it
on and off and opens the settings.

<details>
<summary>Config and your own server</summary>

#### The config file and the settings window

Everything lives in one file, `~/.config/taptoyap/config.toml`, and every key has a default, so an
empty or missing file works. The settings window (tray menu, Settings) edits that file and applies
changes without a restart (a new engine or server from your next yap). It writes only the values
that differ from the defaults, and it rewrites the file whole, so comments and key order are not
kept. Nix only seeds the file the first time: after that the window owns it, and `taptoyap reload`
re-reads it if you edit it by hand; an open window shows the edit. A mistyped key is an error, not a silent
no-op.

#### Your own server (optional)

The tidy-up of your words after a yap can go through a server you run: any OpenAI-compatible chat
server on your network or your machine. On NixOS this needs `programs.taptoyap.allowNetwork = true;`
in the Home Manager block, even for a server on this machine: without it the service can open only
local sockets.

```toml
[tidy]
on = true
# prompt = "..."             # your own instruction; unset uses the built-in one

[endpoint]
url = "http://host:8000/v1"   # plain http; put a local proxy in front of a cloud service
model = "your-model"           # the tidy-up's chat model
key_file = "/path/to/key"     # the file holds the key; it is never stored in the config
```

To have the same server hear you too, set `engine.name = "endpoint"`: the whole yap goes in one
`POST {url}/audio/transcriptions` when it ends (the pop-up then shows only the level and time) and
`engine.model` names the speech model. If it is unset the request uses `endpoint.model`, so a server
that routes by model name sets both: the speech request carries `engine.model` (else `endpoint.model`),
the tidy-up always carries `endpoint.model`. With a local engine, `engine.model` is instead the path of
a model file that replaces the packaged one.

The tidy-up never loses words: if the server is down, slow or answers oddly, the untidied yap
is typed and one error shows. The tidy-up runs once, on the whole yap, when you stop. No TLS in this
build (`https://` is refused): put a local proxy in front of a cloud endpoint.

The tidy-up removes fillers and fixes punctuation; it leaves "at five, no wait, at six" as said. A
small model asked to apply it keeps the wrong half, and the guard compares words, not meaning. If your
server's model is big enough to apply a correction reliably, ask for it in `tidy.prompt`.

</details>

<details>
<summary>Models and credits</summary>

Both models are fetched and pinned by Nix as GGUF files converted for
[transcribe.cpp](https://github.com/handy-computer/transcribe.cpp), which runs them.

- **Whisper large-v3-turbo** (the default), by OpenAI, MIT licence, Copyright (c) 2022 OpenAI.
  Converted and quantised (Q5_K_M) by handy-computer; the weights were not retrained.
  Source: https://huggingface.co/openai/whisper-large-v3-turbo
- **Parakeet TDT 0.6B v3** (optional, `engine.name = "parakeet"`), by NVIDIA, licensed under
  [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Converted and quantised (Q8_0) by
  handy-computer; the weights were not retrained, so the changes are the format and the reduced
  precision. Source: https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3

</details>

<details>
<summary>Build</summary>

The flake pins the Rust toolchain from `rust-toolchain.toml` (GPUI needs 1.100 or later).

```sh
nix develop      # the pinned toolchain, go-task and the checks
task build       # cargo build
task test        # cargo test
task lint        # formatting, clippy, the dependency licence check
nix build        # the package
```

`task lint` fails on a dependency whose licence is not permissive (or MPL-2.0); the list is
`deny.toml`.

</details>

Apache 2 licence, free to use, copy, change and share. Not valid inside the helicopter.
Copyright 2026 Smitner Studio. The models keep their own licences. [Changelog](CHANGELOG.md)
