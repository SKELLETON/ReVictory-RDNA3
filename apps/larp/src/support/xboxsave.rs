//! Imports game saves copied off an Xbox: a save tool's export (a `.zip`,
//! or its folder) of the title's containers, each an `editable\NNNN-<name>\`
//! folder whose files `NNNN-<blob name>` are the container's blobs in order.
//!
//! Each container becomes a new version of the container in larp's saves
//! (`larp_hle::modules::xgamesave`: `<saves>\<user>\<service configuration>\
//! <name>~<FNV-1a of the name>\v<N>\`, blob `i` the file `i`, a `manifest`
//! of length-prefixed names), one above the highest there: the game reads
//! the highest. The caller backs the saves up first (`profiles::backup_saves`).
//!
//! Nothing from the export is run. Container names are checked as the game's
//! save API checks them, and blob names only go into the manifest, so no
//! name from the export becomes a path of its own.

use std::path::{Path, PathBuf};

/// The title these saves are for (`0x7952987A`), as the export's metadata
/// writes it, in decimal.
const TITLE_ID: &str = "2035456122";
/// The user folder larp keeps saves under (`larp_hle::modules::xuser::XUID`).
const USER: &str = "0009000000000001";
/// The title's service configuration: the provider folder the game opens.
const SERVICE: &str = "00000000-0000-0000-0000-00007952987a";
/// The most an export may hold in all (the save API's quota is 256 MB).
const MOST_BYTES: u64 = 512 << 20;

/// One container of an export.
#[derive(Debug)]
pub struct Container {
    pub name: String,
    /// The blobs, in order: name and file.
    pub blobs: Vec<(String, PathBuf)>,
}

/// Unpacks `zip` into `into` with Windows' own `tar` (Windows 10 and later).
pub fn unzip(zip: &Path, into: &Path) -> Result<(), String> {
    std::fs::create_dir_all(into).map_err(|e| format!("{}: {e}", into.display()))?;
    let tar = std::env::var_os("SystemRoot")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("System32")
        .join("tar.exe");
    let out = std::process::Command::new(tar)
        .arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(into)
        .output()
        .map_err(|e| format!("Windows' tar could not be started: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("the zip could not be unpacked: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// The export's own folder: `dir` or a folder in it (two levels at most)
/// that holds `editable\`.
pub fn find_root(dir: &Path) -> Option<PathBuf> {
    let mut level = vec![dir.to_path_buf()];
    for _ in 0..3 {
        if let Some(found) = level.iter().find(|d| d.join("editable").is_dir()) {
            return Some(found.clone());
        }
        level = level.iter().flat_map(|d| sub_dirs(d)).collect();
    }
    None
}

fn sub_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
}

/// `NNNN-<rest>`: the number and the rest.
fn numbered(file: &str) -> Option<(u32, &str)> {
    let (n, rest) = file.split_once('-')?;
    (n.len() == 4 && !rest.is_empty()).then_some(())?;
    Some((n.parse().ok()?, rest))
}

/// The game's save API's rule for a container name (`xgamesave`
/// `valid_container`): a path of letters, digits, `_` and `/`, a file part of
/// letters, digits, `_`, `.` and `-`, not empty, no `..`, 256 at most.
fn valid_container(name: &str) -> bool {
    let (path, file) = name.rsplit_once('/').unwrap_or(("", name));
    name.len() <= 256
        && path.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'/')
        && !file.is_empty()
        && !file.ends_with('.')
        && !file.contains("..")
        && file.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// The export's containers. Fails for another title's export (its
/// `title_metadata.json`), a container name the game would refuse, an empty
/// export or one too large.
pub fn read(root: &Path) -> Result<Vec<Container>, String> {
    if let Ok(meta) = std::fs::read_to_string(root.join("title_metadata.json"))
        && !meta.contains(TITLE_ID)
    {
        return Err("this export is of another game (its title_metadata.json names another title)".to_owned());
    }
    let mut containers = Vec::new();
    let mut bytes = 0u64;
    let mut dirs: Vec<(u32, String, PathBuf)> = sub_dirs(&root.join("editable"))
        .into_iter()
        .filter_map(|d| {
            let file = d.file_name()?.to_str()?.to_owned();
            let (n, name) = numbered(&file)?;
            Some((n, name.to_owned(), d))
        })
        .collect();
    dirs.sort_by_key(|(n, _, _)| *n);
    for (_, name, dir) in dirs {
        if !valid_container(&name) {
            return Err(format!("container name \"{name}\" is not one the game takes"));
        }
        let mut blobs: Vec<(u32, String, PathBuf)> = std::fs::read_dir(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .filter_map(|p| {
                let file = p.file_name()?.to_str()?.to_owned();
                let (n, blob) = numbered(&file)?;
                Some((n, blob.to_owned(), p))
            })
            .collect();
        blobs.sort_by_key(|(n, _, _)| *n);
        for (_, _, p) in &blobs {
            bytes += std::fs::metadata(p).map_or(0, |m| m.len());
        }
        if blobs.is_empty() {
            continue;
        }
        containers.push(Container { name, blobs: blobs.into_iter().map(|(_, b, p)| (b, p)).collect() });
    }
    if containers.is_empty() {
        return Err("no containers found in the export's editable folder".to_owned());
    }
    if bytes > MOST_BYTES {
        return Err(format!("the export holds {} MB, more than a game's saves can", bytes >> 20));
    }
    Ok(containers)
}

/// A container's folder name as larp makes it (`xgamesave::container_dir`).
fn container_folder(name: &str) -> String {
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let mut readable: String = name
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    readable.truncate(100);
    format!("{readable}~{hash:016x}")
}

/// larp's manifest: container name, display name, blob names, each a u32
/// LE length and its bytes.
fn manifest(name: &str, blobs: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for s in [name, name].into_iter().chain(blobs.iter().copied()) {
        out.extend_from_slice(&(s.len() as u32).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    out
}

/// The folder the game opens under a profile's saves: the one service
/// configuration folder there, else the title's.
pub fn provider(saves: &Path) -> PathBuf {
    let user = saves.join(USER);
    match sub_dirs(&user).as_slice() {
        [one] => one.clone(),
        _ => user.join(SERVICE),
    }
}

/// Writes each container as a new version under `saves` (a profile's saves
/// folder). The number of containers written.
pub fn import(containers: &[Container], saves: &Path) -> Result<usize, String> {
    let root = provider(saves);
    for c in containers {
        let dir = root.join(container_folder(&c.name));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let highest = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let n = e.file_name().to_str()?.trim_end_matches(".new").strip_prefix('v')?.parse::<u64>().ok()?;
                Some(n)
            })
            .max()
            .unwrap_or(0);
        let number = highest + 1;
        let part = dir.join(format!("v{number}.new"));
        let _ = std::fs::remove_dir_all(&part);
        std::fs::create_dir_all(&part).map_err(|e| format!("{}: {e}", part.display()))?;
        for (i, (_, file)) in c.blobs.iter().enumerate() {
            std::fs::copy(file, part.join(i.to_string())).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        let names: Vec<&str> = c.blobs.iter().map(|(n, _)| n.as_str()).collect();
        std::fs::write(part.join("manifest"), manifest(&c.name, &names)).map_err(|e| format!("{}: {e}", part.display()))?;
        std::fs::rename(&part, dir.join(format!("v{number}"))).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(containers.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("revictory-xboxsave-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn folder_names_are_larps() {
        // As larp wrote them on this PC (FNV-1a of the exact name).
        assert_eq!(container_folder("Player"), "Player~333dc56ddffd8ea0");
        assert_eq!(container_folder("SARC0000"), "SARC0000~f3a9b4e1a0576c96");
        assert_eq!(container_folder("SettingsProfileSettings"), "SettingsProfileSettings~0b4e25fca06268d0");
    }

    #[test]
    fn imports_as_a_new_version() {
        let export = scratch("export");
        let root = export.join("2026-12-06_x");
        std::fs::create_dir_all(root.join("editable").join("0000-Player")).unwrap();
        std::fs::write(root.join("title_metadata.json"), format!("{{\"titleId\": \"{TITLE_ID}\"}}")).unwrap();
        std::fs::write(root.join("editable/0000-Player/0000-Save Game Data"), b"data").unwrap();
        std::fs::write(root.join("editable/0000-Player/0001-Save Game Header"), b"head").unwrap();
        assert_eq!(find_root(&export).as_deref(), Some(root.as_path()));
        let containers = read(&root).unwrap();
        assert_eq!(containers.len(), 1);
        assert_eq!(containers[0].name, "Player");

        let saves = scratch("saves");
        let old = provider(&saves).join(container_folder("Player")).join("v7");
        std::fs::create_dir_all(&old).unwrap();
        assert_eq!(import(&containers, &saves).unwrap(), 1);
        let v8 = provider(&saves).join(container_folder("Player")).join("v8");
        assert_eq!(std::fs::read(v8.join("0")).unwrap(), b"data");
        assert_eq!(std::fs::read(v8.join("1")).unwrap(), b"head");
        assert_eq!(
            std::fs::read(v8.join("manifest")).unwrap(),
            manifest("Player", &["Save Game Data", "Save Game Header"])
        );
        let _ = std::fs::remove_dir_all(export);
        let _ = std::fs::remove_dir_all(saves);
    }

    #[test]
    fn refuses_bad_exports() {
        let root = scratch("bad");
        std::fs::create_dir_all(root.join("editable").join("0000-..evil")).unwrap();
        std::fs::write(root.join("editable/0000-..evil/0000-x"), b"x").unwrap();
        assert!(read(&root).is_err());
        std::fs::write(root.join("title_metadata.json"), "{\"titleId\": \"123\"}").unwrap();
        assert!(read(&root).unwrap_err().contains("another game"));
        let _ = std::fs::remove_dir_all(root);
    }
}
