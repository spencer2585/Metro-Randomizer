//! The Library: which games are set up, ROM checking/installing, core downloads.
//!
//! On disk (inside the app data folder):
//!   library.json         which ROM each game uses and what version it is
//!   roms/<game>.<ext>    our own copy of each ROM (so the user's original can move)
//!   cores/<core>_libretro.<dll|so>
//!   system/              BIOS files etc. (cores look here)
//!   saves/<game>/        in-game battery saves
//!   states/<game>/       save states

use crate::games::{self, GameDef};
use md5::Md5;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter};

#[derive(Serialize, Deserialize, Clone, Default)]
struct InstalledRom {
    file: String,
    label: String,
    verified: bool,
    rando_ready: bool,
    note: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct LibraryFile {
    games: BTreeMap<String, InstalledRom>,
}

pub struct Library {
    pub data_dir: PathBuf,
    file: LibraryFile,
}

// ---------- what the UI sees ----------

#[derive(Serialize, Clone)]
pub struct RomInfo {
    pub label: String,
    pub verified: bool,
    pub rando_ready: bool,
    pub note: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct GameEntry {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub core: String,
    pub colors: (String, String),
    pub rom_exts: Vec<String>,
    pub rom: Option<RomInfo>,
    pub core_installed: bool,
    pub ready: bool,
}

#[derive(Serialize, Clone)]
pub struct RomCheck {
    pub ok: bool,
    pub label: String,
    pub verified: bool,
    pub rando_ready: bool,
    pub message: String,
}

#[derive(Serialize, Clone)]
pub struct CoreProgress {
    pub core: String,
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// Everything needed to boot a game.
pub struct LaunchSpec {
    pub id: String,
    pub name: String,
    pub core_path: PathBuf,
    pub rom_path: PathBuf,
    pub system_dir: PathBuf,
    pub save_dir: PathBuf,
    pub states_dir: PathBuf,
    pub ram_base: usize,
}

pub fn core_file_name(core: &str) -> String {
    format!("{core}_libretro.{}", std::env::consts::DLL_EXTENSION)
}

fn core_url(core: &str) -> String {
    let os = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "apple/osx"
    } else {
        "linux"
    };
    format!(
        "https://buildbot.libretro.com/nightly/{os}/x86_64/latest/{}.zip",
        core_file_name(core)
    )
}

/// Strip a 512-byte copier header from SNES ROMs if present.
fn normalize_rom(def: &GameDef, mut data: Vec<u8>) -> Vec<u8> {
    if def.platform == "SNES" && data.len() % 1024 == 512 {
        data.drain(..512);
    }
    data
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Library {
    pub fn open(data_dir: PathBuf) -> Library {
        for sub in ["roms", "cores", "system", "saves", "states", "art"] {
            let _ = std::fs::create_dir_all(data_dir.join(sub));
        }
        let file = std::fs::read_to_string(data_dir.join("library.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Library { data_dir, file }
    }

    fn save(&self) -> Result<(), String> {
        let json = serde_json::to_string_pretty(&self.file).map_err(|e| e.to_string())?;
        std::fs::write(self.data_dir.join("library.json"), json).map_err(|e| e.to_string())
    }

    fn core_path(&self, core: &str) -> PathBuf {
        self.data_dir.join("cores").join(core_file_name(core))
    }

    pub fn rom_path(&self, id: &str) -> Option<PathBuf> {
        let rom = self.file.games.get(id)?;
        // External games (PC ports) store where the program is, not a copy.
        let p = if games::find(id).is_some_and(|d| d.external) {
            PathBuf::from(&rom.file)
        } else {
            self.data_dir.join("roms").join(&rom.file)
        };
        p.exists().then_some(p)
    }

    pub fn entries(&self) -> Vec<GameEntry> {
        games::all()
            .iter()
            .map(|g| {
                let rom = self.rom_path(g.id).and(self.file.games.get(g.id)).map(|r| RomInfo {
                    label: r.label.clone(),
                    verified: r.verified,
                    rando_ready: r.rando_ready,
                    note: r.note.clone(),
                });
                let core_installed = g.external || self.core_path(g.core).exists();
                GameEntry {
                    id: g.id.into(),
                    name: g.name.into(),
                    platform: g.platform.into(),
                    core: g.core.into(),
                    colors: (g.colors.0.into(), g.colors.1.into()),
                    rom_exts: g.rom_exts.iter().map(|s| s.to_string()).collect(),
                    ready: rom.is_some() && core_installed,
                    rom,
                    core_installed,
                }
            })
            .collect()
    }

    /// Look at a ROM file without installing it.
    pub fn check_rom(id: &str, path: &Path) -> Result<(RomCheck, Vec<u8>), String> {
        let def = games::find(id).ok_or("unknown game")?;
        if def.external {
            return Ok((check_external(def, path), Vec::new()));
        }
        let ext_ok = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| def.rom_exts.iter().any(|x| x.eq_ignore_ascii_case(e)));
        if !ext_ok {
            return Ok((
                RomCheck {
                    ok: false,
                    label: String::new(),
                    verified: false,
                    rando_ready: false,
                    message: format!("That's not a {} ROM (expected .{}).", def.platform, def.rom_exts.join(" / .")),
                },
                Vec::new(),
            ));
        }
        let mut data = Vec::new();
        std::fs::File::open(path)
            .and_then(|mut f| f.read_to_end(&mut data))
            .map_err(|e| format!("couldn't read the file: {e}"))?;
        let data = normalize_rom(def, data);

        let sha1 = hex(&Sha1::digest(&data));
        let md5 = hex(&Md5::digest(&data));
        if let Some(k) = def
            .known_roms
            .iter()
            .find(|k| k.sha1 == Some(sha1.as_str()) || k.md5 == Some(md5.as_str()))
        {
            let message = k.note.map(str::to_string).unwrap_or_else(|| "Verified: this is a known good dump.".into());
            return Ok((
                RomCheck { ok: true, label: k.label.into(), verified: true, rando_ready: k.rando_ready, message },
                data,
            ));
        }
        match def.header_check(&data) {
            Some(label) => Ok((
                RomCheck {
                    ok: true,
                    label: format!("{label} (unrecognised version)"),
                    verified: false,
                    rando_ready: false,
                    message: "This looks like the right game, but not a version we know. It should play, \
                              but the randomizer may not support it."
                        .into(),
                },
                data,
            )),
            None => Ok((
                RomCheck {
                    ok: false,
                    label: String::new(),
                    verified: false,
                    rando_ready: false,
                    message: format!("This doesn't look like {}.", def.name),
                },
                Vec::new(),
            )),
        }
    }

    /// Copy a checked ROM into the library (external games: remember where it is).
    pub fn install_rom(&mut self, id: &str, path: &Path) -> Result<RomCheck, String> {
        let def = games::find(id).ok_or("unknown game")?;
        let (check, data) = Self::check_rom(id, path)?;
        if !check.ok {
            return Err(check.message);
        }
        if def.external {
            let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
            let abs = abs.to_string_lossy().trim_start_matches(r"\\?\").to_string();
            self.file.games.insert(
                id.into(),
                InstalledRom {
                    file: abs,
                    label: check.label.clone(),
                    verified: check.verified,
                    rando_ready: check.rando_ready,
                    note: Some(check.message.clone()),
                },
            );
            self.save()?;
            return Ok(check);
        }
        let file = format!("{id}.{}", def.rom_exts[0]);
        std::fs::write(self.data_dir.join("roms").join(&file), &data).map_err(|e| e.to_string())?;
        self.file.games.insert(
            id.into(),
            InstalledRom {
                file,
                label: check.label.clone(),
                verified: check.verified,
                rando_ready: check.rando_ready,
                note: if check.verified && check.rando_ready { None } else { Some(check.message.clone()) },
            },
        );
        self.save()?;
        Ok(check)
    }

    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        if let Some(rom) = self.file.games.remove(id) {
            // Never delete an external game's program: it's the player's install.
            if !games::find(id).is_some_and(|d| d.external) {
                let _ = std::fs::remove_file(self.data_dir.join("roms").join(rom.file));
            }
        }
        self.save()
    }

    pub fn launch_spec(&self, id: &str) -> Result<LaunchSpec, String> {
        let def = games::find(id).ok_or("unknown game")?;
        if def.external {
            return Err(format!("{} runs as its own program", def.name));
        }
        let rom_path = self.rom_path(id).ok_or(format!("{} has no ROM set up", def.name))?;
        let core_path = self.core_path(def.core);
        if !core_path.exists() {
            return Err(format!("the {} core isn't installed", def.core));
        }
        Ok(LaunchSpec {
            id: id.into(),
            name: def.name.into(),
            core_path,
            rom_path,
            system_dir: self.data_dir.join("system"),
            save_dir: self.data_dir.join("saves").join(id),
            states_dir: self.data_dir.join("states").join(id),
            ram_base: def.ram_base,
        })
    }

    /// Which box art title fits this game's installed ROM, and where it's cached.
    pub fn art_target(&self, id: &str) -> Option<(&'static GameDef, &'static str, PathBuf)> {
        let def = games::find(id)?;
        let label = self.file.games.get(id).map(|r| r.label.as_str()).unwrap_or("");
        let title = def.art_titles.iter().find(|(m, _)| label.contains(m)).map(|(_, t)| *t)?;
        let file = self.data_dir.join("art").join(format!("{}.png", sanitize_thumb(title)));
        Some((def, title, file))
    }

    pub fn ready_ids(&self) -> Vec<String> {
        self.entries().into_iter().filter(|e| e.ready).map(|e| e.id).collect()
    }

    /// Ready games that run in the app's emulator (not external programs).
    pub fn ready_emulated_ids(&self) -> Vec<String> {
        self.ready_ids().into_iter().filter(|id| !games::find(id).is_some_and(|d| d.external)).collect()
    }
}

/// An external game's program, checked by the code that runs it.
fn check_external(def: &GameDef, path: &Path) -> RomCheck {
    match def.runner() {
        Some("soh") => crate::soh::check_install(def, path),
        _ => RomCheck {
            ok: false,
            label: String::new(),
            verified: false,
            rando_ready: false,
            message: format!("{} isn't supported yet.", def.name),
        },
    }
}

/// libretro-thumbnails file naming: these characters become underscores.
fn sanitize_thumb(title: &str) -> String {
    title.chars().map(|c| if "&*/:`<>?\\|\"".contains(c) { '_' } else { c }).collect()
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Download box art into `file` (if not cached yet). Tries libretro's thumbnail
/// server, then the same files on GitHub. Returns the PNG bytes.
pub async fn fetch_art(def: &GameDef, title: &str, file: &Path) -> Result<Vec<u8>, String> {
    if let Ok(bytes) = std::fs::read(file) {
        return Ok(bytes);
    }
    let name = url_encode(&sanitize_thumb(title));
    let urls = [
        format!("https://thumbnails.libretro.com/{}/Named_Boxarts/{name}.png", url_encode(def.art_system)),
        format!(
            "https://raw.githubusercontent.com/libretro-thumbnails/{}/master/Named_Boxarts/{name}.png",
            def.art_system.replace(' ', "_")
        ),
    ];
    let mut last_err = String::new();
    for url in urls {
        match reqwest::get(&url).await.and_then(|r| r.error_for_status()) {
            Ok(resp) => match resp.bytes().await {
                // Only accept real PNGs (some servers answer 200 with an HTML error page).
                Ok(b) if b.starts_with(b"\x89PNG") => {
                    let _ = std::fs::write(file, &b);
                    return Ok(b.to_vec());
                }
                Ok(_) => last_err = format!("{url} didn't return an image"),
                Err(e) => last_err = e.to_string(),
            },
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(last_err)
}

/// Download a core from the libretro buildbot into `cores_dir`, emitting
/// "core-progress" events as it goes. Runs without holding the library lock.
pub async fn download_core(app: &AppHandle, cores_dir: &Path, core: &str) -> Result<(), String> {
    let target = cores_dir.join(core_file_name(core));
    if target.exists() {
        return Ok(());
    }
    let url = core_url(core);
    let mut resp = reqwest::get(&url)
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("download failed: {e}"))?;
    let total = resp.content_length();
    let mut zip_bytes = Vec::with_capacity(total.unwrap_or(4_000_000) as usize);
    let mut last_emit = 0u64;
    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("download failed: {e}"))? {
        zip_bytes.extend_from_slice(&chunk);
        let n = zip_bytes.len() as u64;
        if n - last_emit > 128 * 1024 || Some(n) == total {
            last_emit = n;
            let _ = app.emit("core-progress", CoreProgress { core: core.into(), downloaded: n, total });
        }
    }

    let want = core_file_name(core);
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).map_err(|e| format!("bad core archive: {e}"))?;
    let mut lib = Vec::new();
    {
        let mut entry = archive.by_name(&want).map_err(|_| format!("{want} not found in the download"))?;
        entry.read_to_end(&mut lib).map_err(|e| e.to_string())?;
    }
    let tmp = target.with_extension("part");
    std::fs::write(&tmp, &lib).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Set ER_TEST_ROMS to a folder with the FireRed and ALttP ROMs to run this.
    #[test]
    fn check_and_install_roms() {
        let Ok(dir) = std::env::var("ER_TEST_ROMS") else { return };
        let find = |ext: &str| {
            std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path())
                .find(|p| p.extension().is_some_and(|e| e == ext)).unwrap()
        };
        let data = std::env::temp_dir().join("er-lib-test");
        let _ = std::fs::remove_dir_all(&data);
        let mut lib = Library::open(data.clone());

        let fr = lib.install_rom("frlg", &find("gba")).unwrap();
        assert!(fr.verified && fr.rando_ready, "{}", fr.message);
        let z = lib.install_rom("alttp", &find("sfc")).unwrap();
        assert!(z.verified && !z.rando_ready, "{}", z.message);
        println!("frlg: {} | alttp: {} ({})", fr.label, z.label, z.message);

        // Wrong game for the slot is rejected.
        assert!(lib.install_rom("alttp", &find("gba")).is_err());

        // Persisted and reloaded.
        let lib2 = Library::open(data);
        let e = lib2.entries();
        assert!(e.iter().all(|g| g.rom.is_some()));
        assert!(e.iter().all(|g| !g.core_installed && !g.ready));
    }
}
