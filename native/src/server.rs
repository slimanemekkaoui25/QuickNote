//! Where the app is: the folder of what the program brings along, and the folder of the person's
//! own files, held by one window at a time.

use std::fs::File;
use std::path::{Path, PathBuf};

/// The script of PP-StructureV3, which the program brings along.
const SCRIPT: &str = "server/ocr_structure.py";

/// Where the program's own files are, and the folder of the person's own files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub code: PathBuf,
    pub profile: PathBuf,
    /// More settings, for the tests.
    pub settings: Vec<(&'static str, String)>,
}

impl Place {
    /// Looks for what the program brings along, the script of PP-StructureV3 and a PDFium, around
    /// the program and the current folder. Without them, the program's own folder: the app opens
    /// all the same, and reads with Windows.
    pub fn find(profile: PathBuf) -> Result<Place, String> {
        let around = [std::env::current_exe().ok(), std::env::current_dir().ok()];
        let named = std::env::var_os("QUICKNOTE_SERVER_ROOT").map(PathBuf::from);
        let around = around.iter().flatten().flat_map(|path| path.ancestors().map(Path::to_path_buf));
        let code = named.into_iter().chain(around).find(|folder| folder.join(SCRIPT).is_file());
        let beside = std::env::current_exe().ok().and_then(|program| Some(program.parent()?.to_path_buf()));
        let code = code.or(beside).ok_or("Le dossier du programme est introuvable.")?;
        Ok(Place { code, profile, settings: Vec::new() })
    }

    /// Where the server believes it is: here, unless it was told otherwise.
    pub fn zone(&self) -> jiff::tz::TimeZone {
        let told = self.settings.iter().find(|(name, _)| *name == "TZ");
        let told = told.and_then(|(_, zone)| jiff::tz::TimeZone::get(zone).ok());
        told.unwrap_or_else(jiff::tz::TimeZone::system)
    }

    /// Refuses the folders another program may be writing in, then keeps this one for this window
    /// alone, for as long as the file given back is open.
    pub fn hold(&self) -> Result<File, String> {
        self.check()?;
        std::fs::create_dir_all(&self.profile)
            .map_err(|error| format!("Le dossier de tes données ne s'ouvre pas : {error}."))?;
        lock(&self.profile)
    }

    /// Refuses the folders another program may be writing in.
    fn check(&self) -> Result<(), String> {
        // As Windows sees it, whatever way it was written.
        let profile = self.profile.canonicalize().unwrap_or_else(|_| self.profile.clone());
        let name = profile.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let parent = profile.parent().and_then(Path::file_name).unwrap_or_default();
        let installed = ["quicknote", "quicknote lite", "quicknote-lite"].contains(&name.as_str());
        if installed && parent.eq_ignore_ascii_case("roaming") {
            return Err("Ce dossier est celui de l'application installée. Cette version d'essai ne \
                        l'ouvre pas encore : utilise une copie."
                .into());
        }
        // Electron keeps this file for as long as it runs.
        if self.profile.join("lockfile").exists() {
            return Err("QuickNote est déjà ouvert sur ce dossier. Ferme-le d'abord.".into());
        }
        Ok(())
    }
}

/// Two windows on one folder would run each other's jobs twice.
fn lock(profile: &Path) -> Result<File, String> {
    let file = File::create(profile.join("quicknote-native.lock"))
        .map_err(|error| format!("Le dossier de tes données ne s'écrit pas : {error}."))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(_) => Err("Ce dossier est déjà ouvert dans une autre fenêtre.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_of_the_installed_app_is_refused() {
        let check =
            |profile: &str| Place { code: "x".into(), profile: profile.into(), settings: Vec::new() }.check();
        assert!(check("C:/Users/x/AppData/Roaming/quicknote").is_err());
        assert!(check("C:/Users/x/AppData/Roaming/QuickNote Lite").is_err());
        assert!(check("C:/Users/x/Desktop/copie").is_ok());
    }
}
