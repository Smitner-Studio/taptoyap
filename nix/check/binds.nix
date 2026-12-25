# The lines that our Home Manager module gives a Hyprland, as a file: hyprland.py starts its desk with them. Home
# Manager is no input of this flake, so the options of its that the module sets are declared here.
{ pkgs, module }:
let
  inherit (pkgs) lib;
  any = lib.mkOption { type = lib.types.raw; };
  list = lib.mkOption { type = lib.types.listOf lib.types.raw; };
  set = lib.mkOption { type = lib.types.attrsOf lib.types.raw; };
  made = lib.evalModules {
    modules = [
      module
      {
        options = {
          assertions = list;
          home.packages = list;
          home.activation = set;
          systemd.user.services = set;
          wayland.systemd.target = any;
          xdg.configHome = any;
          wayland.windowManager.hyprland = {
            enable = any;
            configType = any;
            extraConfig = lib.mkOption { type = lib.types.lines; };
          };
        };
        config = {
          _module.args.pkgs = pkgs;
          programs.taptoyap.enable = true;
          xdg.configHome = "/nowhere";
          wayland.systemd.target = "graphical-session.target";
          wayland.windowManager.hyprland = {
            enable = true;
            configType = "lua";
          };
        };
      }
    ];
  };
in
assert lib.all (a: a.assertion) made.config.assertions;
# The app's path stays in it as text alone: the check puts the app under test there, so none is built for this.
pkgs.writeText "binds.lua" (
  builtins.unsafeDiscardStringContext made.config.wayland.windowManager.hyprland.extraConfig
)
