//! Ce qui entoure une partie et que MangoHud ne voit pas : secteur ou
//! batterie, mode de puissance du portable, préférence d'énergie du
//! processeur, limite de puissance de la carte des jeux et ce qui la freine,
//! Dynamic Boost des RTX de portable (nvidia-powerd), image qui passe par une
//! autre puce pour arriver à l'écran. Relevé par le service de la session
//! pendant la partie (cli.rs, watch_game) et gardé à côté du journal de
//! MangoHud (`<partie>.context.json`) : c'est ce qui dit, sur un portable
//! surtout, pourquoi un jeu tourne moins vite que sous Windows.

use crate::exec::Exec;
use crate::system::gpu::{self, Gpu, Vendor};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GameContext {
    /// Relevés pris pendant la partie.
    pub samples: u32,
    /// Sur batterie au moins une fois (chargeur débranché).
    pub on_battery: bool,
    /// Modes de puissance de la machine vus (ACPI platform_profile : quiet,
    /// balanced, performance…), ceux que règle l'appli du fabricant sous Windows.
    pub platform_profiles: Vec<String>,
    /// Préférences d'énergie du processeur vues (energy_performance_preference).
    pub cpu_preferences: Vec<String>,
    /// Limite de puissance de la carte des jeux appliquée (la plus haute vue),
    /// et la plus haute qu'elle accepte (W).
    pub gpu_power_limit: Option<f64>,
    pub gpu_power_limit_max: Option<f64>,
    /// Freins vus sur la carte : « power » (limite de puissance), « thermal »
    /// (chaleur), « power-brake » (chargeur trop faible, batterie),
    /// « hw-slowdown ».
    pub gpu_throttle: Vec<String>,
    /// nvidia-powerd actif (Dynamic Boost des RTX de portable).
    pub nvidia_powerd: Option<bool>,
    /// La carte des jeux ne dessine pas le bureau : l'image passe par une
    /// autre puce pour arriver à l'écran (portable hybride).
    pub through_other_gpu: bool,
    /// Limites de puissance du processeur (W, RAPL) : longue durée (PL1) et
    /// courte (PL2). Sur un portable, c'est souvent ce que l'appli du
    /// fabricant relève sous Windows.
    pub cpu_power_limit: Option<f64>,
    pub cpu_power_limit_short: Option<f64>,
    /// Fois où le processeur s'est bridé à cause de la chaleur pendant la
    /// partie (compteurs du noyau), et le compteur au premier relevé.
    pub cpu_thermal_throttles: u64,
    pub cpu_throttle_count_start: Option<u64>,
    /// Souris, claviers et manettes branchés ou débranchés pendant la
    /// partie, avec la minute : « 12.5 souris … débranché(e) » (20 au plus).
    pub input_changes: Vec<String>,
    /// Charge moyenne de la carte des jeux (%) relevée par le service (pilote
    /// ou nvidia-smi), et le nombre de relevés : la mesure de MangoHud peut
    /// manquer (carte trop récente pour lui, mauvaise carte lue).
    pub gpu_busy: Option<f64>,
    pub gpu_busy_samples: u32,
    /// Ce que le pilote AMD dit de la carte pendant la partie : puissance
    /// moyenne et la plus haute (W), température la plus haute (°C),
    /// fréquence moyenne (MHz). MangoHud lit mal les cartes trop récentes
    /// pour lui (RX 9070 : 0 %, 600 MHz, 33 W en plein jeu).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_power_average: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_power_peak: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_temp_peak: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_clock_average: Option<f64>,
    #[serde(skip_serializing_if = "is_zero")]
    pub gpu_card_samples: u32,
    /// Mémoire de la carte des jeux (Go).
    pub gpu_vram_total: Option<f64>,
    /// Portable Razer : ce que dit son contrôleur pendant la partie
    /// (razer::state), ou pourquoi il refuse le réglage de jeu.
    pub razer: Option<String>,
    /// Ce qui a pris le plus de processeur pendant la partie (au plus fort
    /// sur 20 s, en % d'un cœur) : « PioneerGame.exe 520 % » (cpu_users.rs).
    pub cpu_users: Vec<String>,
    /// Steam compilait des shaders pendant la partie (mis en retrait).
    pub steam_shaders: bool,
    /// Applications d'à côté rangées en mémoire compressée pendant la partie
    /// (background_memory.rs) : « discord 1.2 Go ».
    pub background_compressed: Vec<String>,
    /// Échange le plus rempli pendant la partie (Go) : mémoire compressée
    /// (zram) et disque, relevés chaque minute.
    pub zram_used_max: Option<f64>,
    pub swap_disk_max: Option<f64>,
    /// Ce qui a pris le plus de mémoire pendant la partie (au plus fort, en
    /// mémoire et dans l'échange) : « PioneerGame.exe 9.8 Go ».
    pub memory_users: Vec<String>,
    /// Pages relues depuis l'échange depuis le démarrage du PC (pswpin),
    /// chaque minute : (minute de la partie, compteur). Ce qui dit, au fil
    /// d'une longue partie, si le jeu attend l'échange.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub swap_in: Vec<(f64, u64)>,
    /// Mémoire du jeu chaque minute : (minute, vive, dans l'échange), en Go.
    /// MangoHud ne la note que s'il l'affiche (procmem).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub game_memory: Vec<(f64, f64, f64)>,
    /// Numéro Steam du jeu (lu dans son processus).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steam_app_id: Option<u32>,
    /// Génération d'images prévue par le lanceur (`LAST1_FRAMEGEN`, lue dans
    /// le processus du jeu) : « smooth-motion@<pilote> »,
    /// « smooth-motion-off:<raison> » (games/smooth_motion.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_generation_planned: Option<String>,
    /// Générateurs d'images chargés dans le jeu (« Smooth Motion »,
    /// « lsfg-vk », « Last1 »). Absent : rien de reconnaissable à regarder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_generation_loaded: Option<Vec<String>>,
    /// Réglages de lsfg-vk posés par le joueur dans ses options de
    /// lancement (« ×3, précision 0.75, mode performance, cadence vsync »).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lsfg_settings: Option<String>,
}

/// Relevés gardés : un jour de jeu ; au-delà, un sur deux.
const SWAP_IN_KEPT: usize = 1440;

fn keep<T: Copy>(list: &mut Vec<T>, item: T) {
    if list.len() >= SWAP_IN_KEPT {
        *list = list.iter().step_by(2).copied().collect();
    }
    list.push(item);
}

impl GameContext {
    pub fn add_swap_in(&mut self, minute: f64, pages: u64) {
        keep(&mut self.swap_in, ((minute * 10.0).round() / 10.0, pages));
    }

    pub fn add_game_memory(&mut self, minute: f64, rss: f64, swap: f64) {
        let round = |v: f64| (v * 10.0).round() / 10.0;
        keep(&mut self.game_memory, (round(minute), (rss * 100.0).round() / 100.0, (swap * 100.0).round() / 100.0));
    }
}

/// Le processus du jeu (`/proc/<pid>`) : celui qui écrit le journal de la
/// partie (MangoHud est chargé dans le jeu). Seuls les processus de plus de
/// 256 Mo sont regardés.
pub fn game_process(proc_dir: &Path, log: &Path) -> Option<PathBuf> {
    let log = fs::canonicalize(log).ok()?;
    for entry in fs::read_dir(proc_dir).ok()?.flatten() {
        if !entry.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(status) = fs::read_to_string(entry.path().join("status")) else { continue };
        if vm_kib(&status, "VmRSS:").is_none_or(|kib| kib < 256.0 * 1024.0) {
            continue;
        }
        let writes_log = fs::read_dir(entry.path().join("fd"))
            .into_iter()
            .flatten()
            .flatten()
            .any(|fd| fs::read_link(fd.path()).is_ok_and(|target| target == log));
        if writes_log {
            return Some(entry.path());
        }
    }
    None
}

fn vm_kib(status: &str, key: &str) -> Option<f64> {
    status.lines().find_map(|line| line.strip_prefix(key)?.split_whitespace().next()?.parse::<f64>().ok())
}

/// Mémoire du jeu (Go), vive et dans l'échange (VmRSS, VmSwap).
pub fn game_memory(process: &Path) -> Option<(f64, f64)> {
    let status = fs::read_to_string(process.join("status")).ok()?;
    let go = |kib: f64| kib * 1024.0 / 1e9;
    Some((go(vm_kib(&status, "VmRSS:")?), go(vm_kib(&status, "VmSwap:").unwrap_or(0.0))))
}

/// Pages relues depuis l'échange depuis le démarrage (/proc/vmstat).
pub fn swap_ins(vmstat: &str) -> Option<u64> {
    vmstat.lines().find_map(|line| line.strip_prefix("pswpin ")?.trim().parse().ok())
}

/// Minutes depuis le début du journal (sa création) : l'horloge de sa
/// courbe.
pub fn minute_in(log: &Path) -> Option<f64> {
    let created = fs::metadata(log).and_then(|m| m.created()).ok()?;
    Some(SystemTime::now().duration_since(created).ok()?.as_secs_f64() / 60.0)
}

/// Échange utilisé maintenant (Go) : zram et disque (/proc/swaps).
pub fn swap_used(swaps: &str) -> (f64, f64) {
    let (mut zram, mut disk) = (0u64, 0u64);
    for line in swaps.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let used = fields.get(3).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        if fields.first().is_some_and(|name| name.starts_with("/dev/zram")) {
            zram += used;
        } else {
            disk += used;
        }
    }
    let gb = |kib: u64| (kib as f64 / 1_048_576.0 * 10.0).round() / 10.0;
    (gb(zram), gb(disk))
}

/// Un relevé.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sample {
    pub on_battery: bool,
    pub platform_profile: Option<String>,
    pub cpu_preference: Option<String>,
    pub gpu_power_limit: Option<f64>,
    pub gpu_power_limit_max: Option<f64>,
    pub gpu_throttle: Vec<String>,
    pub nvidia_powerd: Option<bool>,
    pub through_other_gpu: bool,
    pub cpu_power_limit: Option<f64>,
    pub cpu_power_limit_short: Option<f64>,
    /// Compteurs de bridage thermique du processeur (cœurs et puce), cumulés.
    pub cpu_throttle_count: Option<u64>,
    /// Charge de la carte des jeux (%) et sa mémoire (Go).
    pub gpu_busy: Option<f64>,
    pub gpu_vram_total: Option<f64>,
    /// Carte AMD, lue au pilote : puissance (W), température (°C),
    /// fréquence (MHz).
    pub gpu_power: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub gpu_clock: Option<f64>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl GameContext {
    pub fn add(&mut self, sample: &Sample) {
        let push = |list: &mut Vec<String>, value: &str| {
            if !list.iter().any(|v| v == value) {
                list.push(value.to_string());
            }
        };
        self.samples += 1;
        self.gpu_vram_total = sample.gpu_vram_total.or(self.gpu_vram_total);
        if let Some(busy) = sample.gpu_busy {
            let n = f64::from(self.gpu_busy_samples);
            self.gpu_busy = Some((self.gpu_busy.unwrap_or(0.0) * n + busy) / (n + 1.0));
            self.gpu_busy_samples += 1;
        }
        // Un relevé de la carte compte quand sa puissance est lue.
        if let Some(power) = sample.gpu_power {
            let n = f64::from(self.gpu_card_samples);
            let average = |old: Option<f64>, new: Option<f64>| match (old, new) {
                (old, Some(new)) => Some((old.unwrap_or(new) * n + new) / (n + 1.0)),
                (old, None) => old,
            };
            self.gpu_power_average = average(self.gpu_power_average, Some(power));
            self.gpu_clock_average = average(self.gpu_clock_average, sample.gpu_clock);
            self.gpu_power_peak = Some(self.gpu_power_peak.unwrap_or(0.0).max(power));
            if let Some(temp) = sample.gpu_temp {
                self.gpu_temp_peak = Some(self.gpu_temp_peak.unwrap_or(0.0).max(temp));
            }
            self.gpu_card_samples += 1;
        }
        self.on_battery |= sample.on_battery;
        if let Some(profile) = &sample.platform_profile {
            push(&mut self.platform_profiles, profile);
        }
        if let Some(preference) = &sample.cpu_preference {
            push(&mut self.cpu_preferences, preference);
        }
        let highest = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        self.gpu_power_limit = highest(self.gpu_power_limit, sample.gpu_power_limit);
        self.gpu_power_limit_max = highest(self.gpu_power_limit_max, sample.gpu_power_limit_max);
        for reason in &sample.gpu_throttle {
            push(&mut self.gpu_throttle, reason);
        }
        self.nvidia_powerd = sample.nvidia_powerd.or(self.nvidia_powerd);
        self.through_other_gpu |= sample.through_other_gpu;
        self.cpu_power_limit = sample.cpu_power_limit.or(self.cpu_power_limit);
        self.cpu_power_limit_short = sample.cpu_power_limit_short.or(self.cpu_power_limit_short);
        if let Some(count) = sample.cpu_throttle_count {
            let start = *self.cpu_throttle_count_start.get_or_insert(count);
            self.cpu_thermal_throttles = count.saturating_sub(start);
        }
    }
}

/// Fichier du relevé d'une partie, à côté de son journal MangoHud.
pub fn file_for(log: &Path) -> PathBuf {
    log.with_extension("context.json")
}

pub fn load(log: &Path) -> Option<GameContext> {
    serde_json::from_str(&fs::read_to_string(file_for(log)).ok()?).ok()
}

pub fn save(log: &Path, context: &GameContext) {
    if let Ok(text) = serde_json::to_string(context) {
        let _ = fs::write(file_for(log), text);
    }
}

/// Journal de la partie en cours : le plus récent, écrit il y a moins de
/// 2 min (MangoHud y écrit tout le temps de la partie).
pub fn current_log(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "csv")
                && !path.file_name().is_some_and(|n| n.to_string_lossy().ends_with("_summary.csv"))
        })
        .filter_map(|path| Some((fs::metadata(&path).and_then(|m| m.modified()).ok()?, path)))
        .filter(|(at, _)| SystemTime::now().duration_since(*at).unwrap_or_default() < Duration::from_secs(120))
        .max_by_key(|(at, _)| *at)
        .map(|(_, path)| path)
}

fn read(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Un relevé, maintenant. `sys` : /sys. nvidia-smi n'est lancé que pour une
/// Sur batterie : aucun chargeur branché (« Mains », ou « USB » pour
/// l'USB-C) ; sans aucun (PC fixe), jamais. Pas l'état de la batterie : un
/// portable branché qui tire plus que son chargeur la vide aussi.
pub fn on_battery(sys: &Path) -> bool {
    let chargers: Vec<bool> = fs::read_dir(sys.join("class/power_supply"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| matches!(read(&entry.path().join("type")).as_deref(), Some("Mains" | "USB")))
        .map(|entry| read(&entry.path().join("online")).as_deref() == Some("1"))
        .collect();
    !chargers.is_empty() && !chargers.iter().any(|online| *online)
}

/// carte des jeux NVIDIA.
pub fn sample(sys: &Path, exec: &dyn Exec, gpus: &[Gpu]) -> Sample {
    let games = gpu::games_gpu(gpus);
    let mut sample = Sample {
        on_battery: on_battery(sys),
        platform_profile: read(&sys.join("firmware/acpi/platform_profile")),
        cpu_preference: read(&sys.join("devices/system/cpu/cpu0/cpufreq/energy_performance_preference")),
        through_other_gpu: gpu::offload(gpus).is_some(),
        ..Sample::default()
    };
    // Limites de puissance du processeur (RAPL), par nom de contrainte.
    let rapl = sys.join("class/powercap/intel-rapl:0");
    let limit = |name: &str| {
        (0..4).find_map(|i| {
            (read(&rapl.join(format!("constraint_{i}_name"))).as_deref() == Some(name))
                .then(|| read(&rapl.join(format!("constraint_{i}_power_limit_uw"))))
                .flatten()
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|uw| *uw > 0.0)
                .map(|uw| (uw / 1e5).round() / 10.0)
        })
    };
    sample.cpu_power_limit = limit("long_term");
    sample.cpu_power_limit_short = limit("short_term");
    // Bridages thermiques : compteurs de chaque cœur, et celui de la puce.
    let counts: Vec<u64> = fs::read_dir(sys.join("devices/system/cpu"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|n| n.starts_with("cpu") && n[3..].parse::<u32>().is_ok())
        })
        .flat_map(|entry| {
            let dir = entry.path().join("thermal_throttle");
            let core = read(&dir.join("core_throttle_count")).and_then(|v| v.parse::<u64>().ok());
            let package = (entry.file_name() == "cpu0")
                .then(|| read(&dir.join("package_throttle_count")).and_then(|v| v.parse::<u64>().ok()))
                .flatten();
            [core, package]
        })
        .flatten()
        .collect();
    sample.cpu_throttle_count = (!counts.is_empty()).then(|| counts.iter().sum());
    match games.map(|g| (g.vendor, g.pci_slot.as_str())) {
        Some((Vendor::Nvidia, slot)) => {
            let busy = exec
                .run(
                    "nvidia-smi",
                    &[
                        "--query-gpu=pci.bus_id,utilization.gpu,memory.total".into(),
                        "--format=csv,noheader,nounits".into(),
                    ],
                )
                .ok()
                .and_then(|output| parse_nvidia_busy(&output.stdout, slot));
            sample.gpu_busy = busy.map(|(busy, _)| busy);
            sample.gpu_vram_total = busy.and_then(|(_, mib)| mib).map(|mib| (mib / 102.4).round() / 10.0);
            if let Some((limit, max, reasons)) = nvidia_power(exec, slot) {
                sample.gpu_power_limit = limit;
                sample.gpu_power_limit_max = max;
                sample.gpu_throttle = reasons;
            }
            sample.nvidia_powerd = exec
                .run("systemctl", &["is-active".into(), "nvidia-powerd.service".into()])
                .ok()
                .map(|output| output.stdout.trim() == "active");
        }
        // Carte AMD : sa charge (amdgpu) et sa limite de puissance (hwmon,
        // en µW).
        Some((Vendor::Amd, slot)) => {
            sample.gpu_busy = read(&sys.join("bus/pci/devices").join(slot).join("gpu_busy_percent"))
                .and_then(|v| v.parse::<f64>().ok());
            sample.gpu_vram_total = read(&sys.join("bus/pci/devices").join(slot).join("mem_info_vram_total"))
                .and_then(|v| v.parse::<f64>().ok())
                .map(|bytes| (bytes / 1e8 / 1.073_741_824).round() / 10.0);
            let hwmon = fs::read_dir(sys.join("bus/pci/devices").join(slot).join("hwmon"))
                .into_iter()
                .flatten()
                .flatten()
                .next()
                .map(|entry| entry.path());
            // hwmon : µW, m°C et Hz.
            let value = |name: &str, unit: f64| {
                hwmon
                    .as_ref()
                    .and_then(|dir| read(&dir.join(name)))
                    .and_then(|v| v.parse::<f64>().ok())
                    .map(|v| v / unit)
            };
            sample.gpu_power_limit = value("power1_cap", 1e6);
            sample.gpu_power_limit_max = value("power1_cap_max", 1e6);
            // power1_average sur les anciennes cartes, power1_input sur les
            // récentes ; temp1 : la température de la carte (edge), comme
            // MangoHud ; freq1 : la fréquence du cœur.
            let round = |v: f64| (v * 10.0).round() / 10.0;
            sample.gpu_power =
                value("power1_average", 1e6).or_else(|| value("power1_input", 1e6)).filter(|w| *w > 0.0).map(round);
            sample.gpu_temp = value("temp1_input", 1e3).map(f64::round);
            sample.gpu_clock = value("freq1_input", 1e6).map(f64::round).filter(|mhz| *mhz > 0.0);
        }
        _ => {}
    }
    sample
}

/// Limite de puissance appliquée, la plus haute acceptée, et les freins
/// actifs de la carte NVIDIA à l'emplacement `slot`.
fn nvidia_power(exec: &dyn Exec, slot: &str) -> Option<(Option<f64>, Option<f64>, Vec<String>)> {
    // clocks_event_reasons : nom actuel ; clocks_throttle_reasons : pilotes
    // plus anciens.
    ["clocks_event_reasons.active", "clocks_throttle_reasons.active"].iter().find_map(|reasons| {
        let output = exec
            .run(
                "nvidia-smi",
                &[
                    format!("--query-gpu=pci.bus_id,enforced.power.limit,power.max_limit,{reasons}"),
                    "--format=csv,noheader,nounits".into(),
                ],
            )
            .ok()
            .filter(|output| output.success())?;
        parse_nvidia_power(&output.stdout, slot)
    })
}

/// « 00000000:01:00.0, 97, 8192 » : la charge de la carte de `slot` (%) et
/// sa mémoire (Mio).
fn parse_nvidia_busy(stdout: &str, slot: &str) -> Option<(f64, Option<f64>)> {
    let tail = slot.split_once(':').map_or(slot, |(_, rest)| rest).to_ascii_lowercase();
    stdout.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        if !fields.first()?.to_ascii_lowercase().ends_with(&tail) {
            return None;
        }
        Some((fields.get(1)?.parse().ok()?, fields.get(2).and_then(|v| v.parse().ok())))
    })
}

/// « 00000000:01:00.0, 80.00, 140.00, 0x0000000000000004 » pour la carte de
/// `slot` (« 0000:01:00.0 »).
fn parse_nvidia_power(stdout: &str, slot: &str) -> Option<(Option<f64>, Option<f64>, Vec<String>)> {
    let tail = slot.split_once(':').map_or(slot, |(_, rest)| rest).to_ascii_lowercase();
    let line = stdout
        .lines()
        .find(|line| line.split(',').next().is_some_and(|bus| bus.trim().to_ascii_lowercase().ends_with(&tail)))?;
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    let watts = |i: usize| fields.get(i).and_then(|v| v.parse::<f64>().ok());
    let mask = fields.get(3).and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok()).unwrap_or(0);
    // Masque de NVML : 0x4 limite de puissance, 0x8 ralentissement matériel,
    // 0x20 et 0x40 chaleur, 0x80 frein de puissance (chargeur, batterie).
    let reasons = [(0x4, "power"), (0x8, "hw-slowdown"), (0x20, "thermal"), (0x40, "thermal"), (0x80, "power-brake")]
        .iter()
        .filter(|(bit, _)| mask & bit != 0)
        .map(|(_, name)| name.to_string())
        .fold(Vec::new(), |mut list: Vec<String>, name| {
            if !list.contains(&name) {
                list.push(name);
            }
            list
        });
    Some((watts(1), watts(2), reasons))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_is_split_between_zram_and_disk() {
        let swaps = "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition\t15728636\t14680064\t100\n/swapfile file\t25165820\t1048576\t-1\n";
        assert_eq!(swap_used(swaps), (14.0, 1.0));
    }
    use crate::exec::FakeExec;

    fn write(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn gpu(vendor: Vendor, slot: &str, boot_vga: bool, integrated: bool, games: bool) -> Gpu {
        Gpu {
            card: "card".into(),
            pci_slot: slot.into(),
            vendor,
            vendor_id: 0,
            device_id: 0,
            name: None,
            driver: None,
            driver_version: None,
            boot_vga,
            integrated,
            games,
            connectors: vec![],
        }
    }

    #[test]
    fn nvidia_brakes_are_read() {
        let stdout = "00000000:01:00.0, 80.00, 140.00, 0x00000000000000A4\n";
        let (limit, max, reasons) = parse_nvidia_power(stdout, "0000:01:00.0").unwrap();
        assert_eq!((limit, max), (Some(80.0), Some(140.0)));
        assert_eq!(reasons, ["power", "thermal", "power-brake"]);
        // Valeur inconnue (« [N/A] ») : rien d'inventé.
        let (limit, _, reasons) = parse_nvidia_power("00000000:01:00.0, [N/A], 140.00, 0x0\n", "0000:01:00.0").unwrap();
        assert_eq!((limit, reasons.len()), (None, 0));
        assert!(parse_nvidia_power(stdout, "0000:02:00.0").is_none());
    }

    #[test]
    fn laptop_on_battery_with_dynamic_boost_off() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path();
        write(sys.join("class/power_supply/ACAD/type"), "Mains\n");
        write(sys.join("class/power_supply/ACAD/online"), "0\n");
        write(sys.join("class/power_supply/BAT1/type"), "Battery\n");
        write(sys.join("firmware/acpi/platform_profile"), "balanced\n");
        write(sys.join("devices/system/cpu/cpu0/cpufreq/energy_performance_preference"), "balance_power\n");
        write(sys.join("class/powercap/intel-rapl:0/constraint_0_name"), "long_term\n");
        write(sys.join("class/powercap/intel-rapl:0/constraint_0_power_limit_uw"), "35000000\n");
        write(sys.join("class/powercap/intel-rapl:0/constraint_1_name"), "short_term\n");
        write(sys.join("class/powercap/intel-rapl:0/constraint_1_power_limit_uw"), "90000000\n");
        write(sys.join("devices/system/cpu/cpu0/thermal_throttle/core_throttle_count"), "3\n");
        write(sys.join("devices/system/cpu/cpu0/thermal_throttle/package_throttle_count"), "10\n");
        write(sys.join("devices/system/cpu/cpu1/thermal_throttle/core_throttle_count"), "2\n");
        let exec = FakeExec::new()
            .on("nvidia-smi", "00000000:01:00.0, 60.00, 140.00, 0x0000000000000084\n")
            .on_args(
                "nvidia-smi",
                &["--query-gpu=pci.bus_id,utilization.gpu,memory.total", "--format=csv,noheader,nounits"],
                crate::exec::Output { status: 0, stdout: "00000000:01:00.0, 97, 8192\n".into(), stderr: String::new() },
            )
            .on("systemctl", "inactive\n");
        let gpus = [
            gpu(Vendor::Intel, "0000:00:02.0", true, true, false),
            gpu(Vendor::Nvidia, "0000:01:00.0", false, false, true),
        ];
        let sample = sample(sys, &exec, &gpus);
        assert_eq!(
            sample,
            Sample {
                on_battery: true,
                platform_profile: Some("balanced".into()),
                cpu_preference: Some("balance_power".into()),
                gpu_power_limit: Some(60.0),
                gpu_power_limit_max: Some(140.0),
                gpu_throttle: vec!["power".into(), "power-brake".into()],
                nvidia_powerd: Some(false),
                through_other_gpu: true,
                cpu_power_limit: Some(35.0),
                cpu_power_limit_short: Some(90.0),
                cpu_throttle_count: Some(15),
                gpu_busy: Some(97.0),
                gpu_vram_total: Some(8.0),
                ..Sample::default()
            }
        );
        // Deux relevés : rien en double, la limite la plus haute gardée.
        let mut context = GameContext::default();
        context.add(&sample);
        context.add(&Sample { on_battery: false, gpu_power_limit: Some(95.0), ..sample.clone() });
        assert_eq!(context.samples, 2);
        assert!(context.on_battery);
        assert_eq!(context.gpu_power_limit, Some(95.0));
        assert_eq!(context.platform_profiles, ["balanced"]);
        // Bridages thermiques comptés depuis le premier relevé.
        context.add(&Sample { cpu_throttle_count: Some(27), ..sample.clone() });
        assert_eq!(context.cpu_thermal_throttles, 12);
        assert_eq!(context.cpu_power_limit, Some(35.0));
        // Branché, PC fixe : jamais « sur batterie ».
        // Chargeur USB-C branché, prise du chargeur d'origine vide.
        write(sys.join("class/power_supply/ucsi-source-psy-USBC000:001/type"), "USB\n");
        write(sys.join("class/power_supply/ucsi-source-psy-USBC000:001/online"), "1\n");
        assert!(!super::sample(sys, &exec, &gpus).on_battery);
        write(sys.join("class/power_supply/ucsi-source-psy-USBC000:001/online"), "0\n");
        assert!(super::sample(sys, &exec, &gpus).on_battery);
        write(sys.join("class/power_supply/ACAD/online"), "1\n");
        assert!(!super::sample(sys, &exec, &gpus).on_battery);
        let desktop = tempfile::tempdir().unwrap();
        assert!(!super::sample(desktop.path(), &FakeExec::new(), &[]).on_battery);
    }

    #[test]
    fn amd_card_is_read_from_its_driver() {
        // RX 9070 XT (card1) à côté de la puce du processeur (card0).
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path();
        let card = sys.join("bus/pci/devices/0000:03:00.0");
        write(card.join("gpu_busy_percent"), "68\n");
        write(card.join("hwmon/hwmon3/power1_cap"), "340000000\n");
        write(card.join("hwmon/hwmon3/power1_cap_max"), "374000000\n");
        write(card.join("hwmon/hwmon3/power1_input"), "251000000\n");
        write(card.join("hwmon/hwmon3/temp1_input"), "61000\n");
        write(card.join("hwmon/hwmon3/freq1_input"), "2910000000\n");
        let gpus =
            [gpu(Vendor::Amd, "0000:7c:00.0", true, true, false), gpu(Vendor::Amd, "0000:03:00.0", false, false, true)];
        let sample = sample(sys, &FakeExec::new(), &gpus);
        assert_eq!(
            (sample.gpu_busy, sample.gpu_power_limit, sample.gpu_power_limit_max),
            (Some(68.0), Some(340.0), Some(374.0))
        );
        assert_eq!((sample.gpu_power, sample.gpu_temp, sample.gpu_clock), (Some(251.0), Some(61.0), Some(2910.0)));
        let mut context = GameContext::default();
        context.add(&sample);
        context.add(&Sample {
            gpu_power: Some(231.0),
            gpu_temp: Some(64.0),
            gpu_clock: Some(2810.0),
            ..sample.clone()
        });
        assert_eq!(
            (context.gpu_power_average, context.gpu_power_peak, context.gpu_temp_peak, context.gpu_clock_average),
            (Some(241.0), Some(251.0), Some(64.0), Some(2860.0))
        );
    }

    #[test]
    fn swap_read_back_is_counted_and_kept_for_a_whole_day() {
        assert_eq!(swap_ins("pgpgout 12\npswpin 4521\npswpout 9000\n"), Some(4521));
        assert_eq!(swap_ins("pgpgin 1\n"), None);
        let mut context = GameContext::default();
        for minute in 0..3000 {
            context.add_swap_in(f64::from(minute), u64::from(minute as u32));
        }
        assert!(context.swap_in.len() <= SWAP_IN_KEPT);
        assert_eq!(context.swap_in.first().unwrap().0, 0.0);
        assert_eq!(context.swap_in.last().unwrap().0, 2999.0);
    }

    #[test]
    fn game_memory_is_read_from_the_process_writing_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("PioneerGame_2026-12-04_12-00-00.csv");
        fs::write(&log, "fps\n").unwrap();
        let proc_dir = dir.path().join("proc");
        let process = |pid: &str, rss: u64, swap: u64, writes: bool| {
            let fd = proc_dir.join(pid).join("fd");
            fs::create_dir_all(&fd).unwrap();
            fs::write(proc_dir.join(pid).join("status"), format!("Name:\tx\nVmRSS:\t{rss} kB\nVmSwap:\t{swap} kB\n"))
                .unwrap();
            std::os::unix::fs::symlink(if writes { &log } else { dir.path() }, fd.join("3")).unwrap();
        };
        process("10", 9_000_000, 0, false);
        process("20", 100_000, 0, true);
        process("30", 11_718_750, 3_906_250, true);
        let game = game_process(&proc_dir, &log).unwrap();
        assert!(game.ends_with("30"));
        let (rss, swap) = game_memory(&game).unwrap();
        assert_eq!(((rss * 10.0).round() / 10.0, swap), (12.0, 4.0));
    }

    #[test]
    fn context_lives_next_to_its_log() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("PioneerGame_2026-10-19_15-38-00.csv");
        fs::write(&log, "fps\n").unwrap();
        assert_eq!(current_log(dir.path()).as_deref(), Some(log.as_path()));
        let context = GameContext { samples: 3, on_battery: true, ..Default::default() };
        save(&log, &context);
        assert_eq!(file_for(&log), dir.path().join("PioneerGame_2026-10-19_15-38-00.context.json"));
        assert_eq!(load(&log), Some(context));
    }

    #[test]
    fn games_card_load_is_read_by_the_service() {
        assert_eq!(
            super::parse_nvidia_busy("00000000:01:00.0, 97, 8192\n00000000:02:00.0, 3, 4096\n", "0000:01:00.0"),
            Some((97.0, Some(8192.0)))
        );
        let mut context = GameContext::default();
        context.add(&Sample { gpu_busy: Some(90.0), ..Sample::default() });
        context.add(&Sample { gpu_busy: Some(80.0), ..Sample::default() });
        context.add(&Sample::default());
        assert_eq!((context.gpu_busy, context.gpu_busy_samples), (Some(85.0), 2));
    }
}
