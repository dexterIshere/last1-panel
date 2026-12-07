//! Ce que le joueur a réglé lui-même pour un jeu, hors de Last1 Panel : ses
//! options de lancement Steam, les fichiers de génération d'images ajoutés au
//! dossier du jeu (OptiScaler, fakenvapi, dlssg-to-fsr3…) et les réglages
//! d'image du jeu. Lu seulement, pour les rapports : quand un joueur trouve
//! tout seul un réglage qui double ses images, on voit lequel, et on le
//! reprend pour tous.
//!
//! Jamais de chemin personnel ni d'argument du jeu (ce qui suit `%command%`
//! peut porter un compte ou un jeton).

use super::steam::{self, Game};
use std::fs;
use std::path::{Path, PathBuf};

/// Longueur d'un élément (le serveur coupe à 500).
const LIMIT: usize = 480;

fn clip(mut text: String) -> String {
    if text.chars().count() > LIMIT {
        text = text.chars().take(LIMIT - 1).collect::<String>() + "…";
    }
    text
}

/// Options de lancement Steam du joueur, sans la nôtre : variables et
/// programmes placés avant `%command%`. Les arguments du jeu sont comptés,
/// pas montrés. Vide : rien de posé.
pub fn launch_options(options: &str, home: &str) -> String {
    let own = steam::unwrap(options);
    let own = own.trim();
    if own.is_empty() {
        return String::new();
    }
    let (before, after) = match own.split_once("%command%") {
        Some((before, after)) => (before.trim(), after.trim()),
        // Sans %command%, Steam passe tout au jeu : des arguments.
        None => ("", own),
    };
    let mut out = if home.is_empty() { before.to_string() } else { before.replace(home, "~") };
    let arguments = after.split_whitespace().count();
    if arguments > 0 {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&format!("(+ {arguments} argument(s) du jeu)"));
    }
    clip(out)
}

/// Fichiers qui changent la mise à l'échelle ou la génération d'images :
/// ceux qu'un outil ajoute (OptiScaler, fakenvapi, dlssg-to-fsr3, bibliothèques
/// Windows remplacées) et ceux que le jeu livre (DLSS, FSR, XeSS), qui disent
/// ce qu'il sait faire seul.
const NOTABLE: [&str; 34] = [
    "optiscaler.ini",
    "optiscaler.dll",
    "optiscaler.log",
    "fakenvapi.ini",
    "fakenvapi.dll",
    "dlssg_to_fsr3_amd_is_better.dll",
    "dlssg_to_fsr3.ini",
    "dlss-enabler.dll",
    "dlss-enabler-upscaler.dll",
    "nvngx.ini",
    "nvngx.dll",
    "_nvngx.dll",
    "nvngx-wrapper.dll",
    "fgmod",
    "fgmod-uninstaller.sh",
    "reshade.ini",
    "dxgi.dll",
    "winmm.dll",
    "version.dll",
    "dbghelp.dll",
    "wininet.dll",
    "winhttp.dll",
    "d3d12.dll",
    "nvngx_dlss.dll",
    "nvngx_dlssg.dll",
    "nvngx_dlssd.dll",
    "sl.dlss_g.dll",
    "libxess.dll",
    "libxess_fg.dll",
    "libxell.dll",
    "amd_fidelityfx_dx12.dll",
    "amd_fidelityfx_vk.dll",
    "amd_fidelityfx_framegeneration_dx12.dll",
    "amd_fidelityfx_upscaler_dx12.dll",
];

/// Fichiers notables du dossier du jeu (noms seuls, triés) et son
/// OptiScaler.ini s'il en a un. Parcours borné : 6 niveaux, 20 000 entrées.
fn notable_files(install_dir: &Path) -> (Vec<String>, Option<PathBuf>) {
    let mut names: Vec<String> = Vec::new();
    let mut optiscaler = None;
    let mut pending = vec![(install_dir.to_path_buf(), 0u8)];
    let mut seen = 0usize;
    while let Some((dir, depth)) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            seen += 1;
            if seen > 20_000 {
                break;
            }
            let Ok(kind) = entry.file_type() else { continue };
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if kind.is_dir() {
                if depth < 6 {
                    pending.push((entry.path(), depth + 1));
                }
            } else if NOTABLE.contains(&name.as_str()) {
                if name == "optiscaler.ini" && optiscaler.is_none() {
                    optiscaler = Some(entry.path());
                }
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
    }
    names.sort();
    (names, optiscaler)
}

/// Lignes d'un .ini : (section, clé, valeur), sans commentaires.
fn ini(text: &str) -> Vec<(String, String, String)> {
    let mut section = String::new();
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.to_string();
        } else if let Some((key, value)) = line.split_once('=') {
            out.push((section.clone(), key.trim().to_string(), value.trim().to_string()));
        }
    }
    out
}

/// Réglages d'OptiScaler que le joueur (ou GOverlay) a changés : tout ce qui
/// n'est pas « auto ».
fn optiscaler_settings(text: &str, home: &str) -> String {
    let set: Vec<String> = ini(text)
        .into_iter()
        .filter(|(_, _, value)| !value.is_empty() && !value.eq_ignore_ascii_case("auto"))
        .map(|(section, key, value)| {
            let value = if home.is_empty() { value } else { value.replace(home, "~") };
            format!("{section}.{key}={value}")
        })
        .collect();
    clip(set.join(" ; "))
}

/// Mots des réglages d'image qui comptent pour les images par seconde.
const IMAGE_KEYS: [&str; 17] = [
    "resolution",
    "framerate",
    "frame_rate",
    "fpslimit",
    "maxfps",
    "vsync",
    "fullscreen",
    "dlss",
    "fsr",
    "xess",
    "framegen",
    "frame_gen",
    "reflex",
    "latency",
    "upscal",
    "antialias",
    "raytrac",
];

/// Copies que le moteur garde à côté du réglage en cours.
const IMAGE_SKIPPED: [&str; 5] = ["lastuserconfirmed", "lastconfirmed", "desired", "lastrecommended", "preferred"];

/// Réglages d'image d'un jeu Unreal Engine (GameUserSettings.ini) : taille,
/// limite d'images, mise à l'échelle, génération d'images, latence.
fn image_settings(text: &str) -> String {
    let set: Vec<String> = ini(text)
        .into_iter()
        .filter(|(_, key, value)| {
            let key = key.to_lowercase();
            !value.is_empty()
                && IMAGE_KEYS.iter().any(|word| key.contains(word))
                && !IMAGE_SKIPPED.iter().any(|word| key.starts_with(word))
        })
        .map(|(_, key, value)| {
            // « 185.000000 » → « 185 ».
            let value = match value.split_once('.') {
                Some((whole, zeros)) if !zeros.is_empty() && zeros.chars().all(|c| c == '0') => whole.to_string(),
                _ => value,
            };
            format!("{key}={value}")
        })
        .collect();
    clip(set.join(" ; "))
}

/// GameUserSettings.ini d'un jeu Unreal Engine dans son préfixe Proton.
fn unreal_config(root: &Path, app_id: u32) -> Option<PathBuf> {
    steam::libraries(root).iter().find_map(|library| {
        let local = library.join(format!("steamapps/compatdata/{app_id}/pfx/drive_c/users/steamuser/AppData/Local"));
        fs::read_dir(local).ok()?.flatten().find_map(|project| {
            ["WindowsClient", "Windows", "WinGDK"]
                .iter()
                .map(|platform| project.path().join("Saved/Config").join(platform).join("GameUserSettings.ini"))
                .find(|path| path.is_file())
        })
    })
}

/// Éléments du rapport pour un jeu : options de lancement du joueur,
/// fichiers de génération d'images, OptiScaler, réglages d'image.
pub fn facts(root: &Path, game: &Game, home: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let title = |what: &str| format!("{} : {what}", game.name);
    let options = launch_options(&game.launch_options, home);
    if !options.is_empty() {
        out.push((title("options de lancement du joueur"), options));
    }
    let (files, optiscaler) = notable_files(&game.install_dir);
    if !files.is_empty() {
        out.push((title("fichiers d'images dans son dossier"), clip(files.join(", "))));
    }
    if let Some(settings) = optiscaler
        .and_then(|path| fs::read_to_string(path).ok())
        .map(|text| optiscaler_settings(&text, home))
        .filter(|s| !s.is_empty())
    {
        out.push((title("OptiScaler"), settings));
    }
    if let Some(settings) = unreal_config(root, game.app_id)
        .and_then(|path| fs::read_to_string(path).ok())
        .map(|text| image_settings(&text))
        .filter(|s| !s.is_empty())
    {
        out.push((title("réglages d'image"), settings));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_options_keep_what_comes_before_the_game() {
        let wrapped = steam::wrap("ENABLE_LSFG=1 LSFG_MULTIPLIER=2 /home/pixel/fgmod/fgmod %command% -token abc -dx12");
        assert_eq!(
            launch_options(&wrapped, "/home/pixel"),
            "ENABLE_LSFG=1 LSFG_MULTIPLIER=2 ~/fgmod/fgmod (+ 3 argument(s) du jeu)"
        );
        // La nôtre seule, ou rien : rien à dire.
        assert_eq!(launch_options(&steam::wrap(""), "/home/pixel"), "");
        assert_eq!(launch_options("", ""), "");
        // Sans %command% : des arguments du jeu, jamais montrés.
        assert_eq!(launch_options("-login moi secret", ""), "(+ 3 argument(s) du jeu)");
    }

    #[test]
    fn a_game_tuned_by_hand_is_summed_up() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let install = root.join("steamapps/common/ARC Raiders");
        let binaries = install.join("PioneerGame/Binaries/Win64");
        fs::create_dir_all(&binaries).unwrap();
        for name in ["PioneerGame.exe", "dxgi.dll", "nvngx_dlssg.dll", "fakenvapi.ini"] {
            fs::write(binaries.join(name), "").unwrap();
        }
        fs::write(
            binaries.join("OptiScaler.ini"),
            "; commentaire\n[FrameGen]\nFGType=optifg\nFGInput=auto\n[Upscalers]\nDx12Upscaler=fsr31\n[Log]\nLogFile=/home/pixel/jeu.log\n",
        )
        .unwrap();
        let config = root.join(
            "steamapps/compatdata/1808500/pfx/drive_c/users/steamuser/AppData/Local/PioneerGame/Saved/Config/WindowsClient",
        );
        fs::create_dir_all(&config).unwrap();
        fs::write(
            config.join("GameUserSettings.ini"),
            "[/Script/Engine.GameUserSettings]\r\nbUseVSync=False\r\nResolutionSizeX=1920\r\nResolutionSizeY=1080\r\nLastUserConfirmedResolutionSizeX=1920\r\nFrameRateLimit=185.000000\r\nAudioQualityLevel=0\r\nDLSSMode=Performance\r\nbFrameGenerationEnabled=True\r\n[ScalabilityGroups]\r\nsg.ResolutionQuality=66.5\r\nsg.TextureQuality=2\r\n",
        )
        .unwrap();
        let game = Game {
            app_id: 1808500,
            name: "ARC Raiders".into(),
            install_dir: install,
            launch_options: steam::wrap("PROTON_ENABLE_NVAPI=1 %command%"),
            wrapped: true,
        };
        let facts = facts(root, &game, "/home/pixel");
        assert_eq!(
            facts,
            [
                ("ARC Raiders : options de lancement du joueur".to_string(), "PROTON_ENABLE_NVAPI=1".to_string()),
                (
                    "ARC Raiders : fichiers d'images dans son dossier".to_string(),
                    "dxgi.dll, fakenvapi.ini, nvngx_dlssg.dll, optiscaler.ini".to_string()
                ),
                (
                    "ARC Raiders : OptiScaler".to_string(),
                    "FrameGen.FGType=optifg ; Upscalers.Dx12Upscaler=fsr31 ; Log.LogFile=~/jeu.log".to_string()
                ),
                (
                    "ARC Raiders : réglages d'image".to_string(),
                    "bUseVSync=False ; ResolutionSizeX=1920 ; ResolutionSizeY=1080 ; FrameRateLimit=185 ; DLSSMode=Performance ; bFrameGenerationEnabled=True ; sg.ResolutionQuality=66.5"
                        .to_string()
                ),
            ]
        );
    }

    #[test]
    fn nothing_set_by_hand_says_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let install = dir.path().join("steamapps/common/Jeu");
        fs::create_dir_all(&install).unwrap();
        fs::write(install.join("Jeu.exe"), "").unwrap();
        let game =
            Game { app_id: 7, name: "Jeu".into(), install_dir: install, launch_options: String::new(), wrapped: false };
        assert!(facts(dir.path(), &game, "").is_empty());
    }
}
