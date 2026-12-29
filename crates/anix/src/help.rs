//! `anix help` and `anix learn`: their text, translated line for line from
//! anix.sh's usage() and do_learn() by a script, so nothing was retyped.

use abora_core::ui::{self, BLUE, CYAN, NC, WHITE};

use crate::config::Config;

pub fn help(config: &Config) {
    ui::banner(
        &format!("ANIX v{}", config.version),
        "Nix without the homework.",
    );
    println!("  {WHITE}Usage{NC}\n");
    println!("  {CYAN}anix learn{NC}");
    ui::dim_line("  Show the short beginner command cheat sheet.");
    println!();
    println!("  {CYAN}anix status{NC}");
    ui::dim_line("  Show profile, generation, flake, Git, and snapshot state.");
    println!();
    println!("  {CYAN}anix quickstart{NC}");
    ui::dim_line("  Create the ANIX config and prepare local snapshots.");
    println!();
    println!("  {CYAN}anix docs{NC}");
    ui::dim_line("  Show local docs paths for ANIX, packages, and Abora.");
    println!();
    println!("  {CYAN}anix profiles{NC}");
    ui::dim_line("  List flake profiles under nixosConfigurations.");
    println!();
    println!("  {CYAN}anix generations{NC}");
    ui::dim_line("  Show recent NixOS system generations.");
    println!();
    println!("  {CYAN}anix switch nix <profile>{NC}");
    ui::dim_line("  Safely switch to a named flake config.");
    println!();
    println!("  {CYAN}anix test nix [profile]{NC}");
    ui::dim_line("  Test-activate a profile without making it the boot default.");
    println!();
    println!("  {CYAN}anix boot nix [profile]{NC}");
    ui::dim_line("  Build a profile for the next boot without switching now.");
    println!();
    println!("  {CYAN}anix diff nix [profile]{NC}");
    ui::dim_line("  Dry-build and compare package closure changes.");
    println!();
    println!("  {CYAN}anix rollback nix [profile] [--now]{NC}");
    ui::dim_line("  Roll back to the previous generation or a named profile.");
    println!();
    println!("  {CYAN}anix save{NC}");
    ui::dim_line(&format!(
        "  Save a local Git snapshot of {}.",
        config.dir_text()
    ));
    println!();
    println!("  {CYAN}anix nixos [stable|unstable]{NC}");
    ui::dim_line("  Show or switch which NixOS release the system follows.");
    println!();
    println!("  {CYAN}anix doctor{NC}");
    ui::dim_line("  Check flakes, Git state, generations, and ANIX settings.");
    println!("  {CYAN}anix doctor --fix{NC}");
    ui::dim_line("  Create missing config and snapshot basics where safe.");
    println!();
    println!("  {CYAN}anix init{NC}");
    ui::dim_line(&format!(
        "  Create {} with sensible defaults.",
        config.anix_file_text()
    ));
    println!();
    println!("  {CYAN}anix show{NC}");
    ui::dim_line("  Show the current ANIX settings.");
    println!();
    println!("  {CYAN}anix edit{NC}");
    ui::dim_line("  Open the ANIX config in your editor.");
    println!();
    println!("  {CYAN}anix set hostname <value>{NC}");
    println!("  {CYAN}anix set timezone <value>{NC}");
    println!("  {CYAN}anix set keyboard <value>{NC}");
    println!("  {CYAN}anix set keyboard.xkb <value>{NC}");
    println!("  {CYAN}anix set desktop <value>{NC}");
    println!("  {CYAN}anix set wallpaper <value>{NC}");
    println!("  {CYAN}anix set kernel <default|cachyos>{NC}");
    ui::dim_line("  Update a simple ANIX setting.");
    println!();
    println!("  {CYAN}anix enable <feature>{NC} / {CYAN}anix disable <feature>{NC}");
    ui::dim_line(
        "  Toggle bluetooth, flatpak, audio, openssh, allowUnfree, gc, power, and gaming helpers.",
    );
    ui::dim_line("  Gaming toggles add required parent options automatically.");
    println!();
    println!("  {CYAN}anix package add <pkg>{NC}");
    println!("  {CYAN}anix package remove <pkg>{NC}");
    ui::dim_line("  Add or remove Nix packages from the ANIX system package list.");
    println!();
    println!("  {CYAN}anix service restart <unit>{NC}");
    ui::dim_line("  Control a systemd service through ANIX.");
    println!();
    println!("  {CYAN}anix wallpapers{NC}");
    ui::dim_line("  List the wallpapers you can switch to.");
    println!();
    println!("  {CYAN}anix config set snapshots.push true{NC}");
    ui::dim_line("  Opt in to pushing snapshots after local commits.");
    println!();
    println!("  {CYAN}anix gc old{NC}");
    ui::dim_line("  Remove old generations after confirmation.");
    println!();
    println!("  {CYAN}anix apply{NC}");
    ui::dim_line("  Rebuild the system using the ANIX layer.");
    println!();
    println!("  {CYAN}anix language list{NC} / {CYAN}anix language use <id>{NC}");
    ui::dim_line(
        "  See or choose the default frontend for 'anix run' (anix, or a custom adapter).",
    );
    println!();
    println!("  {CYAN}anix run <file> [--language <id>] [--yes]{NC}");
    ui::dim_line("  Turn a .anix file into a Plan and apply it as one transaction.");
    println!();
    println!("  {CYAN}anix validate-plan <plan.json>{NC}");
    ui::dim_line("  Check a Plan JSON file without touching system state.");
    println!();
    println!("  {CYAN}anix apply-plan <plan.json> [--yes]{NC}");
    ui::dim_line("  Apply a pre-built Plan JSON file as one transaction.");
    println!();
    println!("  {CYAN}anix diff-plan <file>{NC}");
    ui::dim_line("  Show ADD/CHANGE/REMOVE/SAME for a source or Plan JSON file, including implied gaming changes.");
    println!();
    println!("  {CYAN}anix package install|uninstall|search|try <pkg>{NC}");
    ui::dim_line("  Use any nixpkgs package right away, without editing the config or rebuilding.");
    println!();
    if crate::abora_backend_exists() {
        println!("  {WHITE}Abora OS{NC}\n");
        println!("  {CYAN}anix update{NC} | {CYAN}anix channel{NC} | {CYAN}anix fallback{NC} | {CYAN}anix install pre-alpha{NC}");
        ui::dim_line("  Update Abora, pick the update channel, or move to an older release. 'anix rollback' undoes an update.");
        println!("  {CYAN}anix welcome{NC} | {CYAN}anix setup{NC} | {CYAN}anix config{NC} | {CYAN}anix desktop{NC} | {CYAN}anix dotfiles{NC}");
        ui::dim_line("  First steps, the setup wizard, system settings, desktop profiles, and dotfile import.");
        println!("  {CYAN}anix apps{NC} | {CYAN}anix gaming{NC} | {CYAN}anix labs{NC}");
        ui::dim_line(
            "  Flatpak app bundles and custom packages, the gaming layer, and opt-in Labs.",
        );
        println!("  {CYAN}anix doctor{NC} | {CYAN}anix recovery{NC} | {CYAN}anix network{NC} | {CYAN}anix repair{NC} | {CYAN}anix hardware-test{NC}");
        ui::dim_line(
            "  Health checks, recovery menu, network diagnostics, repairs, and hardware readiness.",
        );
        println!("  {CYAN}anix history{NC} | {CYAN}anix undo <id>{NC} | {CYAN}anix undo --keep-edits <id>{NC}");
        ui::dim_line("  Every system change made as a safe transaction, undoing one, or getting back the edits a failed one rolled back.");
        println!("  {CYAN}anix logs{NC} | {CYAN}anix check-full{NC} | {CYAN}anix support-report{NC} | {CYAN}anix bug-report{NC}");
        ui::dim_line(
            "  Installer logs, full diagnostics, a redacted support archive, and bug reports.",
        );
        println!("  {CYAN}anix build --from-source{NC} | {CYAN}anix adopt-nixos{NC} | {CYAN}anix welcome-gui{NC} | {CYAN}anix config-gui{NC}");
        ui::dim_line("  Build Abora from source, add Abora to an existing NixOS install, and the graphical apps.");
        println!();
        ui::dim_line(
            "'abora' is the same command under its old name: 'abora update' = 'anix update'.",
        );
        println!();
    }
}

pub fn learn() {
    ui::banner(
        "ANIX quick start",
        "Small commands for changing Abora without wrestling Nix.",
    );
    ui::card_start("Read First");
    println!(
        "  {BLUE}│{NC}  {CYAN}anix learn                              {NC} show this cheat sheet"
    );
    println!("  {BLUE}│{NC}  {CYAN}anix status                             {NC} show profile, generation, Git, and snapshot state");
    println!("  {BLUE}│{NC}  {CYAN}anix show                               {NC} show the current ANIX settings");
    println!("  {BLUE}│{NC}  {CYAN}anix doctor                             {NC} check the ANIX/Nix config layer");
    ui::card_end();
    println!();
    ui::card_start("Change Settings");
    println!(
        "  {BLUE}│{NC}  {CYAN}anix set hostname my-pc                 {NC} rename the computer"
    );
    println!("  {BLUE}│{NC}  {CYAN}anix set desktop cosmic                 {NC} choose cosmic, gnome, plasma, hyprland, or other");
    println!("  {BLUE}│{NC}  {CYAN}anix set timezone America/New_York      {NC} set timezone");
    println!("  {BLUE}│{NC}  {CYAN}anix set wallpaper titlis-alps.jpg      {NC} set wallpaper");
    println!("  {BLUE}│{NC}  {CYAN}anix enable flatpak                     {NC} enable a feature");
    println!("  {BLUE}│{NC}  {CYAN}anix enable gaming.steam                {NC} enable gaming, Steam, and controller support");
    println!("  {BLUE}│{NC}  {CYAN}anix enable gaming.big-picture          {NC} enable the Steam Big Picture shortcut");
    println!("  {BLUE}│{NC}  {CYAN}anix set kernel cachyos                 {NC} use the Abora Gaming Kernel (experimental)");
    println!("  {BLUE}│{NC}  {CYAN}anix disable openssh                    {NC} disable a feature");
    ui::card_end();
    println!();
    ui::card_start("Packages");
    println!("  {BLUE}│{NC}  {CYAN}anix package add fastfetch              {NC} add a Nix package");
    println!(
        "  {BLUE}│{NC}  {CYAN}anix pkg remove fastfetch               {NC} remove a Nix package"
    );
    println!(
        "  {BLUE}│{NC}  {CYAN}anix package install htop               {NC} install now, no rebuild"
    );
    println!("  {BLUE}│{NC}  {CYAN}anix package try cowsay                 {NC} try one without installing");
    println!("  {BLUE}│{NC}  {CYAN}anix apply                              {NC} rebuild after ANIX changes");
    ui::card_end();
    println!();
    ui::card_start("Try, Apply, Undo");
    println!("  {BLUE}│{NC}  {CYAN}anix diff nix                           {NC} preview package closure changes");
    println!("  {BLUE}│{NC}  {CYAN}anix test nix                           {NC} try a rebuild without making it boot default");
    println!("  {BLUE}│{NC}  {CYAN}anix switch nix abora                   {NC} switch to a named profile");
    println!(
        "  {BLUE}│{NC}  {CYAN}anix rollback nix --now                 {NC} roll back immediately"
    );
    println!("  {BLUE}│{NC}  {CYAN}anix save \"message\"                     {NC} save a local /etc/nixos snapshot");
    ui::card_end();
    println!();
    ui::card_start("ANIX v2 Languages");
    println!("  {BLUE}│{NC}  {CYAN}anix language list                      {NC} show .anix and any custom adapters");
    println!("  {BLUE}│{NC}  {CYAN}anix run workstation.anix               {NC} run a .anix file as one ANIX transaction");
    println!("  {BLUE}│{NC}  {CYAN}anix run workstation.yaml               {NC} the same in YAML (experimental, unstable)");
    println!("  {BLUE}│{NC}  {CYAN}anix diff-plan plan.json                {NC} preview a plan before applying it");
    ui::card_end();
    println!();
    if crate::abora_backend_exists() {
        ui::card_start("Abora OS");
        println!("  {BLUE}│{NC}  {CYAN}anix welcome                            {NC} first steps and quick actions");
        println!("  {BLUE}│{NC}  {CYAN}anix doctor                             {NC} check what is broken");
        println!("  {BLUE}│{NC}  {CYAN}anix network                            {NC} diagnose Wi-Fi, DNS, and update connectivity");
        println!("  {BLUE}│{NC}  {CYAN}sudo anix update                        {NC} update Abora");
        println!("  {BLUE}│{NC}  {CYAN}anix rollback nix --now                 {NC} undo the last update or rebuild");
        println!(
            "  {BLUE}│{NC}  {CYAN}anix apps catalog                       {NC} Flatpak app bundles"
        );
        println!("  {BLUE}│{NC}  {CYAN}anix gaming status                      {NC} Steam, launchers, Wine, and helpers");
        println!("  {BLUE}│{NC}  {CYAN}anix recovery                           {NC} rollback, repair, and support tools");
        println!("  {BLUE}│{NC}  {CYAN}anix support-report                     {NC} make a redacted support archive");
        ui::card_end();
        ui::dim_line("Every 'abora <command>' still works and does the same thing.");
        println!();
    }
}
