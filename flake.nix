{
  description = "Abora OS system tools in Rust";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      # x86_64 PCs, and aarch64 for ARM boards and Apple Silicon (through Asahi).
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      # One crate of the workspace as a package. Every package builds from the
      # whole workspace and its one Cargo.lock, so all tools use the same
      # versions of everything.
      tool = pkgs: { pname, crate, description }: pkgs.rustPlatform.buildRustPackage {
        inherit pname;
        version = "5.0.0-alpha";
        src = pkgs.lib.cleanSource ./.;
        cargoLock.lockFile = ./Cargo.lock;
        cargoBuildFlags = [ "-p" crate ];
        cargoTestFlags = [ "-p" crate ];
        meta = {
          inherit description;
          homepage = "https://github.com/AboraOS/abora-tools";
          platforms = systems;
        };
      };
    in
    {
      packages = forAllSystems (pkgs: rec {
        abora-abt = tool pkgs {
          pname = "abora-abt";
          crate = "abt";
          description = "ABT: Abora system changes that roll back when they fail";
        };
        abora-grab = tool pkgs {
          pname = "abora-grab";
          crate = "abora-grab";
          description = "grab: install apps from Nixpkgs or Flathub";
        };
        abora-plan-tool = tool pkgs {
          pname = "abora-plan-tool";
          crate = "abora-plan-tool";
          description = "Shape validation for ANIX Plan JSON";
        };
        abora-update-core = tool pkgs {
          pname = "abora-update-core";
          crate = "update-core";
          description = "The decisions behind abora update: which release, and downgrade protection";
        };
        abora-anix-edit = tool pkgs {
          pname = "abora-anix-edit";
          crate = "anix-edit";
          description = "Safe edits to anix.nix: add and remove packages without touching anything else";
        };
        # Its binary is `anix`, like the Shell anix it is replacing, so it stays
        # out of `default` until it takes over: never two `anix` commands.
        abora-anix = tool pkgs {
          pname = "abora-anix";
          crate = "anix";
          description = "anix for Abora 5: set, enable, disable and package add/remove, other commands handed to the Shell anix";
        };
        default = pkgs.symlinkJoin {
          name = "abora-tools";
          paths = [ abora-abt abora-anix-edit abora-grab abora-plan-tool abora-update-core ];
        };
      });
    };
}
