"""Private operator settings. Never pass credentials in program arguments."""
import getpass
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import tempfile
import warnings


class Problem(Exception):
    """Safe operator-facing failure."""


def hidden(label):
    with warnings.catch_warnings():
        warnings.simplefilter("error", getpass.GetPassWarning)
        try:
            return getpass.getpass(label)
        except getpass.GetPassWarning:
            raise Problem("A private terminal is required.") from None


def protect(data, phrase, encrypt):
    # Dedicated temporary keyring. No changes to the user's GPG configuration.
    with tempfile.TemporaryDirectory() as home:
        read, write = os.pipe()
        with os.fdopen(read, "rb"), os.fdopen(write, "wb", buffering=0) as pipe:
            pipe.write(phrase.encode() + b"\n")
            pipe.close()
            cmd = ["gpg", "--no-options", "--homedir", home, "--no-autostart",
                   "--no-symkey-cache", "--batch", "--pinentry-mode", "loopback",
                   "--passphrase-fd", str(read)]
            if encrypt:
                cmd += ["--cipher-algo", "AES256", "--s2k-count", "65011712", "--symmetric"]
            else:
                cmd += ["--decrypt"]
            result = subprocess.run(cmd, input=data, pass_fds=(read,), capture_output=True)
    if result.returncode or not result.stdout:
        raise Problem("GnuPG failed. Check your passphrase and GnuPG installation.")
    return result.stdout


def keyring(reference, payload=None):
    action = ["lookup"] if payload is None else ["store", "--label=Quip operator settings"]
    result = subprocess.run(["secret-tool", *action, "application", "quip", "id", reference],
                            input=payload, capture_output=True)
    if result.returncode:
        raise Problem("Cannot access Secret Service. Check secret-tool and unlock your keyring.")
    return result.stdout


class Store:
    def __init__(self):
        self.home = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "quip"
        self.path = self.home / "settings"
        self.phrase = None

    def open(self, create=None, phrase=None):
        self.home.mkdir(mode=0o700, parents=True, exist_ok=True)
        info = self.home.lstat()
        if self.home.is_symlink() or info.st_uid != os.getuid() or info.st_mode & 0o077:
            raise Problem("Quip's config directory must be private and owned by this account.")
        if create:
            if self.path.exists():
                raise Problem("Settings exist. Use ./quip configure to preserve the database.")
            self.reference = secrets.token_hex(16) if create == "keyring" else None
        else:
            if not self.path.exists():
                raise Problem("Run ./quip setup first.")
            blob = self.path.read_bytes()
            self.reference = blob[8:].decode() if blob.startswith(b"keyring:") else None
        if self.reference is None:
            if not shutil.which("gpg"):
                raise Problem("GnuPG required. For a new installation with Secret Service use ./quip setup --store keyring.")
            self.phrase = hidden("Quip passphrase (12–256 characters): ") if phrase is None else phrase
            if not isinstance(self.phrase, str) or not 12 <= len(self.phrase) <= 256 or not self.phrase.isprintable():
                raise Problem("Use a single-line passphrase of 12–256 characters.")
            if create and phrase is None and self.phrase != hidden("Confirm passphrase: "):
                raise Problem("Passphrases differ.")
        elif not shutil.which("secret-tool"):
            raise Problem("Install secret-tool for Secret Service or use the default GnuPG store for new settings.")
        if create:
            return {}
        raw = keyring(self.reference) if self.reference else protect(blob, self.phrase, False)
        return json.loads(raw)

    def save(self, config, create=False):
        data = json.dumps(config).encode()
        if self.reference:
            keyring(self.reference, data)
            blob = b"keyring:" + self.reference.encode()
        else:
            blob = protect(data, self.phrase, True)
        with tempfile.NamedTemporaryFile(dir=self.home, delete=False) as temp:
            temp.write(blob)
        try:
            if create:
                os.link(temp.name, self.path)
            else:
                os.replace(temp.name, self.path)
        finally:
            Path(temp.name).unlink(missing_ok=True)
