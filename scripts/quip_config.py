"""Interactive wizard and equivalent private JSON input."""
import re
from urllib.parse import urlsplit
import secrets

from .quip_store import Problem, hidden

OPENAI = "https://api.openai.com/v1"
PROVIDERS = {
    "openrouter": ("https://openrouter.ai/api/v1", "openai/gpt-4o-mini"),
    "openai": (OPENAI, "gpt-4o-mini"),
    "gemini": ("https://generativelanguage.googleapis.com/v1beta/openai", "gemini-2.5-flash"),
    "custom": ("", ""),
}
FALLBACKS = {"fallback": "TRANSLATION_FALLBACK", "fallback2": "TRANSLATION_FALLBACK2"}
SECTIONS = ("telegram", "discord", "ai", "voice", "database", "search", *FALLBACKS)


def https_base(base):
    url = urlsplit(base)
    if (url.scheme != "https" or not url.hostname or url.username is not None or url.query
            or url.fragment or "\\" in base or any(c.isspace() for c in base)
            or url.port == 0):
        raise Problem("Use a trusted HTTPS base URL without credentials, query or fragment.")
    return url


def wizard(config, section=None):
    answers = {}
    if section == "search" or section in FALLBACKS:
        action = input(f"Set or disable {section}? [set]: ").strip().lower() or "set"
        if action == "disable":
            if input(f"Disable {section} and remove its key? Type yes: ").strip().lower() != "yes":
                raise Problem("Cancelled. No settings changed.")
            return {"disable": "yes"}
        if action != "set":
            raise Problem("Choose set or disable.")
        if section == "search":
            print("Search sends queries to Tavily and may incur charges.")
            return {"key": hidden("Tavily API key: ").strip()}
    if not section or section == "telegram":
        print("Telegram: open @BotFather, use /newbot and copy the bot token.")
        answers["telegram"] = hidden("Telegram token (blank disables): ").strip()
        if answers["telegram"]:
            print("For automatic translation, tell participants the bot will read group messages "
                  "and send text to the provider. Review privacy with ./quip telegram.")
    if not section or section == "discord":
        print("Discord: https://discord.com/developers/applications → Bot. "
              "Enable Message Content Intent and copy the bot token.")
        answers["discord"] = hidden("Discord token (blank disables): ").strip()
    if not section or section == "ai" or section in FALLBACKS:
        print("Translations send text to this provider and can incur charges.")
        provider = input("Provider (openrouter/openai/gemini/custom) [openrouter]: ").strip().lower() or "openrouter"
        if provider not in PROVIDERS:
            raise Problem("Unknown provider.")
        answers["provider"] = provider
        if provider == "custom":
            answers["base_url"] = input("OpenAI-compatible HTTPS base URL without credentials: ").strip()
        default = PROVIDERS[provider][1]
        answers["model"] = input(f"Model ID [{default}]: ").strip() or default
        answers["key"] = hidden("Provider API key: ").strip()
    if not section or section == "voice":
        print("Optional voice sends recordings and text to OpenAI for transcription and speech.")
        answers["voice_key"] = hidden("OpenAI voice API key (blank disables): ").strip()
    if not section or section == "database":
        if not section or "POSTGRES_PASSWORD" not in config:
            print("For an existing database, back it up first. Startup migrates and purges expired data.")
            default = "keep existing" if section else "new local Docker database"
            answers["database_url"] = hidden(f"PostgreSQL URL (blank for {default}): ").strip()
        days = config.get("RETENTION_DAYS", "7")
        answers["retention_days"] = input(f"Retention days, 1–365 [{days}]: ").strip() or days
    return answers


def configure(previous, section, answers):
    config = previous.copy()
    if any(not isinstance(v, str) or not v.isprintable() for v in answers.values()):
        raise Problem("Settings must be single-line strings.")
    if section == "search" or section in FALLBACKS:
        if answers == {"disable": "yes"}:
            if section == "search":
                config.pop("TAVILY_API_KEY", None)
            else:
                for suffix in ("_API_KEY", "_MODEL", "_BASE_URL"):
                    config.pop(FALLBACKS[section] + suffix, None)
            return config
        if section == "search":
            key = answers.pop("key", "").strip()
            if not key:
                raise Problem("A Tavily API key is required.")
            config["TAVILY_API_KEY"] = key
    for platform in ("telegram", "discord"):
        if section and section != platform:
            continue
        key = platform.upper() + "_BOT_TOKEN"
        token = answers.pop(platform) if section else answers.pop(platform, "")
        if token:
            pattern = r"[0-9]+:[A-Za-z0-9_-]+" if platform == "telegram" else r"[A-Za-z0-9._-]+"
            if not re.fullmatch(pattern, token):
                raise Problem(f"Invalid {platform} token format.")
            config[key] = token
        else:
            config.pop(key, None)
    if not (config.get("TELEGRAM_BOT_TOKEN") or config.get("DISCORD_BOT_TOKEN")):
        raise Problem("Provide at least one bot token.")
    if not section or section == "ai" or section in FALLBACKS:
        provider = answers.pop("provider", "openrouter")
        if provider not in PROVIDERS:
            raise Problem("Unknown provider.")
        base, default = PROVIDERS[provider]
        if not base:
            base = answers.pop("base_url", "").rstrip("/")
        https_base(base)
        model = answers.pop("model", default).strip()
        key = answers.pop("key", "").strip()
        if not model or not key:
            raise Problem("A model ID and API key are required.")
        if section in FALLBACKS:
            prefix = FALLBACKS[section]
            config[prefix + "_MODEL"] = model
            config[prefix + "_BASE_URL"] = base
            config[prefix + "_API_KEY"] = key
        else:
            config.update(AI_ENABLED="true", AI_BASE_URL=base, AI_MODEL=model, OPENAI_API_KEY=key)
    if not section or section == "voice":
        voice = answers.pop("voice_key") if section else answers.pop("voice_key", "")
        for prefix in ("WHISPER", "TTS"):
            for suffix, value in (("_API_KEY", voice), ("_BASE_URL", OPENAI)):
                if voice:
                    config[prefix + suffix] = value
                else:
                    config.pop(prefix + suffix, None)
    if not section or section == "database":
        days = int(answers.pop("retention_days", previous.get("RETENTION_DAYS", "7")))
        if not 1 <= days <= 365:
            raise Problem("Retention must be 1–365 days.")
        config["RETENTION_DAYS"] = str(days)
        if "POSTGRES_PASSWORD" not in previous:
            database = answers.pop("database_url", "")
            if database:
                url = urlsplit(database)
                if url.scheme not in ("postgres", "postgresql") or not url.hostname or not url.path.strip("/"):
                    raise Problem("Expected a PostgreSQL URL including host and database.")
                config["DATABASE_URL"] = database
            elif not previous:
                password = secrets.token_hex(32)
                config["POSTGRES_PASSWORD"] = password
                config["DATABASE_URL"] = f"postgres://postgres:{password}@127.0.0.1:5432/legba"
    if answers:
        raise Problem("Unexpected settings for this section.")
    return config
