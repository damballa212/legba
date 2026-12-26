//! Local operator state. The key stays on the service host, outside the database.
use super::{Failure, Result};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use ring::{
    aead, digest,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, OpenOptions},
    io::{IsTerminal, Write},
    path::PathBuf,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub type Settings = BTreeMap<String, String>;
#[derive(Clone)]
pub struct Store(pub PathBuf);

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| Failure::Storage)?;
    Ok(bytes)
}
fn now() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Failure::Storage)?
        .as_secs())
}
pub fn hash(text: &str) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, text.as_bytes()))
}
impl Store {
    pub fn open() -> Result<Self> {
        let path = env::var_os("QUIP_STATE_DIR")
            .map(PathBuf::from)
            .or_else(|| {
                env::var_os("XDG_CONFIG_HOME")
                    .map(PathBuf::from)
                    .or_else(|| env::var_os("HOME").map(|v| PathBuf::from(v).join(".config")))
                    .map(|p| p.join("quip"))
            })
            .ok_or(Failure::Storage)?;
        if !path.is_absolute() {
            return Err(Failure::Storage);
        }
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(&path)?;
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_dir() {
            return Err(Failure::Storage);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.mode() & 0o077 != 0 {
                return Err(Failure::Storage);
            }
        }
        Ok(Self(path))
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let tmp = self.0.join(Uuid::new_v4().simple().to_string());
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(tmp, self.0.join(name))?;
        Ok(())
    }
    fn cipher(&self, create: bool) -> Result<aead::LessSafeKey> {
        let path = self.0.join("instance.key");
        if create && !path.try_exists()? && !self.0.join("operator.bin").try_exists()? {
            self.write("instance.key", &random::<32>()?)?;
        }
        let key = aead::UnboundKey::new(&aead::AES_256_GCM, &fs::read(path)?)
            .map_err(|_| Failure::Storage)?;
        Ok(aead::LessSafeKey::new(key))
    }
    pub fn load(&self) -> Result<Settings> {
        let path = self.0.join("operator.bin");
        if !path.try_exists()? {
            if self.0.join("settings").try_exists()? {
                return Err(Failure::Input(
                    "Se detectó la configuración anterior. Haz una copia y ejecuta ./quip import antes de continuar.",
                ));
            }
            return Ok(Settings::new());
        }
        let mut data = fs::read(path)?;
        let (nonce, body) = data.split_at_mut_checked(12).ok_or(Failure::Storage)?;
        let bytes = self
            .cipher(false)?
            .open_in_place(
                aead::Nonce::try_assume_unique_for_key(nonce).map_err(|_| Failure::Storage)?,
                aead::Aad::from(b"quip-v1"),
                body,
            )
            .map_err(|_| Failure::Storage)?;
        serde_json::from_slice(bytes).map_err(|_| Failure::Storage)
    }
    pub fn save(&self, settings: &Settings) -> Result<()> {
        let mut body = serde_json::to_vec(settings).map_err(|_| Failure::Storage)?;
        let nonce = random::<12>()?;
        self.cipher(true)?
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::from(b"quip-v1"),
                &mut body,
            )
            .map_err(|_| Failure::Storage)?;
        self.write("operator.bin", &[nonce.as_slice(), &body].concat())
    }
    pub fn registered(&self) -> bool {
        self.0.join("owner").exists()
    }
    pub fn issue(&self) -> Result<()> {
        if !std::io::stdout().is_terminal() {
            return Err(Failure::Input("Usa una terminal privada e interactiva."));
        }
        if self.registered() {
            return Err(Failure::Input("Ya hay una cuenta de operador."));
        }
        let code = Uuid::new_v4().simple().to_string();
        self.write(
            "pair",
            format!("{} {}", now()? + 600, hash(&code)).as_bytes(),
        )?;
        println!("Código inicial de un uso (10 minutos) · {code}");
        Ok(())
    }
    pub fn login(&self, code: &str, password: &str) -> Result<()> {
        use subtle::ConstantTimeEq;
        if password.len() > 256 {
            return Err(Failure::Auth);
        }
        if self.registered() {
            let stored = fs::read_to_string(self.0.join("owner"))?;
            let parsed = PasswordHash::new(&stored).map_err(|_| Failure::Storage)?;
            return Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .map_err(|_| Failure::Auth);
        }
        let pair = fs::read_to_string(self.0.join("pair")).map_err(|_| Failure::Auth)?;
        let (expiry, expected) = pair.split_once(' ').ok_or(Failure::Auth)?;
        if expiry.parse::<u64>().unwrap_or_default() <= now()?
            || !bool::from(expected.as_bytes().ct_eq(hash(code.trim()).as_bytes()))
        {
            return Err(Failure::Auth);
        }
        if password.chars().count() < 12 {
            return Err(Failure::Input("Usa al menos 12 caracteres."));
        }
        let salt = SaltString::encode_b64(&random::<16>()?).map_err(|_| Failure::Storage)?;
        let encoded = Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map_err(|_| Failure::Storage)?;
        self.write("owner", encoded.to_string().as_bytes())?;
        fs::remove_file(self.0.join("pair"))?;
        Ok(())
    }
    pub fn import(&self) -> Result<()> {
        if self.0.join("operator.bin").try_exists()? {
            return Err(Failure::Input(
                "Ya existe configuración. No se sobrescribirá.",
            ));
        }
        let path = self.0.join("settings");
        let blob = fs::read(&path)?;
        let output = if let Some(id) = blob.strip_prefix(b"keyring:") {
            let id = std::str::from_utf8(id).map_err(|_| Failure::Storage)?;
            Command::new("secret-tool")
                .args(["lookup", "application", "quip", "id", id])
                .output()?
        } else {
            let phrase = rpassword::prompt_password("Frase de la configuración anterior: ")?;
            let home = tempfile::tempdir()?;
            let mut child = Command::new("gpg")
                .arg("--homedir")
                .arg(home.path())
                .args([
                    "--no-options",
                    "--no-autostart",
                    "--batch",
                    "--no-symkey-cache",
                    "--pinentry-mode",
                    "loopback",
                    "--passphrase-fd",
                    "0",
                    "--decrypt",
                ])
                .arg(path)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            writeln!(child.stdin.take().ok_or(Failure::Storage)?, "{phrase}")?;
            child.wait_with_output()?
        };
        if !output.status.success() {
            return Err(Failure::Storage);
        }
        let values: Settings =
            serde_json::from_slice(&output.stdout).map_err(|_| Failure::Storage)?;
        let filtered = super::settings::allowed(values);
        super::settings::parse(&filtered)?;
        self.save(&filtered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_credentials_require_import_before_initialization() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store(dir.path().into());
        assert!(store.load().unwrap().is_empty());
        let legacy = dir.path().join("settings");
        fs::write(&legacy, b"legacy fixture").unwrap();
        assert!(matches!(store.load(), Err(Failure::Input(_))));
        assert!(!dir.path().join("operator.bin").exists());
        assert!(!dir.path().join("instance.key").exists());
        store.save(&Settings::new()).unwrap();
        assert!(store.load().unwrap().is_empty());
        assert_eq!(fs::read(legacy).unwrap(), b"legacy fixture");
    }
    #[test]
    fn encrypted_state_rejects_corruption_and_missing_keys() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store(dir.path().into());
        let values = Settings::from([("test".into(), "private sentinel".into())]);
        store.save(&values).unwrap();
        assert_eq!(store.load().unwrap(), values);
        let file = dir.path().join("operator.bin");
        let mut bytes = fs::read(&file).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("private sentinel"));
        bytes[13] ^= 1;
        fs::write(file, bytes).unwrap();
        assert!(store.load().is_err());
        fs::remove_file(dir.path().join("instance.key")).unwrap();
        assert!(store.save(&values).is_err());
    }
}
