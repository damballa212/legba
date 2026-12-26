"""Explicit platform diagnostics and operator-invoked Telegram changes."""
import http.client
import json
import re

from .quip_store import Problem
from .quip_config import https_base


def request(host, path, headers, payload=None):
    # No redirects. Telegram embeds the token in the request path.
    connection = http.client.HTTPSConnection(host, timeout=12)
    try:
        body = json.dumps(payload) if payload is not None else None
        connection.request("POST" if body else "GET", path, body,
                           {"Content-Type": "application/json", "User-Agent": "Quip/1", **headers})
        response = connection.getresponse()
        if response.status != 200:
            raise Problem(f"{host} returned HTTP {response.status}. Check credentials and permissions.")
        return json.loads(response.read(8 * 1024 * 1024))
    except (http.client.HTTPException, OSError, ValueError):
        raise Problem(f"Cannot reach {host} or read its response.") from None
    finally:
        connection.close()


def check_provider(config):
    url = https_base(config["AI_BASE_URL"])
    catalog = request(url.netloc, url.path.rstrip("/") + "/models",
                      {"Authorization": "Bearer " + config["OPENAI_API_KEY"]})
    if not any(model.get("id") == config["AI_MODEL"] for model in catalog.get("data", [])):
        raise Problem("Model not found in the provider catalog. Check the model ID and access.")
    print("Primary model listed. This check does not verify generation access or billing.")


def telegram(config, method, **params):
    token = config.get("TELEGRAM_BOT_TOKEN")
    if not token:
        raise Problem("Run ./quip configure telegram first.")
    result = request("api.telegram.org", f"/bot{token}/{method}", {}, params)
    if result.get("ok") is not True:
        raise Problem(f"Telegram rejected {method}.")
    return result["result"]


def check_telegram(config, delete=False, disable=False):
    bot = telegram(config, "getMe")
    if disable and not bot.get("can_read_all_group_messages"):
        telegram(config, "setMySettings", can_read_all_group_messages=True)
        bot = telegram(config, "getMe")
    if not bot.get("can_read_all_group_messages"):
        print("Group privacy is on. For automatic translation use ./quip telegram --disable-privacy "
              "or @BotFather /setprivacy, then re-add the bot as needed.")
    if telegram(config, "getWebhookInfo").get("url"):
        if not delete:
            raise Problem("Webhook active. To switch to polling use ./quip telegram --delete-webhook.")
        telegram(config, "deleteWebhook", drop_pending_updates=False)
        if telegram(config, "getWebhookInfo").get("url"):
            raise Problem("Webhook still active.")
    print("Telegram token valid. No webhook active.")


def discord_id(config):
    if not config.get("DISCORD_BOT_TOKEN"):
        raise Problem("Run ./quip configure discord first.")
    bot = request("discord.com", "/api/v10/users/@me",
                  {"Authorization": "Bot " + config["DISCORD_BOT_TOKEN"]})
    if not bot.get("bot") or not re.fullmatch(r"[0-9]+", bot["id"]):
        raise Problem("Invalid Discord bot response.")
    return bot["id"]


def invite_template(config, platform):
    if platform == "telegram":
        name = telegram(config, "getMe")["username"]
        if not re.fullmatch(r"[A-Za-z0-9_]+", name):
            raise Problem("Invalid Telegram bot username.")
        return f"https://t.me/{name}?startgroup={{code}}"
    app = discord_id(config)
    return (f"https://discord.com/oauth2/authorize?client_id={app}"
            "&scope=bot%20applications.commands&permissions=84992\n"
            "In the target channel use /setup code:{code}")
