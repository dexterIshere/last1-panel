//! Last1 Panel vu de l'interface et de l'outil en ligne de commande : le PC,
//! son bureau, et les réglages qui touchent plusieurs outils à la fois.

use crate::color::curve::ColorAdjust;
use crate::color::icc;
use crate::color::vibrance;
use crate::display::hyprland::Hyprland;
use crate::display::kde::Kde;
use crate::display::model::{Output, OutputChange};
use crate::display::{DisplayBackend, Features, ProfileState};
use crate::error::{CoreError, CoreResult};
use crate::exec::{Exec, SystemExec};
use crate::i18n::t;
use crate::settings::{GamesSettings, OutputSettings, Settings};
use crate::system::desktop::Desktop;
use crate::system::gpu::{self, Gpu, SysPaths, Vendor};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const ICC_PREFIX: &str = "last1-panel-";

/// Page Souris.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MouseState {
    pub pointer: crate::input::pointer::PointerState,
    pub ratbag: crate::input::ratbag::Ratbag,
}

pub struct Panel {
    pub exec: Arc<dyn Exec>,
    pub desktop: Desktop,
    pub sys: SysPaths,
    pub settings_path: PathBuf,
    pub icc_dir: PathBuf,
    display: Option<Box<dyn DisplayBackend>>,
    /// Un réglage à la fois (couleurs et vibrance arrivent par deux files).
    busy: Mutex<()>,
}

/// Variables de la session graphique utiles aux outils des bureaux.
const SESSION_VARS: [&str; 6] = [
    "WAYLAND_DISPLAY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
    "HYPRLAND_INSTANCE_SIGNATURE",
    "DISPLAY",
    "XDG_RUNTIME_DIR",
];

/// État des couleurs d'un écran, pour la page « Couleurs ».
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorState {
    pub output: String,
    pub adjust: ColorAdjust,
    /// Vibrance en % (50 : inchangée).
    pub vibrance: f64,
    /// Pourquoi la vibrance ne se règle pas sur cet écran (absent : elle se règle).
    pub vibrance_unavailable: Option<String>,
    /// Pourquoi luminosité, contraste et gamma ne se règlent pas (HDR…).
    pub color_unavailable: Option<String>,
    /// Profil ICC de l'utilisateur remplacé par nos réglages (remis à la fin).
    pub replaced_profile: Option<String>,
}

impl Panel {
    /// Le vrai système : bureau de la session, outils installés.
    pub fn system() -> Self {
        Self::for_session(BTreeMap::new())
    }

    /// Le vrai système, vu du service de la session.
    pub fn session() -> Self {
        Self::for_session(crate::system::desktop::session_env())
    }

    /// Le vrai système, vu d'un service lancé avant le bureau : les variables
    /// de la session graphique sont celles que le bureau a données à systemd
    /// (`systemctl --user show-environment`), sinon celles du processus.
    pub fn for_session(session: BTreeMap<String, String>) -> Self {
        let lookup = |name: &str| session.get(name).cloned().or_else(|| std::env::var(name).ok());
        let desktop = Desktop::from_env(lookup);
        let env = SESSION_VARS.iter().filter_map(|name| Some((name.to_string(), lookup(name)?))).collect();
        let exec: Arc<dyn Exec> = Arc::new(SystemExec { env, ..SystemExec::default() });
        let sys = SysPaths::default();
        let display: Option<Box<dyn DisplayBackend>> = match desktop {
            Desktop::Plasma => Some(Box::new(Kde::new(exec.clone(), sys.sys.clone()))),
            Desktop::Hyprland => Some(Box::new(Hyprland::new(
                exec.clone(),
                sys.sys.clone(),
                crate::paths::user_config_dir().join("hypr"),
            ))),
            Desktop::Other => None,
        };
        Self {
            exec,
            desktop,
            sys,
            settings_path: Settings::path(),
            icc_dir: crate::paths::icc_dir(),
            display,
            busy: Mutex::new(()),
        }
    }

    /// Pour les tests : système et bureau donnés.
    pub fn with(
        exec: Arc<dyn Exec>,
        desktop: Desktop,
        sys: SysPaths,
        settings_path: PathBuf,
        icc_dir: PathBuf,
        display: Option<Box<dyn DisplayBackend>>,
    ) -> Self {
        Self { exec, desktop, sys, settings_path, icc_dir, display, busy: Mutex::new(()) }
    }

    pub fn settings(&self) -> Settings {
        Settings::load_from(&self.settings_path)
    }

    fn update<T>(&self, change: impl FnOnce(&mut Settings) -> T) -> CoreResult<T> {
        Settings::update(&self.settings_path, change)
    }

    /// Réglages des jeux (page « Jeux »), le reste du fichier gardé.
    pub fn save_games(&self, games: GamesSettings) -> CoreResult<()> {
        self.update(|settings| settings.games = games)
    }

    pub fn gpus(&self) -> Vec<Gpu> {
        gpu::detect(&self.sys)
    }

    fn pointer(&self) -> crate::input::pointer::Pointer<'_> {
        crate::input::pointer::Pointer {
            exec: self.exec.as_ref(),
            desktop: self.desktop,
            hypr_dir: crate::paths::user_config_dir().join("hypr"),
        }
    }

    /// Page Souris : le pointeur (bureau) et les souris réglables (libratbag).
    pub fn mouse_state(&self) -> MouseState {
        MouseState {
            pointer: self.pointer().state(&self.settings().mouse),
            ratbag: crate::input::ratbag::RatbagClient { exec: self.exec.as_ref() }.state(),
        }
    }

    /// Accélération et sensibilité de toutes les souris, gardées et remises
    /// à chaque connexion.
    pub fn set_pointer(&self, acceleration: bool, speed: f64) -> CoreResult<()> {
        let mouse =
            crate::settings::MouseSettings { acceleration: Some(acceleration), speed: Some(speed.clamp(-1.0, 1.0)) };
        self.pointer().apply(&mouse)?;
        self.update(|settings| settings.mouse = mouse)
    }

    /// Pointeur gardé remis (une souris vient d'être branchée).
    pub fn reapply_pointer(&self) -> CoreResult<()> {
        let mouse = self.settings().mouse;
        if mouse.acceleration.is_none() {
            return Ok(());
        }
        self.pointer().apply(&mouse)
    }

    /// Paliers de DPI, palier actif et fréquence d'interrogation, écrits dans
    /// la souris `id`.
    pub fn set_mouse_hardware(&self, id: &str, dpis: &[u32], active: usize, rate: Option<u32>) -> CoreResult<()> {
        let client = crate::input::ratbag::RatbagClient { exec: self.exec.as_ref() };
        let mouse = client.state().mice.into_iter().find(|mouse| mouse.id == id).ok_or_else(|| {
            CoreError::message(t(
                "Souris débranchée : rebranchez-la, puis réessayez.",
                "Mouse unplugged: plug it back in, then try again.",
            ))
        })?;
        client.apply(&mouse, dpis, active, rate)
    }

    pub fn display(&self) -> CoreResult<&dyn DisplayBackend> {
        self.display.as_deref().ok_or_else(|| {
            CoreError::message(t(
                "Réglages d'écran disponibles sous Hyprland et KDE Plasma (session Wayland) seulement.",
                "Screen settings are only available on Hyprland and KDE Plasma (Wayland session).",
            ))
        })
    }

    pub fn features(&self) -> Option<Features> {
        self.display.as_ref().map(|display| display.features())
    }

    pub fn outputs(&self) -> CoreResult<Vec<Output>> {
        self.display()?.outputs()
    }

    /// Applique ces changements ; les écrans voisins sont recalés côte à côte
    /// si une taille change (définition, échelle, orientation).
    pub fn apply_outputs(&self, changes: &[OutputChange]) -> CoreResult<()> {
        let display = self.display()?;
        let before = display.outputs()?;
        let mut after: Vec<Output> = before
            .iter()
            .map(|output| match changes.iter().find(|c| c.name == output.name) {
                Some(change) => {
                    let mut next = change.applied_to(output);
                    next.scale = display.normalize_scale(next.current_mode.as_ref(), next.scale);
                    next
                }
                None => output.clone(),
            })
            .collect();
        crate::display::model::relayout(&before, &mut after);
        let all = crate::display::model::diff(&before, &after);
        if all.is_empty() { Ok(()) } else { display.apply(&all) }
    }

    fn is_ours(&self, path: &str) -> bool {
        Path::new(path).parent() == Some(self.icc_dir.as_path())
            && Path::new(path).file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(ICC_PREFIX))
    }

    /// Profils ICC de Last1 Panel pour cette sortie, sauf `keep`.
    fn remove_old_profiles(&self, output: &str, keep: Option<&Path>) {
        let prefix = format!("{ICC_PREFIX}{}-", safe_name(output));
        let Ok(entries) = fs::read_dir(&self.icc_dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let ours = entry.file_name().to_str().is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".icc"));
            if ours && Some(path.as_path()) != keep {
                let _ = fs::remove_file(path);
            }
        }
    }

    pub fn color_state(&self, output: &str) -> CoreResult<ColorState> {
        let settings = self.settings();
        let saved = settings.outputs.get(output).cloned().unwrap_or_default();
        let screen = self.outputs()?.into_iter().find(|o| o.name == output);
        let color_unavailable = match &screen {
            None => Some(t("écran introuvable", "screen not found")),
            Some(screen) if screen.hdr == Some(true) => Some(t(
                "Écran en HDR : luminosité, contraste et gamma ne s'appliquent qu'en SDR (désactivez le HDR dans Matériel › Écran).",
                "Screen in HDR mode: brightness, contrast and gamma only apply in SDR (turn HDR off in Hardware › Screen).",
            )),
            Some(screen) if screen.icc_profile.is_none() => {
                Some(t("Ce bureau ne gère pas les profils de couleur.", "This desktop does not handle color profiles."))
            }
            _ => self.features().and_then(|f| f.read_only),
        };
        let current = self.display()?.profile(output).unwrap_or_default();
        let replaced = saved
            .previous_profile
            .as_ref()
            .and_then(|p| p.icc.clone())
            .or_else(|| current.icc.clone().filter(|path| !path.is_empty() && !self.is_ours(path)));
        Ok(ColorState {
            output: output.to_string(),
            adjust: saved.color,
            vibrance: saved.vibrance.unwrap_or(50.0),
            vibrance_unavailable: self.vibrance_unavailable(output),
            color_unavailable,
            replaced_profile: replaced,
        })
    }

    fn vibrance_unavailable(&self, output: &str) -> Option<String> {
        let gpus = self.gpus();
        match gpu::gpu_for_connector(&gpus, output) {
            Some(gpu) if gpu.vendor == Vendor::Nvidia => {
                vibrance::program(self.exec.as_ref(), gpu.driver_version.as_deref()).is_none().then(|| {
                    t(
                        "Vibrance indisponible pour cette version du pilote NVIDIA : mettez à jour Last1 Panel.",
                        "Vibrance unavailable for this NVIDIA driver version: update Last1 Panel.",
                    )
                })
            }
            Some(_) if gpus.iter().any(|g| g.vendor == Vendor::Nvidia) => Some(t(
                "Cet écran est branché sur la puce graphique intégrée : la vibrance NVIDIA ne s'y applique pas.",
                "This screen is driven by the integrated graphics: NVIDIA vibrance does not apply to it.",
            )),
            _ => Some(t(
                "Vibrance du bureau : cartes NVIDIA seulement (Wayland ne la permet pas aux autres). Dans les jeux, elle passe par un profil de couleurs (Couleurs dans le jeu), sur toutes les cartes.",
                "Desktop vibrance: NVIDIA cards only (Wayland doesn't allow it for others). In games, it goes through a color profile (In-game colors), on every card.",
            )),
        }
    }

    /// Luminosité, contraste et gamma d'un écran : profil ICC écrit puis posé
    /// (un nouveau fichier à chaque réglage : KWin et Hyprland ne relisent pas
    /// un profil dont le chemin n'a pas changé). Valeurs par défaut : le profil
    /// d'avant Last1 Panel est remis.
    pub fn set_color(&self, output: &str, adjust: &ColorAdjust) -> CoreResult<()> {
        let _busy = self.busy.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let display = self.display()?;
        // Profil illisible : on s'arrête, sinon celui de l'utilisateur serait
        // noté « aucun » et jamais remis.
        let current = display.profile(output)?;
        let previous = self.settings().outputs.get(output).and_then(|o| o.previous_profile.clone());
        if adjust.is_neutral() {
            if let Some(previous) = &previous {
                display.set_profile(output, previous)?;
            } else if current.icc.as_deref().is_some_and(|path| self.is_ours(path)) {
                display.set_profile(output, &ProfileState { icc: None, source: current_source_default(&current) })?;
            }
            self.update(|settings| {
                let entry = settings.outputs.entry(output.to_string()).or_default();
                entry.color = *adjust;
                entry.previous_profile = None;
            })?;
            self.remove_old_profiles(output, None);
            return Ok(());
        }
        let transfer = display.features().icc_transfer;
        let bytes = icc::build_profile(&format!("Last1 Panel {output}"), adjust, transfer)?;
        fs::create_dir_all(&self.icc_dir)?;
        let path = self.icc_dir.join(format!("{ICC_PREFIX}{}-{:016x}.icc", safe_name(output), fnv1a(&bytes)));
        if !path.exists() {
            let temporary = path.with_extension("icc.new");
            fs::write(&temporary, &bytes)?;
            fs::rename(&temporary, &path)?;
        }
        let record =
            (previous.is_none() && !current.icc.as_deref().is_some_and(|p| self.is_ours(p))).then(|| current.clone());
        display.set_profile(
            output,
            &ProfileState {
                icc: Some(path.to_string_lossy().into_owned()),
                source: current.source.as_ref().map(|_| "ICC".into()),
            },
        )?;
        self.update(|settings| {
            let entry = settings.outputs.entry(output.to_string()).or_default();
            entry.color = *adjust;
            if entry.previous_profile.is_none() {
                entry.previous_profile = record;
            }
        })?;
        self.remove_old_profiles(output, Some(&path));
        Ok(())
    }

    /// Vibrance d'un écran, avec celles des autres écrans de la même carte
    /// (nvibrant les règle toutes d'un coup). Seul un refus sur cet écran est
    /// une erreur : un autre écran éteint ne bloque rien.
    pub fn set_vibrance(&self, output: &str, percent: f64) -> CoreResult<()> {
        let _busy = self.busy.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let gpus = self.gpus();
        let gpu = gpu::gpu_for_connector(&gpus, output)
            .ok_or_else(|| CoreError::message(format!("{output} : {}", t("écran introuvable", "screen not found"))))?;
        let mut values = vibrance_values(&self.settings(), gpu);
        values.insert(output.to_string(), percent);
        vibrance::apply(self.exec.as_ref(), gpu, nvidia_index(&gpus, gpu), &values, &[output.to_string()])?;
        self.update(|settings| settings.outputs.entry(output.to_string()).or_default().vibrance = Some(percent))
    }

    /// Diagnostic des performances en jeu (system/diagnostic.rs), avec les
    /// variables de la session dont Steam et ses jeux héritent.
    /// Textures baissées d'un cran dans le jeu dont la dernière partie a
    /// rempli la mémoire de la carte (diagnostic « vram-full »).
    pub fn lower_game_textures(&self) -> CoreResult<()> {
        let sessions = crate::system::sessions::recent(&crate::paths::game_logs_dir(), 10);
        let (session, _) = crate::system::diagnostic::vram_full(&sessions)
            .ok_or_else(|| CoreError::message(t("Aucune partie n'a rempli la carte.", "No game filled the card.")))?;
        let root = crate::games::steam::find_root(&crate::paths::home_dir())
            .ok_or_else(|| CoreError::message(t("Steam n'est pas installé.", "Steam is not installed.")))?;
        if crate::games::steam::game_running(Path::new("/proc")) {
            return Err(CoreError::message(t(
                "Un jeu est ouvert : il réécrirait ses réglages en quittant. Rien n'a changé ; à refaire jeu fermé.",
                "A game is open: it would rewrite its settings when quitting. Nothing changed; do it again with the game closed.",
            )));
        }
        crate::games::steam::lower_textures(&root, &session.program)?;
        // Une fois par partie : la suivante dira si ça a suffi.
        let _ = fs::write(lowered_file(), format!("{}\t{}\n", session.program, session.started));
        Ok(())
    }

    pub fn performance_report(&self) -> crate::system::diagnostic::Report {
        use crate::games::steam;
        let steam = crate::games::steam::find_root(&crate::paths::home_dir());
        let default_proton = steam.as_deref().and_then(crate::games::steam::default_compat_tool);
        // Les trois derniers jeux lancés, avec le Proton de chacun.
        let recent_games = steam
            .as_deref()
            .map(|root| {
                steam::recently_played(root)
                    .into_iter()
                    .take(3)
                    .map(|game| {
                        let proton = steam::compat_tool(root, &game.app_id.to_string())
                            .or_else(|| default_proton.clone())
                            .unwrap_or_else(|| t("Proton de Steam", "Steam's Proton"));
                        format!("{} ({proton})", game.name)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let sessions = crate::system::sessions::recent(&crate::paths::game_logs_dir(), 10);
        // Textures déjà baissées après la dernière partie qui a rempli la carte.
        let lowered_text = fs::read_to_string(lowered_file()).unwrap_or_default();
        let lowered = |program: &String| {
            crate::system::diagnostic::vram_full(&sessions).is_some_and(|(s, _)| {
                &s.program == program
                    && lowered_text.lines().any(|line| line == format!("{}\t{}", s.program, s.started))
            })
        };
        let mut report = crate::system::diagnostic::run(&crate::system::diagnostic::Sources {
            sys: &self.sys.sys,
            dev: Path::new("/dev"),
            proc_dir: Path::new("/proc"),
            exec: self.exec.as_ref(),
            env: &|name| crate::system::diagnostic::game_env(Path::new("/proc"), name),
            next_login_env: &crate::system::diagnostic::etc_environment,
            settings: &self.settings(),
            gpus: &self.gpus(),
            desktop: self.desktop,
            default_proton,
            recent_games,
            minimal_textures: steam
                .as_deref()
                .map(|root| {
                    let mut programs: Vec<String> = sessions.iter().map(|s| s.program.clone()).collect();
                    programs.sort();
                    programs.dedup();
                    programs.retain(|program| steam::texture_quality(root, program) == Some(0));
                    programs
                })
                .unwrap_or_default(),
            lowest_settings: steam
                .as_deref()
                .map(|root| {
                    let mut programs: Vec<String> = sessions.iter().map(|s| s.program.clone()).collect();
                    programs.sort();
                    programs.dedup();
                    programs.retain(|program| {
                        steam::unreal_settings(root, program).is_some_and(|settings| settings.values().all(|v| *v == 0))
                    });
                    programs
                })
                .unwrap_or_default(),
            lowerable_textures: steam
                .as_deref()
                .map(|root| {
                    let mut programs: Vec<String> = sessions.iter().map(|s| s.program.clone()).collect();
                    programs.sort();
                    programs.dedup();
                    programs.retain(|program| {
                        steam::texture_quality(root, program).is_some_and(|q| q > 0) && !lowered(program)
                    });
                    programs
                })
                .unwrap_or_default(),
            textures_lowered: {
                let mut programs: Vec<String> = sessions.iter().map(|s| s.program.clone()).collect();
                programs.sort();
                programs.dedup();
                programs.retain(|program| lowered(program));
                programs
            },
            sessions,
            last_launch: last_launch(
                &crate::paths::last_launch_file(),
                &crate::paths::game_logs_dir(),
                steam.as_deref(),
            ),
            precache: crate::games::shaders::running(Path::new("/proc"), steam.as_deref()),
            version: crate::update::installed_version(self.exec.as_ref())
                .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string()),
            go_to_linux_version: fs::read_to_string("/usr/local/lib/gtl/VERSION")
                .ok()
                .map(|version| version.trim().to_string())
                .filter(|version| !version.is_empty()),
            pcie_in_game: fs::read_to_string(crate::paths::pcie_in_game_file())
                .unwrap_or_default()
                .lines()
                .filter_map(|line| {
                    let mut words = line.split_whitespace();
                    Some(crate::system::diagnostic::GameLink {
                        slot: words.next()?.to_string(),
                        width: words.next()?.parse().ok()?,
                        speed: words.next().and_then(|speed| speed.parse().ok()),
                    })
                })
                .collect(),
            psr_off: crate::system::diagnostic::psr_off(Path::new("/proc/cmdline"), Path::new("/etc/modprobe.d")),
            gamemode_allowed: crate::system::diagnostic::gamemode_allowed(
                Path::new("/etc/group"),
                &std::env::var("USER").unwrap_or_default(),
            ),
            mangohud: crate::exec::which("mangohud").is_some(),
            wrapped_games: steam
                .as_deref()
                .map(steam::installed_games)
                .filter(|games| !games.is_empty())
                .map(|games| (games.iter().filter(|game| game.wrapped).count(), games.len())),
            go_to_linux: Path::new("/var/lib/gtl").is_dir(),
            can_zram: Path::new("/usr/lib/systemd/system-generators/zram-generator").exists()
                || crate::exec::which("pacman").is_some(),
            pacman: crate::exec::which("pacman").is_some(),
            updates: if crate::exec::which("pacman").is_some() {
                crate::system::packages::upgradable(self.exec.as_ref(), &crate::paths::cache_dir().join("updates.txt"))
            } else {
                Vec::new()
            },
        });
        // Hyprland 0.57 a remplacé la configuration par son exemple : en tête.
        let hypr_dir = crate::paths::home_dir().join(".config/hypr");
        if self.desktop == Desktop::Hyprland && crate::display::hypr_lua::config_lost(&hypr_dir) {
            report.checks.insert(
                0,
                crate::system::diagnostic::Check {
                    id: "hyprland-config",
                    level: crate::system::diagnostic::Level::Problem,
                    title: t("Hyprland n'utilise plus votre configuration", "Hyprland no longer uses your configuration"),
                    detail: t(
                        "Depuis sa version 0.57, Hyprland ne lit plus hyprland.conf : il démarre sur une configuration d'exemple (clavier, raccourcis, barre et applications de démarrage perdus). Votre configuration est intacte dans ~/.config/hypr/hyprland.conf ; elle doit être reprise au nouveau format (hyprland.lua) par la personne ou l'outil qui l'a installée.",
                        "Since version 0.57, Hyprland no longer reads hyprland.conf: it starts on an example configuration (keyboard, shortcuts, bar and startup apps lost). Your configuration is intact in ~/.config/hypr/hyprland.conf; it must be carried over to the new format (hyprland.lua) by whoever or whatever installed it.",
                    ),
                    fix: Some(crate::system::diagnostic::Fix::HyprlandLua),
                },
            );
        }
        // Mise à jour essayée sur ce PC (system/update_check.rs) : retenue
        // si elle casserait le bureau, dite si elle convertira la
        // configuration.
        if let Some(check) = crate::system::update_check::load()
            && let Some(update) = report.checks.iter_mut().find(|c| c.id == "driver-update" && c.fix.is_some())
        {
            let updates =
                crate::system::packages::upgradable(self.exec.as_ref(), &crate::paths::cache_dir().join("updates.txt"));
            if crate::system::update_check::applies_to(&check, &updates) {
                match &check.verdict {
                    crate::system::update_check::Verdict::Blocked { reasons }
                        if reasons.iter().all(|r| r.starts_with("essai impossible")) =>
                    {
                        // L'essai n'a pas pu se faire : rien ne dit que le
                        // bureau casserait. Retenue par prudence, dite comme telle.
                        update.fix = None;
                        update.detail.push_str(&t(
                            &format!(" Last1 Panel n'a pas encore pu l'essayer sur ce PC ({}) ; il la proposera dès que l'essai passe.", reasons.join(" ; ")),
                            &format!(" Last1 Panel could not try it on this PC yet ({}); it will offer it as soon as the trial passes.", reasons.join("; ")),
                        ));
                    }
                    crate::system::update_check::Verdict::Blocked { reasons } => {
                        update.fix = None;
                        update.detail.push_str(&t(
                            &format!(" Last1 Panel l'a essayée sur ce PC et la retient, elle casserait le bureau : {}. Il la proposera dès que c'est réglé.", reasons.join(" ; ")),
                            &format!(" Last1 Panel tried it on this PC and holds it back, it would break the desktop: {}. It will offer it as soon as this is fixed.", reasons.join("; ")),
                        ));
                    }
                    crate::system::update_check::Verdict::NeedsConversion => update.detail.push_str(&t(
                        " Hyprland y passe en Lua : Last1 Panel convertit votre configuration avant (essayée sur ce PC, l'ancienne gardée).",
                        " Hyprland moves to Lua with it: Last1 Panel converts your configuration first (tried on this PC, the old one kept).",
                    )),
                    crate::system::update_check::Verdict::Ok => {}
                }
            }
        }
        // Shaders refaits ces deux dernières semaines, et pourquoi
        // (games/shader_runs.rs).
        use crate::games::shader_runs;
        let runs = shader_runs::parse(
            &fs::read_to_string(crate::paths::cache_dir().join("shader-runs.tsv")).unwrap_or_default(),
        );
        let causes = shader_runs::recent(&runs, crate::update::now().max(0) as u64, 14);
        let total: u32 = causes.iter().map(|(_, n)| n).sum();
        if total > 0 {
            let detail: Vec<String> = causes.iter().map(|(cause, n)| format!("{} {n}", cause.label())).collect();
            report.facts.push((
                t("Shaders refaits (14 jours)", "Shaders rebuilt (14 days)"),
                format!("{total} : {}", detail.join(", ")),
            ));
        }
        // Génération d'images en essai (testeurs) : la dernière partie.
        use crate::games::framegen;
        if framegen::tester(Path::new("/var/lib/gtl"), &crate::paths::config_dir())
            && let Some(summary) = framegen::summary(&framegen::log_dir(&crate::paths::data_home()))
        {
            report.facts.push((t("Génération d'images (essai)", "Frame generation (test)"), summary));
        }
        // Réglages que le joueur s'est posés lui-même (GOverlay : lsfg-vk,
        // MangoHud, vkBasalt) : ils changent la mesure et les images (une
        // génération d'images au-dessus de MangoHud, un MangoHud qui ne
        // journalise plus…), et règlent les nôtres d'après les leurs.
        report.facts.extend(framegen::player_tools(&crate::paths::user_config_dir()));
        // Le dernier jeu lancé : ce que le joueur y a posé lui-même (options
        // de lancement, OptiScaler et autres fichiers de génération d'images,
        // réglages d'image du jeu). Un joueur qui double ses images tout
        // seul : son rapport dit comment.
        if let Some(root) = steam.as_deref() {
            let launched = fs::read_to_string(crate::paths::last_launch_file()).ok().and_then(|text| {
                text.lines()
                    .find_map(|line| line.strip_prefix("SteamAppId="))
                    .and_then(|id| id.trim().parse::<u32>().ok())
            });
            let played = steam::recently_played(root);
            if let Some(game) =
                launched.and_then(|id| played.iter().find(|game| game.app_id == id)).or_else(|| played.first())
            {
                let home = crate::paths::home_dir().display().to_string();
                report.facts.extend(crate::games::player_setup::facts(root, game, &home));
            }
        }
        // Écrans allumés : taille, fréquence, fréquence variable (une limite
        // d'images se lit par rapport à la fréquence de l'écran).
        if let Ok(outputs) = self.outputs() {
            let screens: Vec<String> = outputs
                .iter()
                .filter(|output| output.enabled)
                .filter_map(|output| {
                    let mode = output.current_mode.as_ref()?;
                    let vrr = match output.vrr {
                        Some(crate::display::model::Vrr::Never) => {
                            t(", fréquence variable coupée", ", variable refresh off")
                        }
                        Some(_) => t(", fréquence variable", ", variable refresh"),
                        None => String::new(),
                    };
                    Some(format!(
                        "{} {}x{} à {} Hz{vrr}",
                        output.name,
                        mode.width,
                        mode.height,
                        (f64::from(mode.refresh_mhz) / 1000.0).round()
                    ))
                })
                .collect();
            if !screens.is_empty() {
                report.facts.push((t("Écrans", "Screens"), screens.join(" ; ")));
            }
        }
        // Couches Vulkan et mesure demandées au dernier lancement : pourquoi
        // MangoHud mesure ou non (GOverlay, lsfg-vk, vkBasalt…).
        if let Ok(text) = fs::read_to_string(crate::paths::last_launch_file()) {
            let keep =
                ["MANGOHUD", "VK_", "ENABLE_VKBASALT", "DISABLE_", "LSFG", "LAST1_", "PROTON_USE_WINED3D", "NVPRESENT"];
            let vars: Vec<String> = text
                .lines()
                .filter(|l| keep.iter().any(|k| l.starts_with(k)) && !l.starts_with("LAST1_FG_LOG_FILE"))
                .map(|l| l.chars().take(160).collect())
                .collect();
            if !vars.is_empty() {
                let mut value = vars.join(" ; ");
                if value.chars().count() > 480 {
                    value = value.chars().take(479).collect::<String>() + "…";
                }
                report
                    .facts
                    .push((t("Dernier lancement : couches et mesure", "Last launch: layers and measurement"), value));
            }
        }
        // Réglages perso du bureau Signal repris par Last1 Panel (hypr_overlay).
        if let Ok(text) = fs::read_to_string(crate::paths::user_config_dir().join("hypr/last1-panel-perso.lua")) {
            let lines: Vec<&str> =
                text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("--")).collect();
            if !lines.is_empty() {
                let mut value = lines.join(" ");
                if value.chars().count() > 480 {
                    value = value.chars().take(479).collect::<String>() + "…";
                }
                report.facts.push((
                    t("Bureau Signal : réglages perso repris", "Signal desktop: personal settings kept"),
                    value,
                ));
            }
        }
        if framegen::lsfg_installed(&crate::paths::data_home()) {
            report.facts.push((
                t("Lossless Scaling (lsfg-vk)", "Lossless Scaling (lsfg-vk)"),
                t(
                    "installé : génère des images dans les jeux qu'il vise",
                    "installed: generates frames in the games it targets",
                ),
            ));
        }
        report
    }

    /// Faible latence rendue aux jeux, partout (correction du diagnostic).
    pub fn reset_low_latency(&self) -> CoreResult<()> {
        self.update(|settings| {
            settings.games.global.low_latency = crate::games::profile::LowLatency::App;
            for game in settings.games.per_game.values_mut() {
                game.low_latency = crate::games::profile::LowLatency::App;
            }
            settings.games.per_game.retain(|_, game| *game != crate::games::profile::GameProfile::default());
        })
    }

    /// Couleurs d'un profil (ou valeurs par défaut) sur un écran : courbes,
    /// puis vibrance sur un écran d'une carte NVIDIA (ailleurs, sans elle).
    /// Ce qui est déjà en place n'est pas refait : l'écran ne clignote pas.
    pub fn apply_colors(&self, output: &str, color: &ColorAdjust, vibrance: f64) -> CoreResult<()> {
        let state = self.color_state(output)?;
        if !state.adjust.approx_eq(color) {
            if let Some(reason) = state.color_unavailable {
                return Err(CoreError::message(format!("{output} : {reason}")));
            }
            self.set_color(output, color)?;
        }
        if state.vibrance_unavailable.is_none() && (state.vibrance - vibrance).abs() >= 0.5 {
            self.set_vibrance(output, vibrance)?;
        }
        Ok(())
    }

    /// À la connexion : vibrance réappliquée (perdue au redémarrage), profils
    /// ICC remis s'ils ont disparu (monitors.conf réécrit par nwg-displays…).
    pub fn apply_saved(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let settings = self.settings();
        // Pointeur des souris (KWin le garde, Hyprland aussi par son fichier :
        // remis pour une souris branchée depuis).
        if settings.mouse.acceleration.is_some()
            && let Err(error) = self.pointer().apply(&settings.mouse)
        {
            problems.push(error.to_string());
        }
        let gpus = self.gpus();
        for gpu in gpus.iter().filter(|g| g.vendor == Vendor::Nvidia) {
            let values = vibrance_values(&settings, gpu);
            let targets: Vec<String> =
                values.iter().filter(|(_, v)| vibrance::to_nvkms(**v) != 0).map(|(name, _)| name.clone()).collect();
            if !targets.is_empty()
                && let Err(error) =
                    vibrance::apply(self.exec.as_ref(), gpu, nvidia_index(&gpus, gpu), &values, &targets)
            {
                problems.push(error.to_string());
            }
        }
        if let Some(display) = &self.display {
            let connected: Vec<String> = display.outputs().unwrap_or_default().into_iter().map(|o| o.name).collect();
            for (name, saved) in &settings.outputs {
                if saved.color.is_neutral() || !connected.contains(name) {
                    continue;
                }
                let Ok(current) = display.profile(name) else { continue };
                let ok = current.icc.as_deref().is_some_and(|p| self.is_ours(p) && Path::new(p).exists());
                if !ok && let Err(error) = self.set_color(name, &saved.color) {
                    problems.push(format!("{name} : {error}"));
                }
            }
        }
        problems
    }
}

/// Source de couleur à remettre quand on retire notre profil sans connaître
/// la précédente : sRGB, le réglage d'usine de Plasma.
fn current_source_default(current: &ProfileState) -> Option<String> {
    current.source.as_ref().map(|_| "sRGB".to_string())
}

fn vibrance_values(settings: &Settings, gpu: &Gpu) -> BTreeMap<String, f64> {
    gpu.connectors
        .iter()
        .filter_map(|c| {
            let saved: &OutputSettings = settings.outputs.get(&c.name)?;
            Some((c.name.clone(), saved.vibrance?))
        })
        .collect()
}

/// Dernier jeu lancé par Last1 Panel (fichier écrit par la CLI à chaque
/// lancement) : son nom dans Steam, et si MangoHud a écrit un journal depuis.
/// Nom du dernier jeu lancé par Last1 Panel (Steam, sinon son exécutable).
pub fn last_game_name() -> Option<String> {
    let steam = crate::games::steam::find_root(&crate::paths::home_dir());
    last_launch(&crate::paths::last_launch_file(), &crate::paths::game_logs_dir(), steam.as_deref()).map(|l| l.name)
}

fn last_launch(file: &Path, logs: &Path, steam: Option<&Path>) -> Option<crate::system::diagnostic::LastLaunch> {
    let text = fs::read_to_string(file).ok()?;
    let launched = fs::metadata(file).and_then(|m| m.modified()).ok()?;
    let app_id =
        text.lines().find_map(|line| line.strip_prefix("SteamAppId=")).and_then(|id| id.trim().parse::<u32>().ok());
    let name = steam
        .zip(app_id)
        .and_then(|(root, id)| crate::games::steam::installed_games(root).into_iter().find(|g| g.app_id == id))
        .map(|game| game.name)
        .or_else(|| {
            // Hors Steam : l'exécutable Windows de la commande (dernière ligne).
            text.lines()
                .last()?
                .split_whitespace()
                .rev()
                .find(|arg| arg.to_ascii_lowercase().ends_with(".exe"))
                .map(|exe| Path::new(exe).file_name().map_or(exe.to_string(), |n| n.to_string_lossy().into_owned()))
        })
        .or_else(|| app_id.map(|id| format!("AppId {id}")))
        .unwrap_or_else(|| t("un jeu", "a game"));
    let logged = fs::read_dir(logs).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry.path().extension().is_some_and(|ext| ext == "csv")
                && entry.metadata().and_then(|m| m.modified()).is_ok_and(|at| at >= launched)
        })
    });
    Some(crate::system::diagnostic::LastLaunch {
        name,
        seconds: std::time::SystemTime::now().duration_since(launched).unwrap_or_default().as_secs(),
        measured: text.lines().any(|line| line.starts_with("MANGOHUD_CONFIG=") && line.contains("autostart_log=1")),
        logged,
        shader_cache_mb: steam.zip(app_id).map(|(root, id)| {
            let bytes: u64 = crate::games::steam::libraries(root)
                .iter()
                .map(|library| dir_size(&library.join("steamapps/shadercache").join(id.to_string())))
                .sum();
            bytes / 1_000_000
        }),
    })
}

/// Taille d'un dossier et de tout ce qu'il contient (octets).
fn dir_size(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => dir_size(&entry.path()),
            Ok(_) => entry.metadata().map_or(0, |m| m.len()),
            Err(_) => 0,
        })
        .sum()
}

/// Rang de la carte parmi les cartes NVIDIA (variable NVIDIA_GPU de nvibrant).
fn nvidia_index(gpus: &[Gpu], gpu: &Gpu) -> usize {
    let mut nvidia: Vec<&Gpu> = gpus.iter().filter(|g| g.vendor == Vendor::Nvidia).collect();
    nvidia.sort_by(|a, b| a.pci_slot.cmp(&b.pci_slot));
    nvidia.iter().position(|g| g.card == gpu.card).unwrap_or(0)
}

fn safe_name(output: &str) -> String {
    output.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

/// Empreinte FNV-1a 64 bits du profil (lcms2 y écrit l'heure : un nouveau
/// fichier à chaque réglage).
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

/// Dernière partie après laquelle Last1 Panel a baissé les textures
/// (« programme<TAB>début »).
fn lowered_file() -> PathBuf {
    crate::paths::cache_dir().join("textures-lowered.txt")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::curve::Channel;
    use crate::display::model::tests::output;
    use std::sync::Mutex;

    /// Bureau simulé : garde le profil posé sur chaque sortie.
    struct FakeDisplay {
        profiles: Mutex<BTreeMap<String, ProfileState>>,
        hdr: bool,
    }

    impl DisplayBackend for FakeDisplay {
        fn features(&self) -> Features {
            Features {
                primary: true,
                bit_depths: vec![0, 8, 10],
                live_color: true,
                icc_transfer: icc::Transfer::Gamma22,
                read_only: None,
            }
        }
        fn outputs(&self) -> CoreResult<Vec<Output>> {
            let mut screen = output("DP-1", 0, 2560, 1440, 1.0);
            screen.hdr = Some(self.hdr);
            screen.icc_profile =
                Some(self.profiles.lock().unwrap().get("DP-1").and_then(|p| p.icc.clone()).unwrap_or_default());
            Ok(vec![screen])
        }
        fn apply(&self, _: &[OutputChange]) -> CoreResult<()> {
            Ok(())
        }
        fn profile(&self, output: &str) -> CoreResult<ProfileState> {
            Ok(self.profiles.lock().unwrap().get(output).cloned().unwrap_or_default())
        }
        fn set_profile(&self, output: &str, state: &ProfileState) -> CoreResult<()> {
            self.profiles.lock().unwrap().insert(output.to_string(), state.clone());
            Ok(())
        }
    }

    fn panel(dir: &Path, start: ProfileState, hdr: bool) -> Panel {
        let display = FakeDisplay { profiles: Mutex::new(BTreeMap::from([("DP-1".to_string(), start)])), hdr };
        Panel::with(
            Arc::new(crate::exec::FakeExec::new().without("nvibrant")),
            Desktop::Plasma,
            SysPaths { sys: dir.join("sys"), pci_ids: vec![] },
            dir.join("settings.json"),
            dir.join("icc"),
            Some(Box::new(display)),
        )
    }

    fn icc_files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir.join("icc"))
            .map(|entries| entries.flatten().filter_map(|e| e.file_name().into_string().ok()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn color_profile_is_set_then_the_original_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let original = ProfileState { icc: Some("/home/j/calibration.icc".into()), source: Some("ICC".into()) };
        let panel = panel(dir.path(), original.clone(), false);

        let warm = ColorAdjust::all(Channel { brightness: 55.0, contrast: 50.0, gamma: 1.1 });
        panel.set_color("DP-1", &warm).unwrap();
        let first = panel.display().unwrap().profile("DP-1").unwrap();
        assert!(panel.is_ours(first.icc.as_deref().unwrap()));
        assert_eq!(first.source.as_deref(), Some("ICC"));
        assert_eq!(icc_files(dir.path()).len(), 1);

        let state = panel.color_state("DP-1").unwrap();
        assert_eq!(state.adjust, warm);
        assert_eq!(state.replaced_profile.as_deref(), Some("/home/j/calibration.icc"));
        assert!(state.vibrance_unavailable.is_some());

        // Nouveau réglage : nouveau fichier, l'ancien disparaît.
        let brighter = ColorAdjust::all(Channel { brightness: 60.0, contrast: 50.0, gamma: 1.1 });
        panel.set_color("DP-1", &brighter).unwrap();
        let second = panel.display().unwrap().profile("DP-1").unwrap();
        assert_ne!(first.icc, second.icc);
        assert_eq!(icc_files(dir.path()).len(), 1);

        // Valeurs par défaut : profil de calibration remis, nos fichiers effacés.
        panel.set_color("DP-1", &ColorAdjust::default()).unwrap();
        assert_eq!(panel.display().unwrap().profile("DP-1").unwrap(), original);
        assert!(icc_files(dir.path()).is_empty());
        assert!(panel.settings().outputs["DP-1"].previous_profile.is_none());
    }

    #[test]
    fn profile_colors_go_on_the_screen_once() {
        let dir = tempfile::tempdir().unwrap();
        let panel = panel(dir.path(), ProfileState::default(), false);
        let guide = ColorAdjust::all(Channel { brightness: 52.0, contrast: 47.0, gamma: 1.47 });
        panel.apply_colors("DP-1", &guide, 62.0).unwrap();
        let first = panel.display().unwrap().profile("DP-1").unwrap();
        assert_eq!(panel.settings().outputs["DP-1"].color, guide);
        // Vibrance indisponible (pas de carte NVIDIA) : le reste s'applique.
        assert_eq!(panel.settings().outputs["DP-1"].vibrance, None);
        // Déjà en place : rien n'est refait.
        panel.apply_colors("DP-1", &guide, 62.0).unwrap();
        assert_eq!(panel.display().unwrap().profile("DP-1").unwrap(), first);
        panel.apply_colors("DP-1", &ColorAdjust::default(), 50.0).unwrap();
        assert!(panel.settings().outputs["DP-1"].color.is_neutral());
    }

    #[test]
    fn hdr_blocks_color_curves() {
        let dir = tempfile::tempdir().unwrap();
        let panel = panel(dir.path(), ProfileState::default(), true);
        assert!(panel.color_state("DP-1").unwrap().color_unavailable.unwrap().contains("HDR"));
    }

    #[test]
    fn login_restores_a_lost_profile() {
        let dir = tempfile::tempdir().unwrap();
        let panel = panel(dir.path(), ProfileState { icc: None, source: Some("sRGB".into()) }, false);
        let adjust = ColorAdjust::all(Channel { brightness: 50.0, contrast: 58.0, gamma: 1.0 });
        panel.set_color("DP-1", &adjust).unwrap();
        // Profil retiré par un autre outil.
        panel.display().unwrap().set_profile("DP-1", &ProfileState::default()).unwrap();
        assert!(panel.apply_saved().is_empty());
        assert!(panel.display().unwrap().profile("DP-1").unwrap().icc.is_some_and(|p| panel.is_ours(&p)));
    }

    #[test]
    fn last_launch_is_named_and_checked_against_the_logs() {
        let dir = tempfile::tempdir().unwrap();
        let steam = dir.path().join("Steam");
        fs::create_dir_all(steam.join("steamapps")).unwrap();
        fs::write(
            steam.join("steamapps/appmanifest_1091500.acf"),
            "\"AppState\"\n{\n\t\"appid\"\t\t\"1091500\"\n\t\"name\"\t\t\"Cyberpunk 2077\"\n}\n",
        )
        .unwrap();
        let file = dir.path().join("last-launch.txt");
        let logs = dir.path().join("parties");
        fs::create_dir_all(&logs).unwrap();
        fs::write(
            &file,
            "SteamAppId=1091500\nMANGOHUD_CONFIG=autostart_log=1,log_interval=100\nmangohud /proton waitforexitandrun /jeu/bin/x64/Cyberpunk2077.exe\n",
        )
        .unwrap();
        let last = last_launch(&file, &logs, Some(&steam)).unwrap();
        assert_eq!((last.name.as_str(), last.measured, last.logged), ("Cyberpunk 2077", true, false));
        assert!(last.seconds < 60);
        // Journal écrit pendant la partie.
        fs::write(logs.join("Cyberpunk2077.exe_2026-10-19_20-00-00.csv"), "fps\n").unwrap();
        assert!(last_launch(&file, &logs, Some(&steam)).unwrap().logged);
        // Jeu absent de Steam : son exécutable.
        assert_eq!(last_launch(&file, &logs, None).unwrap().name, "Cyberpunk2077.exe");
        assert!(last_launch(&dir.path().join("absent"), &logs, None).is_none());
    }

    #[test]
    fn same_profile_same_file_name() {
        assert_eq!(fnv1a(b"abc"), fnv1a(b"abc"));
        assert_ne!(fnv1a(b"abc"), fnv1a(b"abd"));
        assert_eq!(safe_name("DP-1"), "DP-1");
        assert_eq!(safe_name("Virtual 1"), "Virtual_1");
    }
}
