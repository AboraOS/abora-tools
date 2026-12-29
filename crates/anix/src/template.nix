## ANIX is the simple layer on top of NixOS.
## Change values here, save the file, then run: anix apply
{ pkgs, ... }:
{
  ## Turns ANIX on.
  anix.enable = true;

  ## Your system name on the network.
  ## Command: anix set hostname <name>
  anix.hostname = "${hostname}";

  ## Timezone example: America/New_York
  ## Command: anix set timezone America/New_York
  anix.timezone = "${timezone}";

  ## Keyboard layouts for console and desktop sessions.
  ## Commands: anix set keyboard us ; anix set keyboard.xkb us
  anix.keyboard.console = "${keyboard_console}";
  anix.keyboard.xkb = "${keyboard_xkb}";

  ## Pick one desktop or use "none" for a console-only system.
  ## Command: anix set desktop gnome
  anix.desktop = "${desktop}";

  ## Wallpaper filename (used by Abora OS integrations when available).
  ## Command: anix set wallpaper titlis-alps.jpg
  anix.wallpaper = "${wallpaper}";

  ## Allow unfree apps like Discord and Steam.
  ## Command: anix enable allowUnfree
  anix.allowUnfree = true;

  ## Optional Abora Gaming layer.
  ## Commands: anix enable gaming ; anix enable gaming.steam ; anix enable gaming.big-picture ; anix enable gaming.vulkan
  anix.gaming.enable = false;
  anix.gaming.steam = true;
  anix.gaming.bigPictureShortcut = true;
  anix.gaming.bigPictureAutostart = false;
  anix.gaming.gamescopeSession = true;
  anix.gaming.controllerSupport = true;
  anix.gaming.mangohud = true;
  anix.gaming.gamemode = true;
  anix.gaming.vulkanTools = true;
  anix.gaming.launchers = true;

  ## Modern Nix CLI and flakes.
  ## Command: anix enable experimentalNix
  anix.experimentalNix = true;

  ## Default shell for normal users: "bash", "zsh", or "fish".
  ## Command: anix set shell zsh
  anix.shell = "zsh";

  ## System services.
  ## Commands: anix enable bluetooth ; anix disable openssh
  anix.services.bluetooth = true;
  anix.services.printing = true;
  anix.services.flatpak = true;
  anix.services.audio = true;
  anix.services.openssh = false;

  ## Laptop and power helpers. thermald is Intel's laptop-specific thermal
  ## daemon -- it fails to start on non-mobile hardware, and a failed unit
  ## makes every "anix apply"/nixos-rebuild report an error, so it's off
  ## by default; enable it only if this is a laptop.
  ## Commands: anix enable thermald ; anix enable tlp
  anix.power.thermald = false;
  anix.power.tlp = false;

  ## Extra packages and fonts.
  ## Commands: anix package add vim ; anix package remove vim
  anix.packages = with pkgs; [ ];
  anix.fonts = with pkgs; [ inter nerd-fonts.jetbrains-mono ];

  ## Trusted Nix users and scheduled cleanup.
  ## Commands: anix enable garbageCollect ; anix set gc.days 14d
  anix.trustedUsers = [ "root" "@wheel" ];
  anix.garbageCollect.enable = true;
  anix.garbageCollect.dates = "weekly";
  anix.garbageCollect.options = "--delete-older-than 14d";
}
