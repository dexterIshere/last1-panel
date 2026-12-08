//! Corrections du système proposées par le diagnostic, d'un clic : les
//! réglages que go-to-linux pose à l'installation, dans des fichiers à nous
//! (`…last1-panel…`). Tout ce qui demande les droits d'administrateur passe
//! par un seul script, lancé par pkexec : le mot de passe est demandé une
//! fois, même pour « Tout régler ».

use crate::error::{CoreError, CoreResult};
use crate::i18n::t;
use crate::system::diagnostic::Fix;
use std::path::Path;

const ZRAM_GENERATOR: &str = "/usr/lib/systemd/system-generators/zram-generator";

/// Service de démarrage de NTSync (voir Fix::Ntsync).
const NTSYNC_UNIT: &str = "[Unit]
Description=Last1 Panel : NTSync pour les jeux (Proton)
DefaultDependencies=no
After=systemd-modules-load.service
Before=sysinit.target shutdown.target
Conflicts=shutdown.target

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=modprobe --ignore-install ntsync
ExecStartPost=-chmod 0666 /dev/ntsync

[Install]
WantedBy=sysinit.target
";

/// Verrou de pacman : posé le temps d'une installation de paquets.
const PACMAN_LOCK: &str = "/var/lib/pacman/db.lck";

/// Avant toute installation de paquets : une autre en cours (une mise à
/// jour lancée avant et pas finie, pacman dans un terminal) est attendue,
/// une heure au plus ; un verrou que plus personne ne tient (programme tué
/// en pleine installation) est retiré. Sinon pacman échoue (« unable to
/// lock database »).
fn pacman_wait(lock: &str) -> String {
    format!(
        r#"last1_busy() {{ [ -e {lock} ] && pgrep -x 'pacman|pamac-daemon|paru|yay|pikaur' >/dev/null; }}
waited=0
while last1_busy; do
  if [ "$waited" -ge 3600 ]; then echo "une autre installation de paquets tourne depuis plus d'une heure" >&2; exit 1; fi
  sleep 5
  waited=$((waited + 5))
done
rm -f {lock}"#
    )
}

/// Script d'administrateur pour `fixes` (rien s'il n'y a rien à faire en
/// administrateur). `etc` : /etc, ou un dossier de test. `power_profiles` :
/// power-profiles-daemon présent (le mode performance passe alors par lui,
/// sans mot de passe) ; `pacman` : MangoHud s'installe par lui.
pub fn root_script(
    fixes: &[Fix],
    etc: &Path,
    power_profiles: bool,
    pacman: bool,
    vulkan: &[&str],
) -> CoreResult<Option<String>> {
    let etc = etc.to_string_lossy();
    let mut parts: Vec<String> = Vec::new();
    let no_pacman = || {
        CoreError::message(t(
            "Mettez le système à jour avec son gestionnaire de paquets.",
            "Update the system with its package manager.",
        ))
    };
    // Système d'abord : sous Arch, rien ne s'installe sur un système à
    // moitié à jour.
    if fixes.contains(&Fix::SystemUpdate) {
        if !pacman {
            return Err(no_pacman());
        }
        parts.push("pacman -Syu --noconfirm".into());
    }
    for fix in fixes {
        match fix {
            // Chargé à chaque démarrage, ouvert à tous les comptes (Proton
            // l'ouvre sous le compte du joueur). Par un service à nous, qui
            // le demande nommément : systemd-modules-load respecte les
            // « blacklist ntsync » de modprobe.d et le saute alors sans rien
            // dire (module-util.c, KMOD_PROBE_APPLY_BLACKLIST) ; modprobe
            // --ignore-install passe aussi les « install ntsync /bin/false ».
            Fix::Ntsync => parts.push(format!(
                r#"mkdir -p {etc}/modules-load.d {etc}/udev/rules.d {etc}/systemd/system
echo ntsync > {etc}/modules-load.d/last1-panel-ntsync.conf
echo 'KERNEL=="ntsync", MODE="0666"' > {etc}/udev/rules.d/99-last1-panel-ntsync.rules
cat > {etc}/systemd/system/last1-panel-ntsync.service <<'UNIT'
{NTSYNC_UNIT}UNIT
systemctl daemon-reload
systemctl enable last1-panel-ntsync.service
modprobe --ignore-install ntsync
chmod 0666 /dev/ntsync"#
            )),
            // 12 Go pour NVIDIA et pour Mesa (AMD, Intel), comme go-to-linux ;
            // les valeurs d'avant sont remplacées. Lu à la connexion : par
            // pam_env (/etc/environment) et par le gestionnaire systemd de la
            // session (environment.d : uwsm, Plasma, programmes lancés par
            // systemd), quel que soit le chemin par lequel Steam démarre.
            Fix::ShaderCache => parts.push(format!(
                r#"touch {etc}/environment
if [ -s {etc}/environment ] && [ -n "$(tail -c 1 {etc}/environment)" ]; then echo >> {etc}/environment; fi
sed -i -e '/^# Last1 Panel : cache des shaders/d' -e '/^[[:space:]]*\(export[[:space:]]\{{1,\}}\)\{{0,1\}}__GL_SHADER_DISK_CACHE_SIZE=/d' -e '/^[[:space:]]*\(export[[:space:]]\{{1,\}}\)\{{0,1\}}MESA_SHADER_CACHE_MAX_SIZE=/d' -e '/^[[:space:]]*\(export[[:space:]]\{{1,\}}\)\{{0,1\}}__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=/d' {etc}/environment
printf '%s\n' '# Last1 Panel : cache des shaders de 12 Go' '__GL_SHADER_DISK_CACHE_SIZE=12000000000' '__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=1' 'MESA_SHADER_CACHE_MAX_SIZE=12G' >> {etc}/environment
mkdir -p {etc}/environment.d
printf '%s\n' '__GL_SHADER_DISK_CACHE_SIZE=12000000000' '__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=1' 'MESA_SHADER_CACHE_MAX_SIZE=12G' > {etc}/environment.d/90-last1-panel-shader-cache.conf"#
            )),
            // Comme SteamOS.
            Fix::SplitLock => parts.push(format!(
                r#"mkdir -p {etc}/sysctl.d
echo 'kernel.split_lock_mitigate = 0' > {etc}/sysctl.d/99-last1-panel-split-lock.conf
sysctl -q -w kernel.split_lock_mitigate=0"#
            )),
            // À chaque démarrage (règle udev, dès que le pilote est là), et
            // tout de suite.
            Fix::X3dCache => parts.push(format!(
                r#"mkdir -p {etc}/udev/rules.d
echo 'ACTION=="add|bind", SUBSYSTEM=="platform", DRIVER=="amd_x3d_vcache", ATTR{{amd_x3d_mode}}="cache"' > {etc}/udev/rules.d/99-last1-panel-x3d.rules
for f in /sys/bus/platform/drivers/amd_x3d_vcache/*/amd_x3d_mode; do if [ -e "$f" ]; then echo cache > "$f"; fi; done"#
            )),
            // L'ordonnanceur du noyau : plus de sched_ext (scx_loader de
            // CachyOS, ou scx.service d'Arch), ni au démarrage ni maintenant.
            // Le service qui l'a lancé est lu dans le cgroup de son processus
            // (scx_loader, scx, ou un service maison) : arrêté, désactivé et
            // masqué (ni au démarrage, ni par D-Bus, ni relancé). Vérifié :
            // sinon, l'erreur dit ce qui le relance encore.
            Fix::Scheduler => parts.push(
                r#"units="scx_loader.service scx.service"
for pid in $(pgrep '^scx_'); do
  unit=$(sed -n 's|^0::/system.slice/\([^/]*\.service\).*|\1|p' "/proc/$pid/cgroup" 2>/dev/null)
  if [ -n "$unit" ]; then units="$units $unit"; fi
done
for unit in $units; do
  systemctl disable --now "$unit" 2>/dev/null || true
  systemctl mask "$unit" 2>/dev/null || true
done
pkill '^scx_' || true
sleep 2
if [ "$(cat /sys/kernel/sched_ext/state 2>/dev/null)" = enabled ]; then
  for pid in $(pgrep '^scx_'); do echo "relancé : $(cat /proc/$pid/comm) ($(cat /proc/$pid/cgroup))" >&2; done
  echo "l'ordonnanceur sched_ext est encore actif (services arrêtés : $units)" >&2
  exit 1
fi"#
                .to_string(),
            ),
            // Sans power-profiles-daemon : le gouverneur, à chaque démarrage
            // (tmpfiles) et tout de suite. Le diagnostic ne le propose pas
            // sur un portable.
            Fix::Performance if !power_profiles => parts.push(format!(
                r#"mkdir -p {etc}/tmpfiles.d
echo 'w /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor - - - - performance' > {etc}/tmpfiles.d/last1-panel-performance.conf
for f in /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor; do if [ -e "$f" ]; then echo performance > "$f"; fi; done"#
            )),
            // GameMode : installé s'il manque (lib32-gamemode : jeux 32 bits),
            // puis le compte qui a cliqué (PKEXEC_UID) dans son groupe, sans
            // lequel sa règle polkit refuse de changer le mode du processeur.
            // Pris tout de suite : polkit relit les groupes à chaque demande.
            Fix::GameMode => {
                if pacman {
                    parts.push(
                        "command -v gamemoderun >/dev/null || pacman -S --needed --noconfirm gamemode lib32-gamemode || pacman -S --needed --noconfirm gamemode || pacman -Syu --needed --noconfirm gamemode"
                            .to_string(),
                    );
                }
                parts.push(
                    r#"user=$(id -nu "$PKEXEC_UID")
if getent group gamemode >/dev/null; then
  id -nG "$user" | tr ' ' '\n' | grep -qx gamemode || gpasswd -a "$user" gamemode >/dev/null
  id -nG "$user" | tr ' ' '\n' | grep -qx gamemode || { echo "$user n'est pas dans le groupe gamemode" >&2; exit 1; }
fi"#
                        .to_string(),
                );
            }
            // lib32-mangohud : jeux 32 bits ; sans le dépôt multilib, MangoHud
            // seul ; liste des paquets trop ancienne : avec une mise à jour du
            // système (comme pour LACT).
            Fix::InstallMangoHud if pacman => parts.push(
                "pacman -S --needed --noconfirm mangohud lib32-mangohud || pacman -S --needed --noconfirm mangohud || pacman -Syu --needed --noconfirm mangohud"
                    .to_string(),
            ),
            Fix::InstallMangoHud => {
                return Err(CoreError::message(t(
                    "Installez MangoHud avec le gestionnaire de paquets du système.",
                    "Install MangoHud with the system's package manager.",
                )));
            }
            // Mémoire compressée, comme CachyOS (zram de la taille de la RAM,
            // zstd, avant l'échange sur disque) : un complément de
            // configuration à nous fixe la taille, même si une zram plus
            // petite était configurée ; refaite tout de suite si la mémoire
            // libre peut reprendre ce qu'elle contient, sinon au redémarrage. Le service de préparation ne
            // fait que créer le périphérique : c'est dev-zram0.swap qui le met
            // en service (swapon). Vérifié à la fin : sinon, une erreur.
            Fix::Zram => {
                if !pacman && !Path::new(ZRAM_GENERATOR).exists() {
                    return Err(CoreError::message(t(
                        "Installez zram-generator avec le gestionnaire de paquets du système.",
                        "Install zram-generator with the system's package manager.",
                    )));
                }
                parts.push(format!(
                    r#"if [ ! -e {ZRAM_GENERATOR} ]; then pacman -S --needed --noconfirm zram-generator || pacman -Syu --needed --noconfirm zram-generator; fi
# 16 Go ou moins : deux fois la mémoire (zstd compresse environ 3:1, les
# jeux la remplissent) ; au-delà, la taille de la mémoire.
total=$(awk '/^MemTotal/{{print $2}}' /proc/meminfo)
if [ "$total" -le 17000000 ]; then zsize='ram * 2'; target=$((total * 2)); else zsize='ram'; target=$total; fi
if [ ! -e {etc}/systemd/zram-generator.conf ]; then mkdir -p {etc}/systemd; printf '%s\n' '[zram0]' "zram-size = $zsize" 'compression-algorithm = zstd' 'swap-priority = 100' > {etc}/systemd/zram-generator.conf; fi
mkdir -p {etc}/systemd/zram-generator.conf.d
printf '%s\n' '[zram0]' "zram-size = $zsize" 'compression-algorithm = zstd' 'swap-priority = 100' > {etc}/systemd/zram-generator.conf.d/99-last1-panel.conf
mkdir -p {etc}/sysctl.d
printf '%s\n' 'vm.swappiness = 150' 'vm.page-cluster = 0' > {etc}/sysctl.d/99-last1-panel-zram.conf
sysctl -q -p {etc}/sysctl.d/99-last1-panel-zram.conf
systemctl daemon-reload
size=$(awk '$1=="/dev/zram0"{{print $3}}' /proc/swaps); used=$(awk '$1=="/dev/zram0"{{print $4}}' /proc/swaps)
avail=$(awk '/^MemAvailable/{{print $2}}' /proc/meminfo)
if [ -n "$size" ] && [ "$size" -lt $((target * 9 / 10)) ] && [ "$used" -lt "$avail" ]; then swapoff /dev/zram0 && systemctl restart systemd-zram-setup@zram0.service || true; fi
systemctl start dev-zram0.swap || systemctl start swap.target
if ! grep -q '^/dev/zram' /proc/swaps; then echo "zram ne s'est pas activé (zramctl, journalctl -b -u systemd-zram-setup@zram0)" >&2; exit 1; fi
# Disques en dernier recours (priorité -2, sous zram), à chaque démarrage
# (fstab) et tout de suite ; ce qui y est revient en mémoire s'il y tient.
if [ -f {etc}/fstab ] && awk '$0 !~ /^[[:space:]]*#/ && $3 == "swap" && $4 !~ /pri=-2([^0-9]|$)/ {{found = 1}} END {{exit !found}}' {etc}/fstab; then
  cp {etc}/fstab {etc}/fstab.last1-panel.bak
  awk 'BEGIN {{OFS = "\t"}} $0 !~ /^[[:space:]]*#/ && $3 == "swap" {{ if ($4 ~ /pri=/) sub(/pri=-?[0-9]+/, "pri=-2", $4); else $4 = $4 ",pri=-2" }} {{print}}' {etc}/fstab.last1-panel.bak > {etc}/fstab
  systemctl daemon-reload
fi
awk 'NR > 1 && $1 !~ /^\/dev\/zram/ {{print $1, $4}}' /proc/swaps | while read -r disk used; do
  avail=$(awk '/^MemAvailable/{{print $2}}' /proc/meminfo)
  if [ "$used" -lt $((avail * 4 / 5)) ]; then swapoff "$disk" && swapon -p -2 "$disk" || true; fi
done"#
                ));
            }
            // Pilotes Vulkan des cartes du PC (64 et 32 bits) ; liste trop
            // ancienne : avec une mise à jour du système.
            Fix::VulkanDriver if pacman && !vulkan.is_empty() => {
                let packages = vulkan.join(" ");
                parts.push(format!(
                    "pacman -S --needed --noconfirm {packages} || pacman -Syu --needed --noconfirm {packages}"
                ));
            }
            Fix::VulkanDriver => return Err(no_pacman()),
            // Pour le prochain démarrage : options des pilotes, recopiées dans
            // l'image de démarrage (le pilote graphique y est souvent chargé).
            Fix::PanelSelfRefresh => parts.push(format!(
                r#"mkdir -p {etc}/modprobe.d
printf '%s\n' '# Last1 Panel : Panel Self Refresh coupé (quadrillage, image figée)' 'options i915 enable_psr=0' 'options xe enable_psr=0' 'options amdgpu dcdebugmask=0x10' > {etc}/modprobe.d/99-last1-panel-psr.conf
if command -v mkinitcpio >/dev/null; then mkinitcpio -P; elif command -v dracut >/dev/null; then dracut --regenerate-all -f; elif command -v update-initramfs >/dev/null; then update-initramfs -u -k all; fi"#
            )),
            // Limites RAPL du processeur au compte du joueur, à chaque
            // démarrage (tmpfiles) et tout de suite : le service de sa
            // session les relève le temps des jeux (power_limit.rs).
            Fix::CpuPowerLimit => parts.push(format!(
                r#"user=$(id -nu "$PKEXEC_UID")
mkdir -p {etc}/tmpfiles.d
conf={etc}/tmpfiles.d/last1-panel-power-limit.conf
echo '# Last1 Panel : limites de puissance du processeur relevées le temps des jeux' > "$conf"
for f in /sys/class/powercap/intel-rapl:0/constraint_*_power_limit_uw /sys/class/powercap/intel-rapl-mmio:0/constraint_*_power_limit_uw; do
  [ -e "$f" ] && echo "z $f 0644 $user root -" >> "$conf"
done
grep -q '^z ' "$conf" || {{ echo "pas de limite de puissance réglable sur ce processeur" >&2; exit 1; }}
systemd-tmpfiles --create "$conf""#
            )),
            // Service LACT (il garde la puissance de la carte à chaque
            // démarrage) ; la limite est posée ensuite, sans mot de passe.
            Fix::GpuPowerMax if pacman => parts.push(
                "command -v lact >/dev/null || pacman -S --needed --noconfirm lact || pacman -Syu --needed --noconfirm lact\nsystemctl enable --now lactd.service".to_string(),
            ),
            Fix::GpuPowerMax => parts.push("systemctl enable --now lactd.service".to_string()),
            // Contrôleur des portables Razer (hidraw) au compte connecté.
            Fix::RazerCooling => parts.push(format!(
                "mkdir -p {etc}/udev/rules.d\ncat > {etc}/udev/rules.d/70-last1-panel-razer.rules <<'RULES'\n{}RULES\nudevadm control --reload\nudevadm trigger --subsystem-match=hidraw --action=change\nudevadm settle || true",
                crate::system::razer::udev_rule()
            )),
            Fix::Performance | Fix::LowLatency | Fix::WrapGames | Fix::Restart | Fix::SystemUpdate | Fix::HyprlandLua | Fix::GameTextures => {}
        }
    }
    if parts.iter().any(|part| part.contains("pacman ")) {
        parts.insert(0, pacman_wait(PACMAN_LOCK));
    }
    // Jamais de mise à jour complète qui casserait le bureau
    // (system_update.rs).
    Ok((!parts.is_empty()).then(|| crate::system::system_update::guarded(&format!("set -e\n{}\n", parts.join("\n")))))
}

/// pkexec refusé (fenêtre de mot de passe fermée) : rien n'a changé.
pub fn refused(status: i32) -> bool {
    status == 126 || status == 127
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    const ALL: [Fix; 18] = [
        Fix::GameMode,
        Fix::PanelSelfRefresh,
        Fix::CpuPowerLimit,
        Fix::GpuPowerMax,
        Fix::RazerCooling,
        Fix::Performance,
        Fix::Ntsync,
        Fix::ShaderCache,
        Fix::SplitLock,
        Fix::X3dCache,
        Fix::Scheduler,
        Fix::InstallMangoHud,
        Fix::LowLatency,
        Fix::WrapGames,
        Fix::Zram,
        Fix::Restart,
        Fix::VulkanDriver,
        Fix::SystemUpdate,
    ];

    #[test]
    fn one_script_for_every_system_fix() {
        let script = root_script(&ALL, Path::new("/etc"), false, true, &["vulkan-radeon", "lib32-vulkan-radeon"])
            .unwrap()
            .unwrap();
        for expected in [
            "/etc/modules-load.d/last1-panel-ntsync.conf",
            "/etc/udev/rules.d/99-last1-panel-ntsync.rules",
            "/etc/systemd/system/last1-panel-ntsync.service",
            "systemctl enable last1-panel-ntsync.service",
            "ExecStart=modprobe --ignore-install ntsync",
            "__GL_SHADER_DISK_CACHE_SIZE=12000000000",
            "/etc/environment.d/90-last1-panel-shader-cache.conf",
            "/etc/sysctl.d/99-last1-panel-split-lock.conf",
            "/etc/udev/rules.d/99-last1-panel-x3d.rules",
            "systemctl disable --now",
            "systemctl mask",
            "/proc/$pid/cgroup",
            "/etc/tmpfiles.d/last1-panel-performance.conf",
            "pacman -S --needed --noconfirm mangohud",
            "/etc/systemd/zram-generator.conf",
            "systemctl start dev-zram0.swap",
            "pacman -S --needed --noconfirm vulkan-radeon lib32-vulkan-radeon",
            "pacman -S --needed --noconfirm gamemode lib32-gamemode",
            "gpasswd -a \"$user\" gamemode",
            "/etc/modprobe.d/99-last1-panel-psr.conf",
            "options i915 enable_psr=0",
            "/etc/tmpfiles.d/last1-panel-power-limit.conf",
            "systemd-tmpfiles --create",
            "systemctl enable --now lactd.service",
            "/etc/udev/rules.d/70-last1-panel-razer.rules",
            "udevadm trigger --subsystem-match=hidraw",
            "mkinitcpio -P",
        ] {
            assert!(script.contains(expected), "{expected}\n{script}");
        }
        // La mise à jour du système passe avant tout le reste.
        assert!(script.contains("\ndone\nrm -f /var/lib/pacman/db.lck\nlast1_syu --noconfirm\n"), "{script}");
        assert!(script.starts_with("last1_syu() {"), "{script}");
        // Le shell le lit sans erreur.
        let check = Command::new("/bin/sh").args(["-n", "-c", &script]).status().unwrap();
        assert!(check.success());
        // power-profiles-daemon : le mode performance passe par lui.
        let script = root_script(&[Fix::Performance], Path::new("/etc"), true, true, &[]).unwrap();
        assert_eq!(script, None);
        // Réglages de Last1 Panel seuls : pas de mot de passe.
        assert_eq!(root_script(&[Fix::LowLatency, Fix::WrapGames], Path::new("/etc"), false, true, &[]).unwrap(), None);
        // Sans pacman, MangoHud ne s'installe pas d'ici.
        assert!(root_script(&[Fix::InstallMangoHud], Path::new("/etc"), false, false, &[]).is_err());
    }

    /// Une installation déjà en cours est attendue ; un verrou laissé sans
    /// personne est retiré.
    #[test]
    fn another_package_install_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let lock = dir.path().join("db.lck");
        // Faux pgrep : « pacman » tourne tant que le fichier running existe ;
        // faux sleep : la première attente le fait finir.
        let running = dir.path().join("running");
        for (tool, body) in [
            ("pgrep", format!("[ -e {} ]", running.display())),
            ("sleep", format!("echo slept >> {0}/calls; rm -f {1}", dir.path().display(), running.display())),
        ] {
            let path = bin.join(tool);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let wait = pacman_wait(&lock.to_string_lossy());
        let run = || Command::new("/bin/sh").args(["-c", &wait]).env("PATH", &path).status().unwrap().success();
        // Une installation en cours : attendue, puis son verrou est parti.
        fs::write(&lock, "").unwrap();
        fs::write(&running, "").unwrap();
        assert!(run());
        assert_eq!(fs::read_to_string(dir.path().join("calls")).unwrap(), "slept\n");
        assert!(!lock.exists());
        // Un verrou sans personne : retiré sans attendre.
        fs::write(&lock, "").unwrap();
        assert!(run());
        assert_eq!(fs::read_to_string(dir.path().join("calls")).unwrap(), "slept\n");
        assert!(!lock.exists());
        // Sans paquet à installer, rien de tout ça.
        let script = root_script(&[Fix::SplitLock], Path::new("/etc"), false, true, &[]).unwrap().unwrap();
        assert!(!script.contains("db.lck"));
    }

    #[test]
    fn ntsync_boot_service_is_written() {
        // Le script lancé pour de vrai, avec de faux systemctl, modprobe et
        // chmod (notés dans calls) : le service écrit, puis activé.
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        for tool in ["systemctl", "modprobe", "chmod"] {
            let path = bin.join(tool);
            fs::write(&path, format!("#!/bin/sh\necho \"{tool} $*\" >> {}/calls\n", dir.path().display())).unwrap();
            fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        let etc = dir.path().join("etc");
        let script = root_script(&[Fix::Ntsync], &etc, false, true, &[]).unwrap().unwrap();
        let path = format!("{}:/usr/bin:/bin", bin.display());
        assert!(Command::new("/bin/sh").args(["-c", &script]).env("PATH", path).status().unwrap().success());
        let unit = fs::read_to_string(etc.join("systemd/system/last1-panel-ntsync.service")).unwrap();
        assert_eq!(unit, NTSYNC_UNIT);
        assert_eq!(fs::read_to_string(etc.join("modules-load.d/last1-panel-ntsync.conf")).unwrap(), "ntsync\n");
        let calls = fs::read_to_string(dir.path().join("calls")).unwrap();
        assert_eq!(
            calls,
            "systemctl daemon-reload\nsystemctl enable last1-panel-ntsync.service\nmodprobe --ignore-install ntsync\nchmod 0666 /dev/ntsync\n"
        );
    }

    #[test]
    fn gamemode_group_is_given_to_the_account() {
        // Le script lancé pour de vrai, avec de faux id, getent et gpasswd :
        // le compte de PKEXEC_UID ajouté au groupe, une seule fois.
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let groups = dir.path().join("groups");
        fs::write(&groups, "alice wheel\n").unwrap();
        let tools = [
            (
                "id",
                format!("if [ \"$1\" = -nu ]; then [ \"$2\" = 1000 ] && echo alice; else cat {}; fi", groups.display()),
            ),
            ("getent", "exit 0".to_string()),
            (
                "gpasswd",
                format!(
                    "echo \"gpasswd $*\" >> {0}/calls; echo \"alice wheel gamemode\" > {1}",
                    dir.path().display(),
                    groups.display()
                ),
            ),
        ];
        for (tool, body) in tools {
            let path = bin.join(tool);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        let script = root_script(&[Fix::GameMode], Path::new("/etc"), false, false, &[]).unwrap().unwrap();
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let run = || {
            Command::new("/bin/sh").args(["-c", &script]).env("PATH", &path).env("PKEXEC_UID", "1000").status().unwrap()
        };
        assert!(run().success());
        assert!(run().success());
        assert_eq!(fs::read_to_string(dir.path().join("calls")).unwrap(), "gpasswd -a alice gamemode\n");
    }

    #[test]
    fn scheduler_service_is_read_from_its_cgroup() {
        // L'expression sed du script, lancée telle quelle.
        let script = root_script(&[Fix::Scheduler], Path::new("/etc"), false, true, &[]).unwrap().unwrap();
        let start = script.find("sed -n '").unwrap() + "sed -n '".len();
        let expression = &script[start..start + script[start..].find('\'').unwrap()];
        let dir = tempfile::tempdir().unwrap();
        let unit = |cgroup: &str| {
            let file = dir.path().join("cgroup");
            fs::write(&file, cgroup).unwrap();
            let output = Command::new("sed").args(["-n", expression]).arg(&file).output().unwrap();
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };
        assert_eq!(unit("0::/system.slice/scx_loader.service\n"), "scx_loader.service");
        assert_eq!(unit("0::/system.slice/scx-lavd.service/payload\n"), "scx-lavd.service");
        assert_eq!(unit("0::/user.slice/user-1000.slice/session-2.scope\n"), "");
    }

    #[test]
    fn shader_cache_replaces_old_values_once() {
        let dir = tempfile::tempdir().unwrap();
        let environment = dir.path().join("environment");
        // Sans retour à la ligne final, avec une ancienne valeur.
        fs::write(&environment, "PATH=/usr/bin\nexport __GL_SHADER_DISK_CACHE_SIZE=1000\nEDITOR=nano").unwrap();
        let script = root_script(&[Fix::ShaderCache], dir.path(), false, true, &[]).unwrap().unwrap();
        for _ in 0..2 {
            assert!(Command::new("/bin/sh").args(["-c", &script]).status().unwrap().success());
        }
        let text = fs::read_to_string(&environment).unwrap();
        assert_eq!(text.matches("# Last1 Panel").count(), 1);
        assert_eq!(
            text.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>(),
            [
                "PATH=/usr/bin",
                "EDITOR=nano",
                "__GL_SHADER_DISK_CACHE_SIZE=12000000000",
                "__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=1",
                "MESA_SHADER_CACHE_MAX_SIZE=12G"
            ]
        );
        assert_eq!(
            crate::system::diagnostic::environment_value(&text, "MESA_SHADER_CACHE_MAX_SIZE").as_deref(),
            Some("12G")
        );
        // Et pour le gestionnaire systemd de la session.
        let session = fs::read_to_string(dir.path().join("environment.d/90-last1-panel-shader-cache.conf")).unwrap();
        assert_eq!(
            session,
            "__GL_SHADER_DISK_CACHE_SIZE=12000000000\n__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=1\nMESA_SHADER_CACHE_MAX_SIZE=12G\n"
        );
    }
}
