"""Local Quip operator CLI. Python 3.10+, POSIX."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

from .quip_config import SECTIONS, configure, wizard
from .quip_platform import check_provider, check_telegram, discord_id, invite_template
from .quip_store import Problem, Store

ROOT = Path(__file__).resolve().parents[1]


def parse(argv):
    parser = argparse.ArgumentParser(prog="./quip", description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("setup", "configure"):
        cmd = commands.add_parser(name, help="Create settings" if name == "setup" else "Update one section")
        if name == "setup":
            cmd.add_argument("--store", choices=["gpg", "keyring"], default="gpg")
        else:
            cmd.add_argument("section", choices=SECTIONS)
        cmd.add_argument("--stdin-json", action="store_true", help="Read private JSON via pipe")
    commands.add_parser("run", help="Start Quip with an available database")
    commands.add_parser("up", help="Start managed PostgreSQL if needed, then run Quip")
    commands.add_parser("docker", help="Start Quip and managed PostgreSQL in Docker")
    commands.add_parser("stop", help="Stop the managed Docker services and preserve their data")
    doctor = commands.add_parser("doctor", help="Check local configuration and tools")
    doctor.add_argument("--online", action="store_true", help="Also verify bot tokens with their platforms")
    doctor.add_argument("--provider", action="store_true", help="Check the primary provider model catalog")
    telegram = commands.add_parser("telegram", help="Check Telegram and optionally update bot settings")
    telegram.add_argument("--delete-webhook", action="store_true", help="Switch to polling, keep pending updates")
    telegram.add_argument("--disable-privacy", action="store_true", help="Allow reading all group messages")
    invite = commands.add_parser("invite", help="Create a private invitation for a configured bot")
    invite.add_argument("platform", choices=["telegram", "discord"])
    mode = commands.add_parser("mode", help="Read or update installation access")
    mode.add_argument("access", nargs="?", choices=["private", "public"])
    commands.add_parser("links", help="Show linked chats and channels")
    commands.add_parser("unlink", help="Remove a link").add_argument("scope")
    return parser.parse_args(argv)


def edit(store, options):
    create = options.command == "setup"
    answers = None
    phrase = None
    if options.stdin_json:
        if sys.stdin.isatty():
            raise Problem("Pipe a private JSON object or omit --stdin-json.")
        answers = json.load(sys.stdin)
        if not isinstance(answers, dict):
            raise Problem("Expected a JSON object.")
        phrase = answers.pop("passphrase", "")
    current = store.open(options.store if create else None, phrase)
    section = None if create else options.section
    if answers is None:
        answers = wizard(current, section)
    settings = configure(current, section, answers)
    store.save(settings, create=create)
    print("Settings saved. Check bot tokens with ./quip doctor --online.")
    if create:
        print("Start with ./quip up or ./quip docker." if "POSTGRES_PASSWORD" in settings
              else "Start with ./quip run.")
        print("Then in another private terminal use ./quip invite " +
              ("telegram" if "TELEGRAM_BOT_TOKEN" in settings else "discord") + ".")
    else:
        print("Restart Quip to apply the changes.")


COMPOSE = ["docker", "compose", "--env-file", os.devnull, "-p", "quip", "-f", "docker-compose.yml"]


def environment(*prefixes):
    names = ("HOME", "PATH", "LANG", "TMPDIR", "USER", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME",
             "DBUS_SESSION_BUS_ADDRESS", "SSH_AUTH_SOCK")
    return {k: v for k, v in os.environ.items() if k in names or k.startswith(prefixes)}


def compose(config, bot):
    if not config.get("POSTGRES_PASSWORD"):
        raise Problem("External database configured. Use ./quip run.")
    env = dict(environment("DOCKER_"), POSTGRES_PASSWORD=config["POSTGRES_PASSWORD"])
    args = COMPOSE.copy()
    if bot:
        env.update(config, QUIP_MANAGED="1")
        args += ["--profile", "bot", "up", "--build", "-d", "--wait", "bot"]
    else:
        args += ["up", "-d", "--wait", "postgres"]
    subprocess.run(args, cwd=ROOT, env=env, check=True)


def rust(config, args):
    if args and config.get("POSTGRES_PASSWORD") and shutil.which("docker"):
        docker_env = dict(environment("DOCKER_"), POSTGRES_PASSWORD=config["POSTGRES_PASSWORD"])
        compose_bot = [*COMPOSE, "--profile", "bot"]
        status = subprocess.run([*compose_bot, "ps", "--status", "running", "-q", "bot"],
                                cwd=ROOT, env=docker_env, check=True, capture_output=True)
        if status.stdout.strip():
            result = subprocess.run([*compose_bot, "exec", "-T", "bot", "legba", *args],
                                    cwd=ROOT, env=docker_env, stdout=subprocess.PIPE, check=True)
            return result.stdout.decode().strip()
    # Compile before injecting secrets, so build scripts do not inherit them.
    target = ROOT / os.environ.get("CARGO_TARGET_DIR", "target")
    subprocess.run(["cargo", "build", "--locked", "--bin", "legba", "--target-dir", target],
                   cwd=ROOT, env=environment("CARGO_", "RUST", "CC_", "PKG_CONFIG"), check=True)
    binary = target / "debug/legba"
    env = dict(environment(), QUIP_MANAGED="1", DATABASE_URL=config["DATABASE_URL"])
    if not args:
        env.update(config)
        env.pop("POSTGRES_PASSWORD", None)
        os.chdir(ROOT)
        os.execve(binary, [str(binary)], env)
    result = subprocess.run([binary, *args], cwd=ROOT, env=env, stdout=subprocess.PIPE, check=True)
    return result.stdout.decode().strip()


def doctor(config, online, provider=False):
    print("Private settings loaded.")
    for program in ("cargo", "docker", "ffmpeg"):
        print(f"{program}: {'available' if shutil.which(program) else 'not found'}")
    if provider:
        check_provider(config)
    if online:
        if config.get("TELEGRAM_BOT_TOKEN"):
            check_telegram(config)
        if config.get("DISCORD_BOT_TOKEN"):
            discord_id(config)
            print("Discord token valid. Check Message Content Intent in the Developer Portal.")


def dispatch(options):
    cmd = options.command
    store = Store()
    if cmd in ("setup", "configure"):
        return edit(store, options)
    config = store.open()
    if cmd == "doctor":
        return doctor(config, options.online, options.provider)
    if cmd == "telegram":
        return check_telegram(config, options.delete_webhook, options.disable_privacy)
    if cmd == "stop":
        if not config.get("POSTGRES_PASSWORD"):
            raise Problem("External database configured. Stop the foreground process with Ctrl+C.")
        env = dict(environment("DOCKER_"), POSTGRES_PASSWORD=config["POSTGRES_PASSWORD"])
        return subprocess.run([*COMPOSE, "--profile", "bot", "stop"], cwd=ROOT, env=env, check=True)
    if cmd == "docker":
        return compose(config, True)
    if cmd == "up" and "POSTGRES_PASSWORD" in config:
        compose(config, False)
    if cmd in ("up", "run"):
        return rust(config, [])
    if cmd == "invite":
        if not sys.stdout.isatty():
            raise Problem("Display invitation codes in a private terminal only.")
        template = invite_template(config, options.platform)
        code = rust(config, ["invite", options.platform])
        if not re.fullmatch(r"[a-fA-F0-9]{32}", code):
            raise Problem("Unexpected invitation response.")
        print(template.format(code=code))
    elif cmd == "mode":
        if options.access == "public":
            print("Public enrollment allows new groups to use your paid provider accounts. "
                  "Set spending limits with each provider.", file=sys.stderr)
        print(rust(config, ["mode", options.access] if options.access else ["mode"]))
    elif cmd == "links":
        print(rust(config, ["links"]))
    elif cmd == "unlink":
        print(rust(config, ["unlink", options.scope]))


def main(argv=None):
    try:
        dispatch(parse(argv))
        return 0
    except Problem as error:
        print(error, file=sys.stderr)
    except FileNotFoundError as error:
        tool = error.filename if error.filename in ("gpg", "secret-tool", "docker", "cargo") else "file"
        print(f"Missing required {tool}. Check installation.", file=sys.stderr)
    except (KeyboardInterrupt, EOFError):
        print("Cancelled.", file=sys.stderr)
    except subprocess.CalledProcessError:
        print("Command failed. Check prerequisites and database availability.", file=sys.stderr)
    except (OSError, TypeError, ValueError, KeyError, AttributeError):
        print("Invalid input or unavailable settings. Check your configuration.", file=sys.stderr)
    return 1
