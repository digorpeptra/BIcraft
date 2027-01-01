//! Where a sign-in is remembered between sessions (docs/dev/sign-in.md, *Where sign-ins are kept*):
//! the refresh token, the provider's endpoints, the client id, the scopes and the account name of
//! one data source.
//!
//! - **Windows**: the Windows Credential Manager (generic credentials of the user, protected by
//!   the OS with the user's logon), through `windows-native-keyring-store`. A record is cut into
//!   chunks of at most [`CHUNK`] bytes, the Credential Manager's limit for one credential.
//! - **Elsewhere**: one file per source in `~/Library/Application Support/BIcraft/sign-ins`
//!   on macOS, `$XDG_CONFIG_HOME/bicraft/sign-ins` (else `~/.config/bicraft/sign-ins`) on Linux,
//!   the folder created `0700` and each file written `0600`, so
//!   only the user (and root) can read it. The file is not encrypted: a key stored beside it
//!   would protect nothing more than its permissions do. A portable copy (a `portable` file next to
//!   the executable, [`bicraft_env::Placement`]) keeps sign-ins here too, never in its `data`
//!   folder: a removable drive may not keep owner-only permissions, and tokens should not travel.
//! - [`MemoryStore`] for tests and for callers that keep nothing.
//!
//! Records are keyed by a SHA-256 of the data source's kind and normalized name, so no URL or
//! server name appears in a credential's or file's name. Nothing here logs or returns a token;
//! errors name the store and the operation only.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};

use crate::b64;
use crate::signin::{Client, Endpoints, Token};

/// Largest record kept (bytes).
pub const MAX_RECORD: usize = 32 * 1024;
/// Bytes per Windows credential (the Credential Manager's blob limit is 2560).
pub const CHUNK: usize = 2400;

/// A remembered sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub client: Client,
    pub refresh: Token,
    pub account: Option<String>,
}

impl Saved {
    fn to_bytes(&self) -> Vec<u8> {
        json!({
            "v": 1,
            "authorize": self.client.endpoints.authorize,
            "token": self.client.endpoints.token,
            "device": self.client.endpoints.device,
            "client_id": self.client.client_id,
            "scopes": self.client.scopes,
            "refresh_token": self.refresh.expose(),
            "account": self.account,
        })
        .to_string()
        .into_bytes()
    }

    fn from_bytes(b: &[u8]) -> Option<Self> {
        let o: Map<String, Value> = serde_json::from_slice(b).ok()?;
        let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
        let endpoints = Endpoints {
            authorize: s("authorize")?,
            token: s("token")?,
            device: s("device"),
        };
        let scopes = o
            .get("scopes")?
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let client = Client::new(endpoints, &s("client_id")?, scopes).ok()?;
        let refresh = s("refresh_token").filter(|t| !t.is_empty())?;
        Some(Self {
            client,
            refresh: Token::new(&refresh),
            account: s("account"),
        })
    }
}

/// The name a source's record is kept under: hex SHA-256 of `kind` and `source`.
pub fn record_name(kind: &str, source: &str) -> String {
    let d = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, format!("{kind}\n{source}").as_bytes());
    b64::hex(d.as_ref())
}

/// A place sign-ins are remembered.
pub trait TokenStore: Send + Sync {
    /// What it is, for messages (`Windows Credential Manager`, a folder, `memory`).
    fn describe(&self) -> String;
    /// The bytes of a record, of whatever kind (the network's proxy is one: docs/dev/proxy.md).
    fn load_bytes(&self, name: &str) -> Result<Option<Vec<u8>>, String>;
    /// Keeps a record, [`MAX_RECORD`] bytes at most.
    fn save_bytes(&self, name: &str, bytes: &[u8]) -> Result<(), String>;
    fn load(&self, name: &str) -> Result<Option<Saved>, String> {
        Ok(self.load_bytes(name)?.and_then(|b| Saved::from_bytes(&b)))
    }
    fn save(&self, name: &str, saved: &Saved) -> Result<(), String> {
        self.save_bytes(name, &saved.to_bytes())
    }
    /// Whether there was a record.
    fn delete(&self, name: &str) -> Result<bool, String>;
    /// How many records it holds; `None`: it does not say.
    fn count(&self) -> Option<usize> {
        None
    }
}

/// Records in memory only (tests, or nothing remembered).
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, Vec<u8>>>);

impl MemoryStore {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Vec<u8>>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    /// How many records it holds.
    pub fn len(&self) -> usize {
        self.map().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether any record holds `needle` in its bytes (tests: a token must not be kept there).
    pub fn contains_bytes(&self, needle: &str) -> bool {
        self.map()
            .values()
            .any(|v| v.windows(needle.len().max(1)).any(|w| w == needle.as_bytes()))
    }
}

impl TokenStore for MemoryStore {
    fn describe(&self) -> String {
        "memory".into()
    }

    fn load_bytes(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.map().get(name).cloned())
    }

    fn save_bytes(&self, name: &str, b: &[u8]) -> Result<(), String> {
        if b.len() > MAX_RECORD {
            return Err("the sign-in is too large to remember".into());
        }
        self.map().insert(name.to_string(), b.to_vec());
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<bool, String> {
        Ok(self.map().remove(name).is_some())
    }

    fn count(&self) -> Option<usize> {
        Some(self.len())
    }
}

/// The user's own store on this OS: the Windows Credential Manager, else the sign-ins folder.
pub fn os_store() -> Arc<dyn TokenStore> {
    #[cfg(windows)]
    {
        Arc::new(windows::CredentialManager)
    }
    #[cfg(not(windows))]
    {
        Arc::new(files::FileStore::default_dir())
    }
}

#[cfg(windows)]
mod windows {
    //! The Windows Credential Manager, through `windows-native-keyring-store` (generic
    //! credentials named `<record>.<chunk>.bicraft-sign-in`).

    use keyring_core::Error;
    use keyring_core::api::CredentialStoreApi;

    use super::{CHUNK, MAX_RECORD, TokenStore};

    const SERVICE: &str = "bicraft-sign-in";
    /// Most chunks of one record.
    const MAX_CHUNKS: usize = MAX_RECORD.div_ceil(CHUNK);

    pub struct CredentialManager;

    /// A keyring error without its payload (which may hold the secret's bytes).
    fn describe(e: &Error) -> &'static str {
        match e {
            Error::PlatformFailure(_) => "the Credential Manager failed",
            Error::NoStorageAccess(_) => "the Credential Manager cannot be reached",
            Error::NoEntry => "no such credential",
            Error::BadEncoding(_) | Error::BadDataFormat(..) => "a stored credential is not readable",
            Error::TooLong(..) => "the credential is too long",
            _ => "the Credential Manager refused the request",
        }
    }

    fn entry(name: &str, chunk: usize) -> Result<keyring_core::Entry, String> {
        let store = windows_native_keyring_store::Store::new()
            .map_err(|e| format!("Windows Credential Manager: {}", describe(&e)))?;
        store
            .build(SERVICE, &format!("{name}.{chunk}"), None)
            .map_err(|e| format!("Windows Credential Manager: {}", describe(&e)))
    }

    /// The chunk's bytes, `None` when it does not exist.
    fn read(name: &str, chunk: usize) -> Result<Option<Vec<u8>>, String> {
        match entry(name, chunk)?.get_secret() {
            Ok(b) => Ok(Some(b)),
            Err(Error::NoEntry) => Ok(None),
            Err(e) => Err(format!("Windows Credential Manager: {}", describe(&e))),
        }
    }

    impl TokenStore for CredentialManager {
        fn describe(&self) -> String {
            "Windows Credential Manager".into()
        }

        fn load_bytes(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
            let Some(first) = read(name, 0)? else {
                return Ok(None);
            };
            let Some((&count, head)) = first.split_first() else {
                return Ok(None);
            };
            let count = usize::from(count);
            if count == 0 || count > MAX_CHUNKS {
                return Ok(None);
            }
            let mut bytes = head.to_vec();
            for i in 1..count {
                match read(name, i)? {
                    Some(b) => bytes.extend_from_slice(&b),
                    None => return Ok(None),
                }
            }
            Ok(Some(bytes))
        }

        fn save_bytes(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
            if bytes.len() > MAX_RECORD {
                return Err("the sign-in is too large to remember".into());
            }
            // chunk 0 starts with the count of chunks
            let first = CHUNK.saturating_sub(1);
            let rest = bytes.get(first..).unwrap_or_default();
            let count = 1usize.saturating_add(rest.len().div_ceil(CHUNK));
            let count_byte =
                u8::try_from(count).map_err(|_| "the sign-in is too large to remember".to_string())?;
            let mut head = vec![count_byte];
            head.extend_from_slice(bytes.get(..first.min(bytes.len())).unwrap_or_default());
            entry(name, 0)?
                .set_secret(&head)
                .map_err(|e| format!("Windows Credential Manager: {}", describe(&e)))?;
            for (i, c) in rest.chunks(CHUNK).enumerate() {
                entry(name, i.saturating_add(1))?
                    .set_secret(c)
                    .map_err(|e| format!("Windows Credential Manager: {}", describe(&e)))?;
            }
            // chunks of a longer record saved before
            for i in count..MAX_CHUNKS {
                let _ = entry(name, i).map(|e| e.delete_credential());
            }
            Ok(())
        }

        fn delete(&self, name: &str) -> Result<bool, String> {
            let mut any = false;
            for i in 0..MAX_CHUNKS {
                match entry(name, i)?.delete_credential() {
                    Ok(()) => any = true,
                    Err(Error::NoEntry) => {}
                    Err(e) => return Err(format!("Windows Credential Manager: {}", describe(&e))),
                }
            }
            Ok(any)
        }
    }
}

#[cfg(not(windows))]
pub mod files {
    //! One owner-only file per record.

    #[cfg(unix)]
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use std::path::PathBuf;

    use super::{MAX_RECORD, TokenStore};

    pub struct FileStore {
        dir: Option<PathBuf>,
    }

    impl FileStore {
        /// `sign-ins` in the user's own settings folder, also in portable mode:
        /// `~/Library/Application Support/BIcraft/sign-ins` on macOS,
        /// `$XDG_CONFIG_HOME/bicraft/sign-ins` (else `$HOME/.config/bicraft/sign-ins`) elsewhere.
        pub fn default_dir() -> Self {
            let user = bicraft_env::app_dir_for(
                bicraft_env::Os::current(),
                bicraft_env::Folder::Config,
                bicraft_env::var_os,
            );
            Self {
                dir: user.map(|b| b.join("sign-ins")),
            }
        }

        pub fn new(dir: PathBuf) -> Self {
            Self { dir: Some(dir) }
        }

        fn path(&self, name: &str) -> Result<PathBuf, String> {
            let dir = self
                .dir
                .as_ref()
                .ok_or_else(|| "no home folder to remember sign-ins in (HOME is not set)".to_string())?;
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("not a sign-in record name".into());
            }
            Ok(dir.join(format!("{name}.json")))
        }
    }

    impl TokenStore for FileStore {
        fn describe(&self) -> String {
            match &self.dir {
                Some(d) => d.display().to_string(),
                None => "no folder".into(),
            }
        }

        fn load_bytes(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
            if self.dir.is_none() {
                return Ok(None);
            }
            let path = self.path(name)?;
            match std::fs::read(&path) {
                Ok(b) if b.len() <= MAX_RECORD => Ok(Some(b)),
                Ok(_) => Ok(None),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(format!(
                    "cannot read a remembered sign-in in {} ({e})",
                    self.describe()
                )),
            }
        }

        /// Where a file cannot be its owner's alone (WebAssembly), nothing is remembered.
        #[cfg(not(unix))]
        fn save_bytes(&self, _name: &str, _bytes: &[u8]) -> Result<(), String> {
            Err("this system has no file that its owner alone can read".into())
        }

        #[cfg(unix)]
        fn save_bytes(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
            let path = self.path(name)?;
            if bytes.len() > MAX_RECORD {
                return Err("the sign-in is too large to remember".into());
            }
            let fail =
                |e: std::io::Error| format!("cannot remember the sign-in in {} ({e})", self.describe());
            let dir = path.parent().ok_or_else(|| "no folder".to_string())?;
            std::fs::create_dir_all(dir).map_err(fail)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(fail)?;
            let tmp = path.with_extension("tmp");
            let _ = std::fs::remove_file(&tmp);
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)
                .map_err(fail)?;
            f.write_all(bytes).and_then(|()| f.sync_all()).map_err(fail)?;
            drop(f);
            std::fs::rename(&tmp, &path).map_err(fail)
        }

        fn delete(&self, name: &str) -> Result<bool, String> {
            let path = self.path(name)?;
            match std::fs::remove_file(&path) {
                Ok(()) => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(format!("cannot forget the sign-in in {} ({e})", self.describe())),
            }
        }

        fn count(&self) -> Option<usize> {
            let files = std::fs::read_dir(self.dir.as_ref()?)
                .into_iter()
                .flatten()
                .flatten();
            let records = files.filter(|f| f.path().extension().is_some_and(|x| x == "json"));
            Some(records.count())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(refresh: &str) -> Saved {
        Saved {
            client: Client::new(
                Endpoints::entra("https://login.example.com", "t").unwrap(),
                "cid",
                vec!["https://db.example/.default".into()],
            )
            .unwrap(),
            refresh: Token::new(refresh),
            account: Some("a@b.example".into()),
        }
    }

    #[test]
    fn records_round_trip() {
        let m = MemoryStore::default();
        let name = record_name("web", "https://h/a");
        assert_eq!(name.len(), 64);
        assert_ne!(name, record_name("sqlserver", "https://h/a"));
        assert!(m.load(&name).unwrap().is_none());
        m.save(&name, &saved("rt-1")).unwrap();
        assert_eq!(m.load(&name).unwrap(), Some(saved("rt-1")));
        assert!(m.delete(&name).unwrap());
        assert!(!m.delete(&name).unwrap());
        assert!(Saved::from_bytes(b"{\"v\":1}").is_none());
        assert!(Saved::from_bytes(b"\xff").is_none());
        assert!(m.save(&name, &saved(&"x".repeat(MAX_RECORD))).is_err());
    }

    /// The user's Credential Manager: a record of this test only, longer than one credential,
    /// written, read, shortened and removed.
    #[cfg(windows)]
    #[test]
    fn credential_manager_round_trip_in_chunks() {
        let s = os_store();
        let name = record_name("test", &format!("bicraft-signin-test-{}", std::process::id()));
        let long = "r".repeat(CHUNK * 2 + 17);
        s.save(&name, &saved(&long)).unwrap();
        assert_eq!(s.load(&name).unwrap(), Some(saved(&long)));
        s.save(&name, &saved("short")).unwrap();
        assert_eq!(s.load(&name).unwrap(), Some(saved("short")));
        assert!(s.delete(&name).unwrap());
        assert!(s.load(&name).unwrap().is_none());
        assert!(!s.delete(&name).unwrap());
    }

    #[cfg(not(windows))]
    #[test]
    fn files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::tempdir::TempDir::new("signin");
        let s = files::FileStore::new(dir.join("sign-ins"));
        let name = record_name("web", "https://h/a");
        s.save(&name, &saved("rt-file")).unwrap();
        let path = dir.join("sign-ins").join(format!("{name}.json"));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(s.load(&name).unwrap(), Some(saved("rt-file")));
        assert!(s.delete(&name).unwrap());
        assert!(s.load("../x").is_err());
    }
}
