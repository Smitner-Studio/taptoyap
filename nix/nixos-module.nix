self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.taptoyap;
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
  };

  config = lib.mkIf cfg.enable {
    environment.systemPackages = [ cfg.package ];

    # BlueZ turns an earbud's AVRCP key presses into a uinput device named "<earbud> (AVRCP)" on
    # the Bluetooth bus (bustype 0005), a 0660 root:input node. uaccess gives the active seat's
    # user an ACL on that one node, which the app needs to read and grab it. It matches an input
    # event node that uinput created (a /devices/virtual/input path, so a real Bluetooth keyboard
    # that happens to carry the name does not match), on bus 0005, named "... (AVRCP)": no
    # keyboard, mouse or other input device, and no group change.
    services.udev.packages = [
      (pkgs.writeTextDir "lib/udev/rules.d/70-taptoyap-avrcp.rules" ''
        SUBSYSTEM=="input", KERNEL=="event*", DEVPATH=="/devices/virtual/input/*", ATTRS{id/bustype}=="0005", ATTRS{name}=="* (AVRCP)", TAG+="uaccess"
      '')
    ];
  };
}
