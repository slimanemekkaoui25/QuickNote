//! The key that seals the keys of the AI providers in the database, itself sealed by Windows: only
//! this account, on this computer, opens it. The server never writes it down.

use std::path::{Path, PathBuf};

use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// Apart from the key of the app of today, `quicknote-master-key.bin`, which is never touched.
const FILE: &str = "quicknote-native-key.bin";
pub const SIZE: usize = 32;

/// The key kept in this folder, if there is one and this account can open it.
pub fn open(profile: &Path) -> Option<Vec<u8>> {
    let sealed = std::fs::read(profile.join(FILE)).ok()?;
    unseal(&sealed).ok().filter(|key| key.len() == SIZE)
}

/// What the server sealed with that key: `v1`, what it begins with, its proof, then itself.
pub fn read(key: &[u8], sealed: &str) -> Option<String> {
    let mut parts = sealed.split(':');
    let (version, rest) = (parts.next()?, parts.map(|part| STANDARD.decode(part).ok()));
    let [first, proof, text] = rest.collect::<Option<Vec<_>>>()?.try_into().ok()?;
    if version != "v1" || key.len() != SIZE || first.len() != 12 || proof.len() != 16 {
        return None;
    }
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let text = cipher.decrypt(Nonce::from_slice(&first), [text, proof].concat().as_slice()).ok()?;
    String::from_utf8(text).ok()
}

/// `text` sealed with that key as the server seals it, a new beginning each time.
pub fn write(key: &[u8], text: &str) -> Option<String> {
    if key.len() != SIZE {
        return None;
    }
    let mut first = [0u8; 12];
    getrandom::fill(&mut first).ok()?;
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let sealed = cipher.encrypt(Nonce::from_slice(&first), text.as_bytes()).ok()?;
    // The proof comes last out of the cipher, and second in what is written.
    let (sealed, proof) = sealed.split_at(sealed.len() - 16);
    Some(["v1".into(), STANDARD.encode(first), STANDARD.encode(proof), STANDARD.encode(sealed)].join(":"))
}

/// What can be written down of a key, checked to open again.
pub fn seal(key: &[u8]) -> Result<Vec<u8>, String> {
    let sealed = protect(key, true)?;
    match unseal(&sealed)? == key {
        true => Ok(sealed),
        false => Err("ce qu'il a protégé ne se relit pas".into()),
    }
}

/// Keeps a sealed key in this folder. One that was there, which nobody here can open, is put aside.
pub fn keep(profile: &Path, sealed: &[u8]) -> Result<(), String> {
    let (file, half) = (profile.join(FILE), profile.join(format!("{FILE}.en-cours")));
    let write = || -> std::io::Result<()> {
        std::fs::write(&half, sealed)?;
        if file.exists() {
            std::fs::rename(&file, aside(profile))?;
        }
        std::fs::rename(&half, &file)
    };
    write().map_err(|error| {
        let _ = std::fs::remove_file(&half);
        format!("La clé qui protège tes accès ne s'écrit pas : {error}.")
    })
}

/// A name nothing has yet.
fn aside(profile: &Path) -> PathBuf {
    let mut names = (1..).map(|number| profile.join(format!("{FILE}.illisible-{number}.bak")));
    names.find(|name| !name.exists()).unwrap_or_else(|| profile.join(FILE))
}

fn unseal(sealed: &[u8]) -> Result<Vec<u8>, String> {
    protect(sealed, false)
}

/// Has Windows seal these bytes for the account in use, or open what it sealed.
#[cfg(windows)]
fn protect(bytes: &[u8], seal: bool) -> Result<Vec<u8>, String> {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    #[repr(C)]
    struct Blob {
        length: u32,
        bytes: *mut u8,
    }
    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            from: *const Blob,
            name: *const u16,
            more: *const Blob,
            reserved: *const c_void,
            prompt: *const c_void,
            flags: u32,
            to: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            from: *const Blob,
            name: *mut *mut u16,
            more: *const Blob,
            reserved: *const c_void,
            prompt: *const c_void,
            flags: u32,
            to: *mut Blob,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }
    /// Fails rather than ask the person anything.
    const NEVER_ASK: u32 = 1;

    let length = u32::try_from(bytes.len()).map_err(|error| error.to_string())?;
    // Windows only reads it, whatever the type says.
    let from = Blob { length, bytes: bytes.as_ptr().cast_mut() };
    let mut to = Blob { length: 0, bytes: null_mut() };
    // SAFETY: `from` describes `bytes`, which outlives the call; `to` is written by it; null is
    // allowed everywhere else.
    let done = unsafe {
        match seal {
            true => CryptProtectData(&from, null(), null(), null(), null(), NEVER_ASK, &mut to),
            false => CryptUnprotectData(&from, null_mut(), null(), null(), null(), NEVER_ASK, &mut to),
        }
    };
    if done == 0 || to.bytes.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    // SAFETY: the call gave these bytes, which are copied, wiped, then given back once.
    unsafe {
        let given = std::slice::from_raw_parts_mut(to.bytes, to.length as usize);
        let out = given.to_vec();
        given.fill(0);
        LocalFree(to.bytes.cast());
        Ok(out)
    }
}

/// Nothing here to seal with yet: no key is kept rather than kept in the open.
#[cfg(not(windows))]
fn protect(_bytes: &[u8], _seal: bool) -> Result<Vec<u8>, String> {
    Err("seul Windows est pris en charge".into())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Sealed by `server/secret-vault.js`, with a key made of sevens.
    #[test]
    fn what_the_server_sealed_is_read() {
        let sealed = "v1:Mh+5HYjPYW4z4PlW:7TyNv8BmYziqmMo0mlkAtA==:0A95LoW8GDpbOIn0IWU=";
        assert_eq!(read(&[7; SIZE], sealed).as_deref(), Some("clé inventée"));
        assert_eq!(read(&[8; SIZE], sealed), None);
        assert_eq!(read(&[7; SIZE], &sealed.replacen("v1", "v2", 1)), None);
        assert_eq!(read(&[7; SIZE], "v1:AAAA:AAAA:AAAA"), None);
        assert_eq!(read(&[7; SIZE], ""), None);
    }

    #[test]
    fn a_key_is_kept_and_opened_again() {
        let folder = std::env::temp_dir().join(format!("quicknote-vault-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(open(&folder), None);

        let key = [7u8; SIZE];
        let sealed = seal(&key).unwrap();
        assert!(!sealed.windows(8).any(|part| part == &key[..8]), "nothing of it in the open");
        keep(&folder, &sealed).unwrap();
        assert_eq!(open(&folder).as_deref(), Some(&key[..]));

        // From another computer, or damaged: not opened, and put aside by the next one.
        std::fs::write(folder.join(FILE), b"abime").unwrap();
        assert_eq!(open(&folder), None);
        keep(&folder, &sealed).unwrap();
        assert_eq!(open(&folder).as_deref(), Some(&key[..]));
        let aside = std::fs::read(folder.join(format!("{FILE}.illisible-1.bak"))).unwrap();
        assert_eq!(aside, b"abime");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2, "nothing left half made");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
