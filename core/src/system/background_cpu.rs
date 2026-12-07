//! Discord, le navigateur, Spotify… ouverts à côté du jeu prennent jusqu'à
//! trois à cinq fils du processeur (partage d'écran de Vesktop : 300 à 527 %
//! relevés sur un i5-10400 à 6 cœurs) quand le jeu en occupe déjà sept :
//! le jeu, limité par le processeur, perd des images. Le temps de la partie,
//! le service de la session leur donne moins de poids que le jeu dans le
//! partage du processeur (« cpu.weight » de leurs groupes de systemd, délégués
//! au compte) ; ils tournent toujours, à pleine vitesse quand le processeur a
//! de la place. Remis comme avant à la fin de la partie, ou au démarrage du
//! service s'il s'est arrêté pendant une partie.
//!
//! Seulement entre groupes voisins du jeu (même parent, « app.slice ») :
//! le compositeur et le son, ailleurs, ne sont jamais touchés. Si le partage
//! par groupe n'était pas actif, il l'est le temps de la partie, et le jeu
//! reçoit alors un poids qui lui garde au moins sa part d'avant face aux
//! programmes inconnus (un jeu, c'est huit fils et plus).

use std::fs;
use std::path::{Path, PathBuf};

/// Poids des applications d'à côté pendant la partie (100 par défaut).
pub const BACKGROUND_WEIGHT: u64 = 20;
/// Poids du groupe du jeu pendant la partie.
pub const GAME_WEIGHT: u64 = 1000;

/// Le groupe du jeu : celui du processus lancé par Steam (« SteamLaunch »
/// dans sa ligne de commande).
pub fn game_group(proc_dir: &Path, mount: &Path) -> Option<PathBuf> {
    for entry in fs::read_dir(proc_dir).ok()?.flatten() {
        if !entry.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let launched = fs::read(entry.path().join("cmdline"))
            .is_ok_and(|cmdline| cmdline.split(|&b| b == 0).any(|arg| arg == b"SteamLaunch"));
        if !launched {
            continue;
        }
        let cgroup = fs::read_to_string(entry.path().join("cgroup")).ok()?;
        let path = cgroup.lines().find_map(|line| line.strip_prefix("0::"))?;
        return Some(mount.join(path.trim().trim_start_matches('/')));
    }
    None
}

fn weight(group: &Path) -> Option<u64> {
    fs::read_to_string(group.join("cpu.weight")).ok()?.trim().parse().ok()
}

fn has_cpu(list: &str) -> bool {
    list.split_whitespace().any(|c| c == "cpu")
}

/// Ce qui a été changé, pour le remettre : une ligne « weight <groupe>
/// <avant> » ou « controller <parent> ».
fn load(state: &Path) -> Vec<String> {
    fs::read_to_string(state).unwrap_or_default().lines().map(str::to_string).collect()
}

/// Le jeu passe avant les applications d'à côté (`apps`, celles de
/// background_memory::groups) qui sont ses voisines, sous `root` (le groupe
/// du compte). Rend le nombre d'applications mises en retrait.
pub fn yield_to_game(root: &Path, game: &Path, apps: &[(PathBuf, &'static str)], state: &Path) -> usize {
    let Some(parent) = game.parent().filter(|p| p.starts_with(root)) else { return 0 };
    let siblings: Vec<&PathBuf> =
        apps.iter().map(|(group, _)| group).filter(|g| g.parent() == Some(parent) && *g != game).collect();
    if siblings.is_empty() {
        return 0;
    }
    let mut lines = load(state);
    let recorded = |lines: &[String], group: &Path| {
        let prefix = format!("weight\t{}\t", group.display());
        lines.iter().any(|l| l.starts_with(&prefix))
    };
    if weight(game).is_none() {
        // Partage par groupe pas actif : allumé chez le parent, s'il le
        // reçoit lui-même.
        let controllers = fs::read_to_string(parent.join("cgroup.controllers")).unwrap_or_default();
        let enabled = fs::read_to_string(parent.join("cgroup.subtree_control")).unwrap_or_default();
        if !has_cpu(&controllers) || has_cpu(&enabled) {
            return 0;
        }
        if fs::write(parent.join("cgroup.subtree_control"), "+cpu").is_err() {
            return 0;
        }
        lines.push(format!("controller\t{}", parent.display()));
    }
    let set = |lines: &mut Vec<String>, group: &Path, value: u64| -> bool {
        let before = weight(group).unwrap_or(100);
        if !recorded(lines, group) {
            lines.push(format!("weight\t{}\t{before}", group.display()));
        }
        before == value || fs::write(group.join("cpu.weight"), value.to_string()).is_ok()
    };
    set(&mut lines, game, GAME_WEIGHT);
    let mut count = 0;
    for group in siblings {
        if set(&mut lines, group, BACKGROUND_WEIGHT) {
            count += 1;
        }
    }
    if let Some(dir) = state.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(state, lines.join("\n") + "\n");
    count
}

/// Remet les poids d'avant la partie, puis éteint le partage par groupe s'il
/// avait été allumé pour elle.
pub fn restore(state: &Path) {
    let lines = load(state);
    for line in &lines {
        let fields: Vec<&str> = line.split('\t').collect();
        if let ["weight", group, before] = fields[..] {
            let _ = fs::write(Path::new(group).join("cpu.weight"), before);
        }
    }
    for line in &lines {
        if let Some(parent) = line.strip_prefix("controller\t") {
            let _ = fs::write(Path::new(parent).join("cgroup.subtree_control"), "-cpu");
        }
    }
    let _ = fs::remove_file(state);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(path: &Path, weight: Option<u64>) {
        fs::create_dir_all(path).unwrap();
        if let Some(w) = weight {
            fs::write(path.join("cpu.weight"), format!("{w}\n")).unwrap();
        }
    }

    #[test]
    fn the_game_group_is_the_one_steam_launched() {
        let dir = tempfile::tempdir().unwrap();
        let proc_dir = dir.path().join("proc");
        for (pid, cmdline, cgroup) in [
            ("10", "/usr/bin/vesktop\0", "0::/user.slice/user-1000.slice/user@1000.service/app.slice/vesktop.scope\n"),
            (
                "11",
                "~/.steam/steam/ubuntu12_32/reaper\0SteamLaunch\0AppId=1808500\0",
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-steam@autostart.service\n",
            ),
        ] {
            let p = proc_dir.join(pid);
            fs::create_dir_all(&p).unwrap();
            fs::write(p.join("cmdline"), cmdline).unwrap();
            fs::write(p.join("cgroup"), cgroup).unwrap();
        }
        let mount = Path::new("/sys/fs/cgroup");
        assert_eq!(
            game_group(&proc_dir, mount),
            Some(mount.join("user.slice/user-1000.slice/user@1000.service/app.slice/app-steam@autostart.service"))
        );
    }

    #[test]
    fn apps_next_to_the_game_yield_then_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("user@1000.service");
        let apps_slice = root.join("app.slice");
        let game = apps_slice.join("app-steam@autostart.service");
        let vesktop = apps_slice.join("app-Hyprland-vesktop-3.scope");
        let spotify = apps_slice.join("app-Hyprland-spotify-4.scope");
        // Ailleurs que chez les voisins du jeu : jamais touché.
        let elsewhere = root.join("session.slice/firefox.scope");
        group(&game, Some(100));
        group(&vesktop, Some(100));
        group(&spotify, Some(50));
        group(&elsewhere, Some(100));
        let state = dir.path().join("state/background-cpu.txt");
        let apps = [(vesktop.clone(), "vesktop"), (spotify.clone(), "spotify"), (elsewhere.clone(), "firefox")];
        assert_eq!(yield_to_game(&root, &game, &apps, &state), 2);
        assert_eq!(weight(&game), Some(GAME_WEIGHT));
        assert_eq!(weight(&vesktop), Some(BACKGROUND_WEIGHT));
        assert_eq!(weight(&spotify), Some(BACKGROUND_WEIGHT));
        assert_eq!(weight(&elsewhere), Some(100));
        // Chaque minute : le poids d'avant n'est noté qu'une fois.
        assert_eq!(yield_to_game(&root, &game, &apps, &state), 2);
        restore(&state);
        assert_eq!(weight(&game), Some(100));
        assert_eq!(weight(&vesktop), Some(100));
        assert_eq!(weight(&spotify), Some(50));
        assert!(!state.exists());
        // Hors du groupe du compte, ou sans voisin : rien.
        assert_eq!(yield_to_game(&root, Path::new("/sys/fs/cgroup/system.slice/x.service"), &apps, &state), 0);
        assert_eq!(yield_to_game(&root, &game, &apps[2..], &state), 0);
        assert!(!state.exists());
    }

    #[test]
    fn group_sharing_is_turned_on_for_the_game_only_when_offered() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("user@1000.service");
        let apps_slice = root.join("app.slice");
        let game = apps_slice.join("app-steam@autostart.service");
        let discord = apps_slice.join("app-discord@autostart.service");
        group(&game, None);
        group(&discord, None);
        let state = dir.path().join("background-cpu.txt");
        let apps = [(discord.clone(), "discord")];
        // Le parent ne reçoit pas le partage du processeur : rien.
        fs::write(apps_slice.join("cgroup.controllers"), "memory pids\n").unwrap();
        assert_eq!(yield_to_game(&root, &game, &apps, &state), 0);
        assert!(!state.exists());

        fs::write(apps_slice.join("cgroup.controllers"), "cpu memory pids\n").unwrap();
        fs::write(apps_slice.join("cgroup.subtree_control"), "memory pids\n").unwrap();
        assert_eq!(yield_to_game(&root, &game, &apps, &state), 1);
        assert_eq!(fs::read_to_string(apps_slice.join("cgroup.subtree_control")).unwrap(), "+cpu");
        assert_eq!(weight(&game), Some(GAME_WEIGHT));
        assert_eq!(weight(&discord), Some(BACKGROUND_WEIGHT));
        restore(&state);
        assert_eq!(weight(&discord), Some(100));
        assert_eq!(fs::read_to_string(apps_slice.join("cgroup.subtree_control")).unwrap(), "-cpu");
    }
}
