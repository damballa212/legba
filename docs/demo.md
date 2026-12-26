# Offline Quip demo

Run three independent examples from the checkout root with stable Rust and the locked dependencies already cached. Use a clean environment without a local `.env`, credentials or database settings. Cargo's `--frozen` mode prevents network fetches and lockfile changes. If dependencies are missing, stop the demo.

These tests use synthetic inputs. They start no bot, contact no provider and require no PostgreSQL server. The examples below describe assertions in the fixtures. Cargo prints test names and results.

## Prepare the cache

If the host lacks dependencies, use a separate online preparation step from the repository root. The demo itself stays offline. No Wasm toolchain is needed for these worker tests.

```sh
cargo fetch --locked --target "$(rustc -vV | sed -n 's/^host: //p')"
```

## 1. Check Discord permissions

```sh
cargo test --frozen --test commands permissions_and_validation_run_before_storage -- --exact
```

The [command test](../tests/commands.rs) dispatches the text after the command prefix with a closed database pool. A member trying `translation activate es ru` gets an administrator warning. An administrator trying `translation activate es zz` gets an unsupported language warning. Both checks happen before storage.

## 2. Validate a simulated translation

```sh
cargo test --frozen --test language_matrix
```

The [fixtures](../tests/language_matrix.rs) supply both sides of each example. For the pair `es` and `ru`, the input `Bom dia` has this simulated provider response.

```json
{"source_lang":"pt","translated":"Buenos días"}
```

Without Portuguese as an extra source, validation rejects the response. With `pt` enabled, the target is the first language, `es`. The suite also checks 90 ordered directions, copied greetings and malformed responses. It does not measure model quality.

## 3. Inspect a Telegram reply

```sh
cargo test --frozen --test telegram send_message_payload_replies_silently_to_original_message -- --exact
```

The [Telegram test](../tests/telegram.rs) serializes a reply in memory. The text is `🇷🇺 сыграем завтра?`, `reply_parameters.message_id` is `77` and `disable_notification` is `true`. Nothing is sent.

Expect one passing test in each filtered run and five in the language matrix, with zero failures. A zero-test result means the filter missed its target. These checks leave no chat or database records to clean up.

## Optional provider checks

These tests start loopback mock servers. The voice test also needs FFmpeg. Use them to check the outgoing reasoning setting, isolation between providers and the GPT-Transcribe JSON response without sending content to a live provider.

```sh
cargo test --frozen --test provider_isolation
cargo test --frozen --lib gpt_transcribe
```

Confirm that the filtered run includes `file_transcription_uses_only_the_text_from_gpt_transcribe`. See the [provider guide](providers.md) for real installation settings.
