self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.taptoyap;
  tomlFormat = pkgs.formats.toml { };
  seedFile = tomlFormat.generate "taptoyap-config.toml" cfg.settings;
  configPath = "${config.xdg.configHome}/taptoyap/config.toml";
  taptoyap = lib.getExe cfg.package;

  # The binds only report Super's press, release and use; the app decides what is a tap.
  tap = "'${taptoyap}' tap";
  target = config.wayland.systemd.target;
in
{
  options.programs.taptoyap = {
    enable = lib.mkEnableOption "Tap to Yap, tap your earbud and yap";
    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "taptoyap.packages.\${system}.default";
      description = "The taptoyap package.";
    };
    settings = lib.mkOption {
      type = tomlFormat.type;
      default = { };
      example = lib.literalExpression ''
        {
          ui.persona = "linda";
          tidy.on = true;
          typing.terminals = [ "my.dropdown.terminal" ];
          endpoint = {
            url = "http://localhost:8000/v1";
            model = "tidy";
          };
        }
      '';
      description = ''
        The first contents of {file}`$XDG_CONFIG_HOME/taptoyap/config.toml`; keys and defaults are
        in the project's `src/config.rs`. Only what you set is written, and only when the file
        does not exist: the app's settings window owns the file after that, so a later change
        here does not reach an existing file.
      '';
    };
    allowNetwork = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Let the service open internet sockets, which an endpoint needs. Off, the service can
        open only local sockets, whatever the config file says; this belongs to the module, not
        to the file the app owns.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion =
          !config.wayland.windowManager.hyprland.enable
          || config.wayland.windowManager.hyprland.configType == "lua";
        message = "programs.taptoyap binds double-tap Super in Hyprland's Lua config: set wayland.windowManager.hyprland.configType = \"lua\". The binds are always installed; the app ignores them while trigger.super_double_tap is false.";
      }
      {
        assertion = cfg.allowNetwork || !((cfg.settings.endpoint or { }) ? url);
        message = "programs.taptoyap.settings.endpoint.url needs programs.taptoyap.allowNetwork = true: without it the service can open no internet socket.";
      }
    ];

    home.packages = [ cfg.package ];

    # Seed once: the file is written only when absent, as a normal writable file, and never again.
    # Between linkGeneration and reloadSystemd: the store link of an earlier module version is gone
    # by then, and the service (re)starts after the file exists, not before.
    home.activation.taptoyapSeed = lib.mkIf (cfg.settings != { }) (
      lib.hm.dag.entryBetween [ "reloadSystemd" ] [ "linkGeneration" ] ''
        if [ ! -e ${lib.escapeShellArg configPath} ]; then
          run install -D -m 644 ${lib.escapeShellArg seedFile} ${lib.escapeShellArg configPath}
        fi
      ''
    );

    systemd.user.services.taptoyap = {
      Unit = {
        Description = "Tap to Yap";
        PartOf = [ target ];
        After = [ target ];
      };
      Service = {
        ExecStart = "${taptoyap} run";
        Restart = "on-failure";
        Environment = [ "XDG_CONFIG_HOME=${config.xdg.configHome}" ];
      }
      // lib.optionalAttrs (!cfg.allowNetwork) {
        RestrictAddressFamilies = "AF_UNIX";
        SystemCallArchitectures = "native";
      };
      Install.WantedBy = [ target ];
    };

    # Super's release bind fires only when no other key went down since it did, so every Super+key
    # bind stays as it was; it also fires after a mouse button or the wheel with Super, so those
    # set a flag that makes the release skip `tap up`. The binds are non-consuming: the key still
    # reaches the focused window. Each client stamps its own start time, so the order its process
    # reaches the app in does not matter.
    wayland.windowManager.hyprland.extraConfig = lib.mkIf config.wayland.windowManager.hyprland.enable ''
      local taptoyapSuperUsed = false
      hl.bind("code:133", function() taptoyapSuperUsed = false; hl.exec_cmd(${builtins.toJSON "${tap} down"}) end, { non_consuming = true, ignore_mods = true, desc = "taptoyap: Super went down" })
      for _, btn in ipairs({ "mouse:272", "mouse:273", "mouse_down", "mouse_up" }) do
          hl.bind("SUPER + " .. btn, function() taptoyapSuperUsed = true end, { non_consuming = true, desc = "taptoyap: Super used with the mouse, not a lone tap" })
      end
      hl.bind("SUPER + code:133", function()
          if taptoyapSuperUsed then taptoyapSuperUsed = false else hl.exec_cmd(${builtins.toJSON "${tap} up"}) end
      end, { release = true, non_consuming = true, desc = "taptoyap: double-tap Super to start, tap to stop" })
      -- Enter ends the yap; the app never presses it. Bare Return and KP_Enter only (no ignore_mods),
      -- so Shift+Enter, a newline in many prompts, does not; the key still reaches the app.
      hl.bind("Return", function() hl.exec_cmd(${builtins.toJSON "${taptoyap} sent"}) end, { non_consuming = true, desc = "taptoyap: Enter ends the yap" })
      hl.bind("KP_Enter", function() hl.exec_cmd(${builtins.toJSON "${taptoyap} sent"}) end, { non_consuming = true, desc = "taptoyap: keypad Enter ends the yap" })
    '';
  };
}
