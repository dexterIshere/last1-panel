//! Parties jouées, d'après les journaux de MangoHud (un fichier CSV par
//! partie : `<programme>_<AAAA-MM-JJ_HH-MM-SS>.csv`, une ligne par mesure).
//! Résumé par partie : images par seconde (moyenne, 1 % les plus lentes),
//! charge du processeur et de la carte, et ce qui limite le jeu. C'est ce
//! qui dit, sur les PC des joueurs, pourquoi un jeu perd des images.

use crate::system::game_context::{self, GameContext};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameSession {
    /// Programme mesuré (exécutable Windows sous Proton : « PioneerGame.exe »).
    pub program: String,
    /// Début de la partie, « AAAA-MM-JJ HH:MM ».
    pub started: String,
    pub minutes: f64,
    pub fps_average: f64,
    /// Images par seconde du 1 % des images les plus lentes (saccades).
    pub fps_one_percent_low: f64,
    pub cpu_load: f64,
    pub gpu_load: f64,
    /// Fréquence moyenne de la carte graphique (MHz).
    pub gpu_clock: f64,
    /// Ce qui limite : « gpu » (carte à fond), « cpu » (carte qui attend),
    /// « cap » (images tenues à un plafond : synchro, limite d'images),
    /// « loading » (presque que du chargement : écran de compilation des
    /// shaders, menus figés), « ? ».
    /// Relu à part du résumé gardé (`summary`).
    #[serde(skip_deserializing)]
    pub limit: &'static str,
    /// Carte qui a dessiné le jeu, d'après MangoHud (en tête de son journal).
    pub gpu_name: Option<String>,
    /// Puissance de la carte (W) : moyenne et la plus haute ; 0 : inconnue.
    pub gpu_power: f64,
    pub gpu_power_max: f64,
    /// Températures les plus hautes (°C) ; 0 : inconnues.
    pub gpu_temp_max: f64,
    pub cpu_temp_max: f64,
    /// Fréquence moyenne du processeur (MHz) et sa puissance moyenne (W) ;
    /// 0 : inconnues.
    pub cpu_mhz: f64,
    pub cpu_power: f64,
    /// Ce qui entourait la partie (secteur, modes de puissance, freins de
    /// la carte…), relevé par le service de la session (game_context.rs).
    pub context: Option<GameContext>,
    /// Le tout en phrases courtes (diagnostic::session_details), pour
    /// l'interface.
    pub details: Vec<String>,
    /// La partie au fil du temps (60 points au plus), pour la courbe.
    pub timeline: Vec<Point>,
    /// Saccades : images (MangoHud les note toutes) qui ont pris plus de
    /// 50 ms, plus de 100 ms, et les minutes des plus longues (20 au plus).
    pub spikes_50: u32,
    pub spikes_100: u32,
    /// Images qui ont pris de 25 à 50 ms (le jeu tombe sous 40 i/s
    /// sans pic isolé), et le 0,1 % des images les plus lentes (i/s).
    pub frames_25_50: u32,
    pub fps_point_one_low: f64,
    pub spike_minutes: Vec<f64>,
    /// Mémoire de la carte, mémoire vive et échange (zram compris) les plus
    /// hautes pendant la partie (Go ; 0 : inconnues).
    pub vram_max: f64,
    pub ram_max: f64,
    pub swap_max: f64,
    /// Génération d'images au-dessus de la mesure (Lossless Scaling) : images
    /// par seconde moyennes inconnues (0, aussi dans la courbe), 1 % bas des
    /// vraies images.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generated_frames: bool,
}

/// Un moment de la partie : moyenne d'une tranche du journal.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Point {
    /// Minutes depuis le début.
    pub minute: f64,
    pub fps: f64,
    /// 1 % des images les plus lentes de la tranche.
    pub fps_low: f64,
    pub cpu_load: f64,
    pub gpu_load: f64,
    /// Mémoire au plus haut dans la tranche (Go ; 0 : inconnue) : vive,
    /// échange (zram compris), celle du jeu, celle de la carte. Ce qui dit,
    /// sur une longue partie, si le jeu ralentit parce que la mémoire se
    /// remplit.
    pub ram_used: f64,
    pub swap_used: f64,
    pub game_rss: f64,
    /// Mémoire du jeu partie dans l'échange (Go), relevée par le service.
    pub game_swap: f64,
    pub vram_used: f64,
    /// Moyennes de la tranche (MHz, °C ; 0 : inconnues).
    pub gpu_clock: f64,
    pub gpu_temp: f64,
    pub cpu_mhz: f64,
    pub cpu_temp: f64,
    /// Images de plus de 50 ms pendant le jeu dans la tranche.
    #[serde(rename = "spikes50")]
    pub spikes_50: u32,
    /// Pages relues depuis l'échange pendant la tranche (/proc/vmstat,
    /// pswpin, relevé chaque minute par le service) : le jeu attend alors
    /// le disque ou la décompression.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swap_in: Option<u64>,
}

/// Le journal découpé en tranches égales (10 s au moins).
/// `generated` : génération d'images au-dessus de la mesure, images par
/// seconde inconnues (0), le 1 % bas seul. `played` : lignes de jeu (ni
/// chargement ni menu), pour les saccades.
fn timeline(rows: &[Row], played: &[bool], elapsed_ns: f64, generated: bool) -> Vec<Point> {
    if elapsed_ns <= 0.0 || rows.iter().all(|row| row.at.is_none()) {
        return Vec::new();
    }
    let width = (elapsed_ns / 60.0).max(10e9);
    let count = (elapsed_ns / width).ceil().max(1.0) as usize;
    let mut slices: Vec<Vec<&Row>> = vec![Vec::new(); count];
    let mut spikes = vec![0u32; count];
    for (row, played) in rows.iter().zip(played) {
        if let Some(at) = row.at {
            let i = ((at / width) as usize).min(count - 1);
            slices[i].push(row);
            spikes[i] += u32::from(*played && row.frametime > 50.0);
        }
    }
    let round = |v: f64| (v * 10.0).round() / 10.0;
    let mean = |v: &[f64]| if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 };
    slices
        .iter()
        .enumerate()
        .filter(|(_, slice)| !slice.is_empty())
        .map(|(i, slice)| {
            let mut frametimes: Vec<f64> = slice.iter().map(|row| row.frametime).collect();
            frametimes.sort_by(f64::total_cmp);
            let p99 = frametimes[((frametimes.len() as f64 * 0.99) as usize).min(frametimes.len() - 1)];
            let average =
                |f: fn(&Row) -> Option<f64>| round(mean(&slice.iter().filter_map(|row| f(row)).collect::<Vec<_>>()));
            let peak = |f: fn(&Row) -> Option<f64>| round(slice.iter().filter_map(|row| f(row)).fold(0.0, f64::max));
            Point {
                minute: round((i as f64 + 0.5) * width / 60e9),
                // Comme la moyenne de la partie : images comptées sur le temps
                // écoulé. La moyenne des i/s instantanés s'envole dès que des
                // images collées (Lossless Scaling) tombent dans les relevés.
                fps: if generated {
                    0.0
                } else {
                    round(1000.0 * frametimes.len() as f64 / frametimes.iter().sum::<f64>())
                },
                fps_low: round(1000.0 / p99),
                cpu_load: round(mean(&slice.iter().filter_map(|row| row.cpu).collect::<Vec<_>>())),
                gpu_load: round(mean(&slice.iter().filter_map(|row| row.gpu).collect::<Vec<_>>())),
                ram_used: peak(|row| row.ram),
                swap_used: peak(|row| row.swap),
                game_rss: peak(|row| row.rss),
                game_swap: 0.0,
                vram_used: peak(|row| row.vram),
                gpu_clock: average(|row| row.clock).round(),
                gpu_temp: average(|row| row.gpu_temp),
                cpu_mhz: average(|row| row.cpu_mhz).round(),
                cpu_temp: average(|row| row.cpu_temp),
                spikes_50: spikes[i],
                swap_in: None,
            }
        })
        .collect()
}

/// Mémoire du jeu relevée chaque minute par le service (minute, vive,
/// échange), au milieu de chaque tranche : entre deux relevés, ou le plus
/// proche à moins d'une minute.
fn add_game_memory(timeline: &mut [Point], samples: &[(f64, f64, f64)]) {
    let (Some(first), Some(last)) = (samples.first(), samples.last()) else { return };
    for point in timeline {
        let minute = point.minute;
        if minute < first.0 - 1.0 || minute > last.0 + 1.0 {
            continue;
        }
        let next = samples.partition_point(|s| s.0 < minute).min(samples.len() - 1);
        let after = samples[next];
        let before = samples[next.saturating_sub(1)];
        let part = if after.0 > before.0 { ((minute - before.0) / (after.0 - before.0)).clamp(0.0, 1.0) } else { 1.0 };
        let mix = |a: f64, b: f64| ((a + (b - a) * part) * 10.0).round() / 10.0;
        point.game_rss = mix(before.1, after.1);
        point.game_swap = mix(before.2, after.2);
    }
}

/// Pages relues depuis l'échange dans chaque tranche de la courbe, d'après
/// le compteur relevé chaque minute par le service (minute, pswpin) ; rien
/// pour une tranche couverte à moins de moitié par les relevés.
fn add_swap_in(timeline: &mut [Point], minutes: f64, counter: &[(f64, u64)]) {
    let (Some(first), Some(last)) = (counter.first(), counter.last()) else { return };
    if counter.len() < 2 {
        return;
    }
    // Valeur du compteur à une minute donnée, entre deux relevés.
    let at = |minute: f64| -> f64 {
        let next = counter.partition_point(|(m, _)| *m < minute).clamp(1, counter.len() - 1);
        let ((m0, v0), (m1, v1)) = (counter[next - 1], counter[next]);
        let (v0, v1) = (v0 as f64, v1.max(v0) as f64);
        if m1 > m0 { v0 + (v1 - v0) * ((minute - m0) / (m1 - m0)).clamp(0.0, 1.0) } else { v1 }
    };
    let width = (minutes / 60.0).max(10.0 / 60.0);
    for point in timeline {
        let start = (point.minute - width / 2.0).max(first.0);
        let end = (point.minute + width / 2.0).min(last.0);
        if end - start >= width / 2.0 {
            point.swap_in = Some((at(end) - at(start)).max(0.0).round() as u64);
        }
    }
}

/// Les `count` dernières parties d'au moins une minute, de la plus récente à
/// la plus ancienne.
pub fn recent(dir: &Path, count: usize) -> Vec<GameSession> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "csv")
                && !path.file_name().is_some_and(|n| n.to_string_lossy().ends_with("_summary.csv"))
        })
        .collect();
    // Le nom finit par la date : l'ordre des noms (à date égale) suffit.
    files.sort_by_key(|path| std::cmp::Reverse(date_of(path).unwrap_or_default()));
    files
        .iter()
        .filter_map(|path| {
            let mut session = summary(path)?;
            session.context = game_context::load(path);
            // MangoHud n'a pas lu la carte (0 %, 600 MHz, 33 W sur une RX 9070
            // en plein jeu) : ce que le service a lu au pilote, ou rien.
            if session.limit == "?"
                && let Some(c) = &session.context
            {
                if let Some(busy) = c.gpu_busy {
                    session.limit = if busy >= 80.0 { "gpu" } else { "cpu" };
                    session.gpu_load = (busy * 10.0).round() / 10.0;
                }
                session.gpu_clock = c.gpu_clock_average.map(f64::round).unwrap_or(0.0);
                session.gpu_power = c.gpu_power_average.map(|w| (w * 10.0).round() / 10.0).unwrap_or(0.0);
                session.gpu_power_max = c.gpu_power_peak.unwrap_or(0.0);
                session.gpu_temp_max = c.gpu_temp_peak.unwrap_or(0.0);
            }
            if let Some(c) = &session.context {
                add_swap_in(&mut session.timeline, session.minutes, &c.swap_in);
                add_game_memory(&mut session.timeline, &c.game_memory);
            }
            Some(session)
        })
        .filter(|session| session.minutes >= 1.0)
        .take(count)
        .collect()
}

/// Résumé d'un journal, gardé à côté (`.session.json`) une fois la partie
/// finie : MangoHud note chaque image, une centaine de Mo par heure de jeu
/// à 250 i/s, à ne pas relire à chaque ouverture du panneau. Un journal
/// plus récent que son résumé (partie en cours) est relu.
fn summary(path: &Path) -> Option<GameSession> {
    let cache = path.with_extension("session.json");
    let modified = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    if let (Some(log), Some(saved)) = (modified(path), modified(&cache))
        && saved >= log
        && let Some(saved) =
            fs::read_to_string(&cache).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        && let Some(limit) = saved.get("limit").and_then(|l| l.as_str()).map(limit_of)
        && let Ok(mut session) = serde_json::from_value::<GameSession>(saved)
    {
        session.limit = limit;
        return Some(session);
    }
    let name = path.file_stem()?.to_string_lossy().into_owned();
    let session = summarize(&name, &fs::read_to_string(path).ok()?)?;
    // Partie finie depuis une minute (le journal ne bouge plus) : résumé gardé.
    let idle = modified(path).and_then(|m| m.elapsed().ok()).is_some_and(|age| age.as_secs() >= 60);
    if idle && let Ok(text) = serde_json::to_string(&session) {
        let _ = fs::write(&cache, text);
    }
    Some(session)
}

fn limit_of(limit: &str) -> &'static str {
    match limit {
        "gpu" => "gpu",
        "cpu" => "cpu",
        "cap" => "cap",
        "loading" => "loading",
        _ => "?",
    }
}

/// Place gardée pour les journaux : 2 Go (une vingtaine d'heures de jeu à
/// 250 i/s), le plus récent toujours.
const LOGS_BUDGET: u64 = 2 << 30;

/// Garde les `keep` derniers journaux (et leurs résumés) dans la place
/// prévue : MangoHud en écrit un par partie, une image par ligne.
pub fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut logs: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "csv")
                && !path.file_name().is_some_and(|n| n.to_string_lossy().ends_with("_summary.csv"))
        })
        .collect();
    logs.sort_by_key(|path| std::cmp::Reverse(date_of(path).unwrap_or_default()));
    let mut used = 0u64;
    for (i, old) in logs.iter().enumerate() {
        used += fs::metadata(old).map(|m| m.len()).unwrap_or(0);
        if i == 0 || (i < keep && used <= LOGS_BUDGET) {
            continue;
        }
        let _ = fs::remove_file(old);
        let _ = fs::remove_file(old.with_extension("session.json"));
        let _ = fs::remove_file(game_context::file_for(old));
        let _ = fs::remove_file(old.with_file_name(format!(
            "{}_summary.csv",
            old.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        )));
    }
}

fn date_of(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    // « Jeu_2026-10-18_21-04-33 » : les 19 derniers caractères.
    stem.len().checked_sub(19).map(|start| stem[start..].to_string())
}

/// Une ligne du journal de MangoHud.
struct Row {
    /// Depuis le début du journal (ns).
    at: Option<f64>,
    fps: f64,
    frametime: f64,
    cpu: Option<f64>,
    gpu: Option<f64>,
    clock: Option<f64>,
    gpu_power: Option<f64>,
    cpu_power: Option<f64>,
    gpu_temp: Option<f64>,
    cpu_temp: Option<f64>,
    cpu_mhz: Option<f64>,
    vram: Option<f64>,
    ram: Option<f64>,
    swap: Option<f64>,
    /// Mémoire du jeu (Go).
    rss: Option<f64>,
}

impl Row {
    /// Pas du jeu : moins de 15 images par seconde (chargement, écran de
    /// compilation des shaders, jeu en pause ou en arrière-plan).
    fn loading(&self) -> bool {
        self.fps < 15.0
    }
}

/// Menus et salons tenus à un plafond (30 ou 60 i/s, ARC Raiders) : au
/// moins 2 s (3 relevés sans horodatage) d'images collées à la même cadence
/// (±2 %), 65 i/s au plus, processeur peu chargé (la carte non : une RX 9070
/// XT se dit occupée à 30 i/s dans le salon, fréquence au plus bas). Pas du jeu : ils
/// tireraient le 1 % bas vers le plafond et feraient croire le processeur en
/// cause.
fn menus(rows: &[Row]) -> Vec<bool> {
    let idle = |row: &Row| row.fps <= 65.0 && row.cpu.is_none_or(|c| c < 25.0);
    let long = |run: &[Row]| match (run.first().and_then(|r| r.at), run.last().and_then(|r| r.at)) {
        (Some(start), Some(end)) => end - start >= 2e9 && run.len() >= 3,
        _ => run.len() >= 3,
    };
    let mut menu = vec![false; rows.len()];
    let mut start = 0;
    while start < rows.len() {
        let mut end = start;
        if idle(&rows[start]) {
            let base = rows[start].fps;
            while end < rows.len() && idle(&rows[end]) && (rows[end].fps - base).abs() <= base * 0.02 {
                end += 1;
            }
            if long(&rows[start..end]) {
                menu[start..end].fill(true);
            }
        }
        start = end.max(start + 1);
    }
    menu
}

/// Résumé d'un journal ; `name` : son nom sans « .csv ».
pub fn summarize(name: &str, text: &str) -> Option<GameSession> {
    // En tête : « os,cpu,gpu,… » puis ses valeurs : la carte qui a dessiné.
    let mut lines = text.lines();
    let mut gpu_name = None;
    let mut previous: Option<&str> = None;
    let header: Vec<&str> = loop {
        let line = lines.next()?;
        if line.starts_with("fps,") {
            break line.split(',').collect();
        }
        if let Some(names) = previous.filter(|p| p.starts_with("os,")) {
            let position = names.split(',').position(|name| name.trim() == "gpu");
            gpu_name = position
                .and_then(|i| line.split(',').nth(i))
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty());
        }
        previous = Some(line);
    };
    let column = |key: &str| header.iter().position(|h| h.trim() == key);
    let (fps_col, frametime_col) = (column("fps")?, column("frametime")?);
    let (cpu_col, gpu_col, clock_col, elapsed_col) =
        (column("cpu_load"), column("gpu_load"), column("gpu_core_clock"), column("elapsed"));

    let mut rows: Vec<Row> = Vec::new();
    let mut elapsed_ns = 0.0_f64;
    for line in lines {
        let values: Vec<f64> = line.split(',').map(|v| v.trim().parse().unwrap_or(f64::NAN)).collect();
        let at = |col: Option<usize>| col.and_then(|c| values.get(c).copied()).filter(|v| v.is_finite());
        let (Some(fps), Some(frametime)) = (at(Some(fps_col)), at(Some(frametime_col))) else { continue };
        if fps <= 0.0 || frametime <= 0.0 {
            continue;
        }
        // 0 : valeur que MangoHud n'a pas pu lire.
        let known = |col: Option<usize>| at(col).filter(|v| *v > 0.0);
        rows.push(Row {
            at: at(elapsed_col),
            fps,
            frametime,
            cpu: at(cpu_col),
            gpu: at(gpu_col),
            clock: at(clock_col),
            gpu_power: known(column("gpu_power")),
            cpu_power: known(column("cpu_power")),
            gpu_temp: known(column("gpu_temp")),
            cpu_temp: known(column("cpu_temp")),
            cpu_mhz: known(column("cpu_mhz")),
            vram: known(column("gpu_vram_used")),
            ram: known(column("ram_used")),
            swap: at(column("swap_used")),
            rss: known(column("process_rss")),
        });
        if let Some(e) = at(elapsed_col) {
            elapsed_ns = elapsed_ns.max(e);
        }
    }
    if rows.is_empty() {
        return None;
    }
    // Génération d'images au-dessus de MangoHud (Lossless Scaling, lsfg-vk) :
    // les images inventées sont présentées en rafale, collées à la vraie
    // (0,2 ms), et le relevé toutes les 100 ms tombe presque toujours sur
    // elles : « 5000 i/s » à chaque ligne chez un testeur, moyenne à 1670
    // pour 1 % bas à 61. Plus de la moitié des relevés sous 1 ms (plus de
    // 1000 i/s, aucun vrai jeu ne tient ça une partie entière) et des vraies
    // images à côté : seules ces dernières sont gardées. Les écarts entre
    // images inventées vont pourtant jusqu'à plusieurs ms (moyenne restée à
    // 195, courbe à 550 chez le même testeur) : le relevé ne dit pas combien
    // d'images sont vraies. Moyenne et courbe inconnues (0) ; le 1 % bas,
    // les plus longs écarts, ne vient que des vraies.
    let generated = rows.iter().filter(|row| row.frametime < GENERATED_MS).count();
    let generated_frames = generated * 2 > rows.len() && rows.len() - generated >= 10;
    if generated_frames {
        rows.retain(|row| row.frametime >= GENERATED_MS);
    }
    // Le chargement et les menus sont comptés à part : la partie, c'est le
    // reste ; s'il n'y a presque que ça, la partie n'en est pas une.
    let menu = menus(&rows);
    let skipped = |i: usize| rows[i].loading() || menu[i];
    let playing = (0..rows.len()).filter(|i| !skipped(*i)).count();
    let mostly_loading = playing * 10 < rows.len();
    // Menus tenus à leur plafond, pas des images figées à 1 i/s (jeu en
    // arrière-plan ou en pause) : celles-là ne sont qu'un « loading ».
    let mostly_menus =
        mostly_loading && (0..rows.len()).filter(|i| menu[*i] && !rows[*i].loading()).count() * 2 >= rows.len();
    let used: Vec<&Row> = (0..rows.len()).filter(|i| mostly_loading || !skipped(*i)).map(|i| &rows[i]).collect();
    // À-coups : seulement pendant le jeu, jamais dans un chargement ni un menu.
    let played: Vec<&Row> = (0..rows.len()).filter(|i| !skipped(*i)).map(|i| &rows[i]).collect();
    let fps: Vec<f64> = used.iter().map(|row| row.fps).collect();
    let mut frametimes: Vec<f64> = used.iter().map(|row| row.frametime).collect();
    let cpu: Vec<f64> = used.iter().filter_map(|row| row.cpu).collect();
    let gpu: Vec<f64> = used.iter().filter_map(|row| row.gpu).collect();
    let clock: Vec<f64> = used.iter().filter_map(|row| row.clock).collect();
    let gpu_power: Vec<f64> = used.iter().filter_map(|row| row.gpu_power).collect();
    let cpu_mhz: Vec<f64> = used.iter().filter_map(|row| row.cpu_mhz).collect();
    let highest = |values: Vec<f64>| values.into_iter().fold(0.0_f64, f64::max);
    let mean = |v: &[f64]| if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 };
    // 1 % les plus lentes : le temps d'image au 99e centile.
    frametimes.sort_by(f64::total_cmp);
    let p99 = frametimes[((frametimes.len() as f64 * 0.99) as usize).min(frametimes.len() - 1)];
    let gpu_load = mean(&gpu);
    // Carte à fond (85 % et plus : NVIDIA ne dépasse guère 95 %) la moitié
    // du temps de jeu au moins : c'est elle qui limite. Une moyenne serait
    // tirée vers le bas par les menus et les chargements.
    let gpu_bound = gpu.iter().filter(|load| **load >= 85.0).count();
    // Images tenues à un plafond (synchro verticale, limite d'images, VRR à
    // la fréquence de l'écran) : presque toutes à la même cadence, la carte
    // n'étant pas à fond. Ni le processeur ni la carte ne limitent alors.
    let mut sorted = fps.clone();
    sorted.sort_by(f64::total_cmp);
    let at = |q: f64| sorted[((sorted.len() as f64 * q) as usize).min(sorted.len() - 1)];
    let capped = sorted.len() >= 10 && at(0.9) > 0.0 && at(0.1) / at(0.9) >= 0.92;
    // Carte à 0 % avec des dizaines d'images par seconde : MangoHud ne la lit
    // pas (carte trop récente pour lui, ou une autre carte) ; pas de limite
    // devinée.
    let unread = gpu_load < 5.0 && mean(&fps) > 30.0;
    let limit = if !mostly_menus && (gpu.is_empty() || (unread && !mostly_loading)) {
        "?"
    } else if mostly_menus {
        "cap"
    } else if mostly_loading {
        "loading"
    } else if gpu_bound * 2 >= gpu.len() || gpu_load >= 80.0 {
        "gpu"
    } else if capped {
        "cap"
    } else {
        "cpu"
    };
    let (program, started) = match name.len().checked_sub(20).filter(|i| name.as_bytes().get(*i) == Some(&b'_')) {
        Some(i) => {
            let date = &name[i + 1..];
            (name[..i].to_string(), format!("{} {}", &date[..10], date[11..16].replace('-', ":")))
        }
        None => (name.to_string(), String::new()),
    };
    let round = |v: f64| (v * 10.0).round() / 10.0;
    // Saccades pendant le jeu (pas les chargements).
    let spikes = |ms: f64| played.iter().filter(|row| row.frametime > ms).count() as u32;
    let mut spike_minutes: Vec<f64> = played
        .iter()
        .filter(|row| row.frametime > 100.0)
        .filter_map(|row| row.at)
        .map(|at| (at / 6e9).round() / 10.0)
        .collect();
    spike_minutes.dedup();
    spike_minutes.truncate(20);
    let peak = |f: fn(&Row) -> Option<f64>| round(used.iter().filter_map(|row| f(row)).fold(0.0_f64, f64::max));
    let p999 = frametimes[((frametimes.len() as f64 * 0.999) as usize).min(frametimes.len() - 1)];
    Some(GameSession {
        frames_25_50: played.iter().filter(|row| (25.0..50.0).contains(&row.frametime)).count() as u32,
        fps_point_one_low: round(1000.0 / p999),
        spikes_50: spikes(50.0),
        spikes_100: spikes(100.0),
        spike_minutes,
        vram_max: peak(|row| row.vram),
        ram_max: peak(|row| row.ram),
        swap_max: peak(|row| row.swap),
        program,
        started,
        minutes: round(elapsed_ns / 60e9),
        // Images présentées divisées par le temps (moyenne harmonique), pas la
        // moyenne des « fps » de chaque ligne : une génération d'images
        // au-dessus de MangoHud (Lossless Scaling, lsfg-vk) présente des
        // images collées à la vraie, des milliers d'« i/s » instantanées qui
        // tiraient la moyenne à 6000 chez un testeur (1 % bas : 70).
        fps_average: if generated_frames { 0.0 } else { round(average_fps(&used)) },
        generated_frames,
        fps_one_percent_low: round(1000.0 / p99),
        cpu_load: round(mean(&cpu)),
        gpu_load: round(gpu_load),
        gpu_clock: mean(&clock).round(),
        limit,
        gpu_name,
        gpu_power: round(mean(&gpu_power)),
        gpu_power_max: round(highest(gpu_power.clone())),
        gpu_temp_max: highest(used.iter().filter_map(|row| row.gpu_temp).collect()),
        cpu_temp_max: highest(used.iter().filter_map(|row| row.cpu_temp).collect()),
        cpu_mhz: mean(&cpu_mhz).round(),
        cpu_power: round(mean(&used.iter().filter_map(|row| row.cpu_power).collect::<Vec<f64>>())),
        context: None,
        details: Vec::new(),
        timeline: timeline(
            &rows,
            &(0..rows.len()).map(|i| !skipped(i)).collect::<Vec<_>>(),
            elapsed_ns,
            generated_frames,
        ),
    })
}

/// Écart sous lequel une image vient d'une génération d'images (plus de
/// 1000 i/s).
const GENERATED_MS: f64 = 1.0;

/// Images par seconde moyennes : le nombre d'images sur leur temps total.
fn average_fps(rows: &[&Row]) -> f64 {
    let total_ms: f64 = rows.iter().map(|row| row.frametime).sum();
    if total_ms > 0.0 { 1000.0 * rows.len() as f64 / total_ms } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(rows: &[(f64, f64, f64, f64, u64)]) -> String {
        let mut text = String::from(
            "os,cpu,gpu,ram,kernel,driver,cpuscheduler\nArch Linux,AMD Ryzen 7 7800X3D,GeForce RTX 4070,32 GB,6.17,595.58,\n\
             fps,frametime,cpu_load,cpu_power,gpu_load,cpu_temp,gpu_temp,gpu_core_clock,gpu_mem_clock,gpu_vram_used,gpu_power,ram_used,swap_used,process_rss,cpu_mhz,elapsed\n",
        );
        for (fps, frametime, cpu, gpu, elapsed) in rows {
            text.push_str(&format!(
                "{fps},{frametime},{cpu},65,{gpu},70,66,2610,10501,7.1,180,14.2,0,6.3,5100,{elapsed}\n"
            ));
        }
        text
    }

    #[test]
    fn cpu_bound_game_is_recognised() {
        // Deux minutes : la carte n'est qu'à 60 %, le processeur limite.
        // Cadence qui varie (la carte attend un processeur plus ou moins
        // chargé) : pas un plafond.
        let mut rows: Vec<(f64, f64, f64, f64, u64)> = (0..99)
            .map(|i| {
                let fps = if i % 2 == 0 { 50.0 } else { 70.0 };
                (fps, 1000.0 / fps, 45.0, 60.0, (i as u64 + 1) * 1_200_000_000)
            })
            .collect();
        rows.push((20.0, 50.0, 45.0, 60.0, 120_000_000_000));
        let session = summarize("PioneerGame.exe_2026-10-18_21-04-33", &log(&rows)).unwrap();
        assert_eq!(session.program, "PioneerGame.exe");
        assert_eq!(session.started, "2026-10-18 21:04");
        assert_eq!(session.minutes, 2.0);
        // 119 images à 60 i/s et une à 20 : 120 images en 2,03 s.
        assert_eq!(session.fps_average, 57.1);
        assert_eq!(session.fps_one_percent_low, 20.0);
        assert_eq!((session.cpu_load, session.gpu_load, session.gpu_clock), (45.0, 60.0, 2610.0));
        assert_eq!(session.limit, "cpu");
        // Ce que MangoHud mesure aussi : la carte qui a dessiné, sa puissance,
        // les températures, la fréquence du processeur.
        assert_eq!(session.gpu_name.as_deref(), Some("GeForce RTX 4070"));
        assert_eq!((session.gpu_power, session.gpu_power_max), (180.0, 180.0));
        assert_eq!((session.gpu_temp_max, session.cpu_temp_max, session.cpu_mhz), (66.0, 70.0, 5100.0));
        // Au fil de la partie : une tranche de 10 s par point, la saccade de
        // la fin dans la dernière.
        assert_eq!(session.timeline.len(), 12);
        assert_eq!(
            session.timeline[0],
            Point {
                minute: 0.1,
                fps: 58.3,
                fps_low: 50.0,
                cpu_load: 45.0,
                gpu_load: 60.0,
                ram_used: 14.2,
                swap_used: 0.0,
                game_rss: 6.3,
                game_swap: 0.0,
                vram_used: 7.1,
                gpu_clock: 2610.0,
                gpu_temp: 66.0,
                cpu_mhz: 5100.0,
                cpu_temp: 70.0,
                spikes_50: 0,
                swap_in: None,
            }
        );
        assert_eq!(session.timeline[11].fps_low, 20.0);
        // La dernière image (50 ms tout juste) n'est pas une saccade de plus
        // de 50 ms.
        assert_eq!(session.timeline.iter().map(|p| p.spikes_50).sum::<u32>(), 0);
    }

    #[test]
    fn card_at_full_load_most_of_the_game_is_the_limit() {
        // ARC Raiders sur RTX 2060 : menus à 250 i/s, chargements à 1 i/s,
        // et le jeu à 60-80 i/s, carte entre 86 et 94 % : la moyenne de la
        // carte (sous 90 %) ne doit pas faire dire « processeur ».
        let rows: Vec<(f64, f64, f64, f64, u64)> = (0..200)
            .map(|i| {
                let (fps, gpu) = match i {
                    0..20 => (250.0, 50.0),
                    20..40 => (1.0, 12.0),
                    _ => (60.0 + (i % 20) as f64, 86.0 + (i % 9) as f64),
                };
                (fps, 1000.0 / fps, 60.0, gpu, (i as u64 + 1) * 1_000_000_000)
            })
            .collect();
        let session = summarize("PioneerGame_2026-10-21_10-54-00", &log(&rows)).unwrap();
        assert_eq!(session.limit, "gpu");
        // Les chargements à 1 i/s ne font pas le 1 % bas.
        assert!(session.fps_one_percent_low > 50.0, "{}", session.fps_one_percent_low);
    }

    #[test]
    fn card_read_at_zero_is_not_a_cpu_limit() {
        // RX 9070 XT que MangoHud ne lit pas : 0 % à 250 i/s.
        let rows: Vec<(f64, f64, f64, f64, u64)> = (0..100)
            .map(|i| {
                let fps = 200.0 + (i % 7) as f64 * 15.0;
                (fps, 1000.0 / fps, 40.0, 0.0, (i as u64 + 1) * 1_200_000_000)
            })
            .collect();
        assert_eq!(summarize("PioneerGame_2026-10-22_20-58-00", &log(&rows)).unwrap().limit, "?");
    }

    #[test]
    fn frame_cap_is_not_a_cpu_limit() {
        // 144 images/s tenues (synchro de l'écran) avec la carte à 70 %.
        let rows: Vec<(f64, f64, f64, f64, u64)> =
            (0..100).map(|i| (143.0 + (i % 3) as f64, 6.9, 40.0, 70.0, (i as u64 + 1) * 1_200_000_000)).collect();
        assert_eq!(summarize("Game.exe_2026-10-18_21-04-33", &log(&rows)).unwrap().limit, "cap");
    }

    #[test]
    fn capped_menus_are_set_apart() {
        // ARC Raiders : 16 min de salon à 30 i/s pile, processeur à 10 %,
        // puis 18 min de jeu entre 157 et 245 i/s, puis le salon encore.
        // Carte « occupée » à 30 i/s (RX 9070 XT, fréquence au plus bas).
        let lobby = |from: u64| (0..960).map(move |i| (30.0, 33.3, 10.0, 85.0, (from + i) * 1_000_000_000));
        let mut rows: Vec<(f64, f64, f64, f64, u64)> = lobby(1).collect();
        rows.extend((0..1080).map(|i| (157.0 + (i % 9) as f64 * 11.0, 5.0, 45.0, 99.0, (961 + i) * 1_000_000_000)));
        rows.extend(lobby(2041).take(180));
        let session = summarize("PioneerGame.exe_2026-10-26_22-54-00", &log(&rows)).unwrap();
        assert_eq!(session.limit, "gpu");
        assert!(session.fps_one_percent_low > 150.0, "{}", session.fps_one_percent_low);
        assert_eq!(session.frames_25_50, 0);
        // Rien que le salon : plafond, pas processeur.
        let only: Vec<_> = lobby(1).collect();
        assert_eq!(summarize("PioneerGame.exe_2026-10-26_22-54-00", &log(&only)).unwrap().limit, "cap");
        // Un jeu à 60 i/s tenus, processeur bien chargé : du jeu.
        let busy: Vec<_> = (0..300).map(|i| (60.0, 16.6, 60.0, 70.0, (i + 1) * 1_000_000_000)).collect();
        assert_eq!(summarize("Game.exe_2026-10-26_22-54-00", &log(&busy)).unwrap().fps_average, 60.2);
    }

    #[test]
    fn game_left_in_the_background_counts_nothing() {
        // 47 min à 1 i/s, processeur et carte au repos : pas une partie.
        let idle: Vec<_> = (0..2820).map(|i| (1.0, 1000.0, 15.0, 10.0, (i + 1) * 1_000_000_000)).collect();
        let session = summarize("PioneerGame.exe_2026-10-27_10-59-00", &log(&idle)).unwrap();
        assert_eq!(session.limit, "loading");
        assert_eq!((session.spikes_50, session.spikes_100, session.frames_25_50), (0, 0, 0));
        assert!(session.spike_minutes.is_empty());
    }

    #[test]
    fn loading_screens_are_set_apart() {
        // Six minutes d'écran « compilation des shaders » : 6 i/s, carte à 12 %.
        let compiling: Vec<(f64, f64, f64, f64, u64)> =
            (1..=360).map(|i| (6.0, 166.0, 47.0, 12.0, i * 1_000_000_000)).collect();
        let session = summarize("PioneerGame_2026-10-19_15-38-00", &log(&compiling)).unwrap();
        assert_eq!((session.limit, session.fps_average), ("loading", 6.0));
        // Puis vingt minutes de jeu : la partie, sans le chargement.
        let mut game = compiling.clone();
        game.extend((1..=1200).map(|i| (90.0, 11.1, 40.0, 98.0, (360 + i) * 1_000_000_000)));
        let session = summarize("PioneerGame_2026-10-19_15-38-00", &log(&game)).unwrap();
        assert_eq!((session.limit, session.fps_average, session.gpu_load), ("gpu", 90.1, 98.0));
        assert_eq!(session.minutes, 26.0);
    }

    #[test]
    fn recent_sessions_newest_first_short_ones_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let rows = |gpu: f64, minutes: u64| -> Vec<(f64, f64, f64, f64, u64)> {
            (1..=10).map(|i| (140.0, 7.1, 30.0, gpu, i * minutes * 6_000_000_000)).collect()
        };
        fs::write(dir.path().join("Game.exe_2026-10-17_20-00-00.csv"), log(&rows(97.0, 5))).unwrap();
        fs::write(dir.path().join("Game.exe_2026-10-18_20-00-00.csv"), log(&rows(97.0, 3))).unwrap();
        // Moins d'une minute : écarté ; résumé de MangoHud : ignoré.
        fs::write(dir.path().join("Menu.exe_2026-10-18_21-00-00.csv"), log(&rows(50.0, 0))).unwrap();
        fs::write(dir.path().join("Game.exe_2026-10-18_20-00-00_summary.csv"), "fps\n1\n").unwrap();
        let sessions = recent(dir.path(), 5);
        let dates: Vec<&str> = sessions.iter().map(|s| s.started.as_str()).collect();
        assert_eq!(dates, ["2026-10-18 20:00", "2026-10-17 20:00"]);
        assert!(sessions.iter().all(|s| s.limit == "gpu"));
        assert!(recent(&dir.path().join("absent"), 5).is_empty());

        // Les plus anciens journaux partent, avec leur résumé.
        prune(dir.path(), 2);
        assert!(!dir.path().join("Game.exe_2026-10-17_20-00-00.csv").exists());
        assert!(dir.path().join("Game.exe_2026-10-18_20-00-00.csv").exists());
        assert!(dir.path().join("Game.exe_2026-10-18_20-00-00_summary.csv").exists());
    }

    #[test]
    fn unreadable_logs_are_skipped() {
        assert_eq!(summarize("x", "pas un journal"), None);
        assert_eq!(summarize("x", "fps,frametime\n0,0\n"), None);
    }

    #[test]
    fn generated_frames_above_mangohud_leave_the_average_unknown() {
        // Lossless Scaling (lsfg-vk) au-dessus de MangoHud : le relevé tombe
        // presque toujours sur une image inventée collée à la vraie (0,2 ms),
        // parfois sur une inventée à 3 ms, rarement sur une vraie (25 ms).
        let rows: Vec<_> = (0..2000)
            .map(|i| {
                let (fps, frametime) = match i % 40 {
                    0 => (40.0, 25.0),
                    1..=4 => (333.0, 3.0),
                    _ => (5000.0, 0.2),
                };
                (fps, frametime, 50.0, 70.0, (i + 1) * 100_000_000)
            })
            .collect();
        let session = summarize("PioneerGame_2026-11-05_00-00-00", &log(&rows)).unwrap();
        assert!(session.generated_frames);
        assert_eq!(session.fps_average, 0.0);
        assert_eq!(session.fps_one_percent_low, 40.0);
        assert!(
            session.timeline.iter().all(|point| point.fps == 0.0 && point.fps_low == 40.0),
            "{:?}",
            session.timeline
        );

        // Sans génération : rien d'écarté.
        let rows: Vec<_> = (0..600).map(|i| (90.0, 11.1, 50.0, 70.0, (i + 1) * 100_000_000)).collect();
        assert!(!summarize("Game.exe_2026-11-05_00-00-00", &log(&rows)).unwrap().generated_frames);
    }

    #[test]
    fn timeline_matches_the_average_when_some_frames_are_glued() {
        // Une image collée sur dix (0,1 ms, soit 10 000 i/s instantanés) : la
        // courbe reste à la moyenne de la partie, pas à 1 000 i/s et plus.
        let rows: Vec<_> = (0..3000)
            .map(|i| {
                let (fps, frametime) = if i % 10 == 0 { (10000.0, 0.1) } else { (125.0, 8.0) };
                (fps, frametime, 50.0, 70.0, (i + 1) * 100_000_000)
            })
            .collect();
        let session = summarize("PioneerGame_2026-11-05_00-00-00", &log(&rows)).unwrap();
        assert!(!session.generated_frames);
        assert!(
            session.timeline.iter().all(|point| (point.fps - session.fps_average).abs() < 2.0),
            "{} {:?}",
            session.fps_average,
            session.timeline
        );
    }

    #[test]
    fn card_unread_by_mangohud_takes_what_the_driver_said() {
        // RX 9070 XT : MangoHud lit 0 %, 600 MHz, 33 W ; le service a lu
        // la carte au pilote pendant la partie.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("PioneerGame_2026-11-29_15-39-00.csv");
        let rows: Vec<_> = (0..900).map(|i| (160.0, 6.25, 45.0, 0.0, (i + 1) * 100_000_000)).collect();
        fs::write(&path, log(&rows)).unwrap();
        let mut context = GameContext::default();
        for (busy, power, clock) in [(70.0, 250.0, 2900.0), (64.0, 230.0, 2800.0)] {
            context.add(&game_context::Sample {
                gpu_busy: Some(busy),
                gpu_power: Some(power),
                gpu_temp: Some(61.0),
                gpu_clock: Some(clock),
                ..Default::default()
            });
        }
        game_context::save(&path, &context);
        let session = &recent(dir.path(), 5)[0];
        assert_eq!(session.limit, "cpu");
        assert_eq!((session.gpu_load, session.gpu_clock), (67.0, 2850.0));
        assert_eq!((session.gpu_power, session.gpu_power_max, session.gpu_temp_max), (240.0, 250.0, 61.0));

        // Rien lu au pilote : pas de faux chiffres.
        game_context::save(&path, &GameContext { gpu_busy: Some(67.0), gpu_busy_samples: 1, ..Default::default() });
        let session = &recent(dir.path(), 5)[0];
        assert_eq!((session.gpu_clock, session.gpu_power, session.gpu_temp_max), (0.0, 0.0, 0.0));
    }

    #[test]
    fn swap_read_back_is_placed_on_the_curve() {
        // Dix minutes, un point par tranche de 10 s ; le service a relevé le
        // compteur à 1, 5 et 9 min : 400 pages relues entre 5 et 9 min.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("PioneerGame_2026-12-03_20-00-00.csv");
        let rows: Vec<_> = (0..6000).map(|i| (100.0, 10.0, 50.0, 90.0, (i + 1) * 100_000_000)).collect();
        fs::write(&path, log(&rows)).unwrap();
        let mut context = GameContext::default();
        for (minute, pages) in [(1.0, 1000), (5.0, 1000), (9.0, 1400)] {
            context.add_swap_in(minute, pages);
        }
        context.add_game_memory(3.0, 8.0, 1.0);
        context.add_game_memory(9.0, 11.0, 4.0);
        game_context::save(&path, &context);
        let session = &recent(dir.path(), 5)[0];
        let at = |minute: f64| session.timeline.iter().find(|p| (p.minute - minute).abs() < 0.05).unwrap().swap_in;
        assert_eq!(at(0.1), None);
        assert_eq!(at(2.9), Some(0));
        // 10 s sur 4 min de 400 pages.
        assert_eq!(at(7.1), Some(17));
        assert_eq!(at(9.9), None);
        // La mémoire du jeu vue par le service passe avant celle de MangoHud :
        // à mi-chemin entre 3 et 9 min, rien avant 2 min.
        let point = |minute: f64| session.timeline.iter().find(|p| (p.minute - minute).abs() < 0.05).unwrap();
        assert_eq!((point(6.1).game_rss, point(6.1).game_swap), (9.6, 2.6));
        assert_eq!((point(1.1).game_rss, point(1.1).game_swap), (6.3, 0.0));
        assert_eq!(point(2.1).game_rss, 8.0);
        let total: u64 = session.timeline.iter().filter_map(|p| p.swap_in).sum();
        // Arrondi par tranche : quelques pages de plus ou de moins.
        assert!((390..=410).contains(&total), "{total}");
        // Dans le relevé envoyé : « swapIn », « spikes50 », « gameRss ».
        let json = serde_json::to_string(&session.timeline[42]).unwrap();
        assert!(
            json.contains("\"swapIn\":")
                && json.contains("\"spikes50\":0")
                && json.contains("\"gameRss\":10.1")
                && json.contains("\"gameSwap\":3.1"),
            "{json}"
        );
    }

    #[test]
    fn finished_game_summary_is_kept_and_reused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Game.exe_2026-11-05_00-00-00.csv");
        let rows: Vec<_> = (0..900).map(|i| (120.0, 8.3, 50.0, 95.0, (i + 1) * 100_000_000)).collect();
        fs::write(&path, log(&rows)).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
        fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
        let first = recent(dir.path(), 5);
        assert_eq!(first.len(), 1);
        let cache = path.with_extension("session.json");
        assert!(cache.exists());
        // Résumé relu sans le journal (qui n'est plus lisible comme tel).
        fs::write(&path, "abîmé").unwrap();
        fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
        assert_eq!(recent(dir.path(), 5), first);
        assert_eq!(first[0].limit, "gpu");
        prune(dir.path(), 0);
        assert!(path.exists(), "le plus récent reste");
    }

    #[test]
    fn running_game_is_not_cached() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Game.exe_2026-11-05_00-00-00.csv");
        let rows: Vec<_> = (0..900).map(|i| (120.0, 8.3, 50.0, 95.0, (i + 1) * 100_000_000)).collect();
        fs::write(&path, log(&rows)).unwrap();
        assert_eq!(recent(dir.path(), 5).len(), 1);
        assert!(!path.with_extension("session.json").exists());
    }
}
