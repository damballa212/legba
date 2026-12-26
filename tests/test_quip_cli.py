"""Offline tests of the operator console, using only synthetic credentials."""
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from scripts import quip_cli as cli
from scripts.quip_config import configure, wizard
from scripts.quip_platform import check_telegram, invite_template
from scripts.quip_store import Problem, Store

FAKE = {"telegram": "123:fake", "key": "test-value-only", "discord": "fake.bot.token"}
PHRASE = "synthetic passphrase only"


class QuipTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        env = patch.dict(os.environ, XDG_CONFIG_HOME=temp.name)
        env.start()
        self.addCleanup(env.stop)

    @unittest.skipUnless(shutil.which("gpg"), "GnuPG unavailable")
    def test_private_setup_update_and_wrong_password(self):
        def run(*args, success=True, **fields):
            proc = subprocess.run([cli.ROOT / "quip", *args, "--stdin-json"],
                                  input=json.dumps({"passphrase": PHRASE, **fields}),
                                  text=True, capture_output=True, cwd=self.root)
            for value in (*FAKE.values(), PHRASE):
                self.assertNotIn(value, proc.stdout + proc.stderr)
            self.assertEqual(proc.returncode, 0 if success else 1, proc.stderr)
        run("setup", **FAKE)
        store = Store()
        data = store.path.read_bytes()
        for value in (*FAKE.values(), PHRASE):
            self.assertNotIn(value.encode(), data)
        self.assertFalse(store.path.stat().st_mode & 0o077)
        self.assertFalse((self.root / ".env").exists())
        before = store.open(phrase=PHRASE)
        self.assertIn(before["POSTGRES_PASSWORD"], before["DATABASE_URL"])
        run("setup", success=False, **FAKE)
        run("configure", "telegram", telegram="321:new", success=False, passphrase="bad passphrase")
        self.assertEqual(data, store.path.read_bytes())
        run("configure", "telegram", telegram="321:new")
        self.assertEqual(store.open(phrase=PHRASE), dict(before, TELEGRAM_BOT_TOKEN="321:new"))

    @patch("scripts.quip_store.shutil.which", return_value="/example/secret-tool")
    def test_keyring_and_hidden_prompts(self, which):
        commands = []

        def keyring(args, **options):
            commands.append((args, options["input"]))
            return subprocess.CompletedProcess(args, 0, stdout=commands[0][1])

        with patch("scripts.quip_store.subprocess.run", side_effect=keyring), \
                patch("scripts.quip_config.hidden", side_effect=["123:fake", "", FAKE["key"], "", ""]), \
                patch("builtins.input", return_value=""), redirect_stdout(StringIO()) as output:
            self.assertEqual(cli.main(["setup", "--store", "keyring"]), 0)
            store = Store()
            self.assertEqual(store.open()["TELEGRAM_BOT_TOKEN"], FAKE["telegram"])
        self.assertIn("store", commands[0][0])
        self.assertIn("lookup", commands[1][0])
        for value in FAKE.values():
            self.assertNotIn(value, str([c[0] for c in commands]) + output.getvalue() + store.path.read_text())

    def test_provider_and_external_database(self):
        for provider, host in (("openrouter", "openrouter.ai"), ("openai", "api.openai.com"),
                               ("gemini", "generativelanguage.googleapis.com")):
            config = configure({}, None, dict(FAKE, provider=provider, database_url="postgres://db/example"))
            self.assertIn(host, config["AI_BASE_URL"])
            self.assertNotIn("POSTGRES_PASSWORD", config)
            self.assertNotIn("WHISPER_API_KEY", config)
            config = configure(config, "voice", {"voice_key": "test-voice"})
            self.assertEqual(config["TTS_API_KEY"], "test-voice")
            self.assertNotIn("TTS_API_KEY", configure(config, "voice", {"voice_key": ""}))
        for url in ("http://example.test", "https://user:password@example.test"):
            with self.assertRaises(Problem):
                configure({}, None, dict(FAKE, provider="custom", base_url=url, model="model"))
        with self.assertRaises(Problem):
            configure({}, None, dict(FAKE, PATH="override"))

    @patch("scripts.quip_platform.telegram")
    def test_telegram_read_only_and_explicit_changes(self, api):
        api.side_effect = [{}, {"url": "existing"}]
        with redirect_stdout(StringIO()), self.assertRaises(Problem):
            check_telegram({})
        self.assertEqual([call.args[1] for call in api.call_args_list], ["getMe", "getWebhookInfo"])
        api.reset_mock()
        api.side_effect = [{}, True, {"can_read_all_group_messages": True}, {"url": "old"}, True, {}]
        with redirect_stdout(StringIO()):
            check_telegram({}, delete=True, disable=True)
        api.assert_any_call({}, "deleteWebhook", drop_pending_updates=False)
        api.assert_any_call({}, "setMySettings", can_read_all_group_messages=True)

    @patch("scripts.quip_platform.request")
    def test_invites(self, api):
        api.side_effect = [{"ok": True, "result": {"username": "example_bot"}}, {"id": "12", "bot": True}]
        config = configure({}, None, FAKE.copy())
        self.assertEqual(invite_template(config, "telegram"), "https://t.me/example_bot?startgroup={code}")
        discord = invite_template(config, "discord")
        self.assertIn("client_id=12", discord)
        self.assertIn("/setup code:{code}", discord)

    @patch("scripts.quip_cli.subprocess.run")
    def test_compose_private_environment(self, run):
        config = configure({}, None, FAKE.copy())
        with patch.object(cli.Store, "open", return_value=config):
            cli.dispatch(cli.parse(["stop"]))
        self.assertEqual(run.call_args.args[0][-1], "stop")
        self.assertNotIn("TELEGRAM_BOT_TOKEN", run.call_args.kwargs["env"])
        cli.compose(config, False)
        self.assertNotIn("TELEGRAM_BOT_TOKEN", run.call_args.kwargs["env"])
        cli.compose(config, True)
        self.assertEqual(run.call_args.kwargs["env"]["TELEGRAM_BOT_TOKEN"], FAKE["telegram"])
        self.assertIn(os.devnull, run.call_args.args[0])
        for value in FAKE.values():
            self.assertNotIn(value, str(run.call_args.args))

    @patch("scripts.quip_store.shutil.which", return_value="/example/gpg")
    def test_interrupted_setup_and_non_private_directory(self, which):
        with patch("scripts.quip_store.hidden", side_effect=KeyboardInterrupt), redirect_stderr(StringIO()):
            self.assertEqual(cli.main(["setup"]), 1)
        store = Store()
        self.assertFalse(store.path.exists())
        store.home.chmod(0o755)
        with self.assertRaises(Problem):
            store.open("keyring")

    @patch("scripts.quip_cli.subprocess.run")
    @patch("scripts.quip_cli.shutil.which", return_value="/example/docker")
    def test_operator_in_running_container(self, which, run):
        run.side_effect = [subprocess.CompletedProcess([], 0, b"container"),
                           subprocess.CompletedProcess([], 0, b"private\n")]
        self.assertEqual(cli.rust(configure({}, None, FAKE.copy()), ["mode"]), "private")
        self.assertEqual(run.call_args.args[0][-5:], ["exec", "-T", "bot", "legba", "mode"])
        self.assertNotIn("OPENAI_API_KEY", run.call_args.kwargs["env"])

    @patch("scripts.quip_cli.subprocess.run")
    def test_operator_environment_and_target(self, run):
        run.return_value = subprocess.CompletedProcess([], 0, b"public\n")
        config = configure({}, None, dict(FAKE, database_url="postgres://db/example"))
        with patch.dict(os.environ, TELEGRAM_WEBHOOK_SECRET="inherited", CARGO_TARGET_DIR=str(self.root)):
            self.assertEqual(cli.rust(config, ["mode", "public"]), "public")
        build, command = run.call_args_list
        self.assertNotIn("DATABASE_URL", build.kwargs["env"])
        self.assertEqual(command.args[0][0], self.root / "debug/legba")
        self.assertEqual(command.kwargs["env"]["QUIP_MANAGED"], "1")
        for call in (build, command):
            for name in ("OPENAI_API_KEY", "TELEGRAM_WEBHOOK_SECRET", "DISCORD_BOT_TOKEN"):
                self.assertNotIn(name, call.kwargs["env"])

    def test_optional_search_and_fallbacks(self):
        primary = configure({}, None, FAKE.copy())
        new = configure(primary, "search", {"key": "search-test"})
        self.assertEqual(new["TAVILY_API_KEY"], "search-test")
        self.assertEqual(configure(new, "search", {"disable": "yes"}), primary)
        with self.assertRaises(Problem):
            configure(new, "search", {"key": ""})
        for section in ("fallback", "fallback2"):
            prefix = "TRANSLATION_" + section.upper()
            answers = {"key": "test-secondary", "provider": "custom",
                       "model": "example", "base_url": "https://example.test/v1"}
            updated = configure(new, section, answers.copy())
            self.assertEqual(updated[prefix + "_API_KEY"], answers["key"])
            self.assertEqual(updated[prefix + "_BASE_URL"], answers["base_url"])
            self.assertEqual(updated[prefix + "_MODEL"], answers["model"])
            self.assertEqual(configure(updated, section, {"disable": "yes"}), new)
            with self.assertRaises(Problem):
                configure(new, section, dict(answers, key=""))
            with self.assertRaises(Problem):
                configure(new, section, dict(answers, base_url="http://example.test"))
            with patch("builtins.input", side_effect=["disable", ""]), self.assertRaises(Problem):
                wizard(updated, section)
            with patch("builtins.input", side_effect=["disable", "yes"]):
                self.assertEqual(wizard(updated, section), {"disable": "yes"})

    @patch("scripts.quip_platform.http.client.HTTPSConnection")
    @patch("scripts.quip_cli.Store.open")
    def test_provider_catalog_only_when_requested(self, load, connection):
        config = configure({}, None, FAKE.copy())
        load.return_value = config
        response = connection.return_value.getresponse.return_value
        response.status = 200
        response.read.return_value = json.dumps({"data": [{"id": config["AI_MODEL"]}]}).encode()
        with redirect_stdout(StringIO()) as output, redirect_stderr(StringIO()) as errors:
            self.assertEqual(cli.main(["doctor"]), 0)
            connection.assert_not_called()
            self.assertEqual(cli.main(["doctor", "--provider"]), 0)
            connection.assert_called_once_with("openrouter.ai", timeout=12)
            method, path, body, headers = connection.return_value.request.call_args.args
            self.assertEqual((method, path, body), ("GET", "/api/v1/models", None))
            self.assertEqual(headers["Authorization"], "Bearer " + FAKE["key"])
            response.read.return_value = b'{"data":[{"id":"unknown"}]}'
            self.assertEqual(cli.main(["doctor", "--provider"]), 1)
            response.status = 302
            self.assertEqual(cli.main(["doctor", "--provider"]), 1)
            self.assertEqual(connection.call_count, 3)
            config["AI_BASE_URL"] = "http://example.test"
            self.assertEqual(cli.main(["doctor", "--provider"]), 1)
            self.assertEqual(connection.call_count, 3)
        self.assertNotIn(FAKE["key"], output.getvalue() + errors.getvalue())

    def test_fail_closed_missing_store(self):
        with redirect_stderr(StringIO()) as error:
            self.assertEqual(cli.main(["doctor"]), 1)
        self.assertIn("setup", error.getvalue())


if __name__ == "__main__":
    unittest.main()
