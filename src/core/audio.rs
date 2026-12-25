//! Limits applied to audio from all transports before an external provider sees it.
use crate::core::errors::{AppError, AppResult};
use reqwest::{Client, Url, redirect::Policy};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};

pub const MAX_BYTES: usize = 10 * 1024 * 1024;
const MAX_SECONDS: usize = 300;
const PCM_HZ: usize = 16_000;

fn invalid() -> AppError {
    AppError::Validation("invalid, unsupported or oversized audio".into())
}

fn discord_url(raw: &str) -> AppResult<Url> {
    let url = Url::parse(raw).map_err(|_| invalid())?;
    if url.scheme() != "https"
        || !matches!(
            url.host_str(),
            Some("cdn.discordapp.com" | "media.discordapp.net")
        )
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || !url.path().starts_with("/attachments/")
    {
        return Err(invalid());
    }
    Ok(url)
}

pub async fn download_discord(raw: &str) -> AppResult<Vec<u8>> {
    let url = discord_url(raw)?;
    let response = Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(15))
        .build()?
        .get(url)
        .send()
        .await
        .map_err(|e| e.without_url())?;
    read_bounded(response, MAX_BYTES).await
}

pub async fn read_bounded(mut res: reqwest::Response, limit: usize) -> AppResult<Vec<u8>> {
    if !res.status().is_success() || res.content_length().is_some_and(|n| n > limit as u64) {
        return Err(invalid());
    }
    let mut result = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| e.without_url())? {
        if chunk.len() > limit - result.len() {
            return Err(invalid());
        }
        result.extend_from_slice(&chunk);
    }
    if result.is_empty() {
        return Err(invalid());
    }
    Ok(result)
}

/// Read and write concurrently to avoid blocking on a full pipe. Killing the
/// child on drop also stops work when the caller times out or cancels.
pub async fn convert(input: &[u8], options: &[&str], limit: usize) -> AppResult<Vec<u8>> {
    let mut process = Command::new("ffmpeg");
    process
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "pipe",
            "-threads",
            "1",
        ])
        .args(options)
        .arg("pipe:1")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = process.spawn()?;
    let mut stdin = child.stdin.take().ok_or_else(invalid)?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(invalid)?
        .take(limit as u64 + 1);
    timeout(Duration::from_secs(20), async {
        let mut bytes = Vec::new();
        let write = async move {
            stdin.write_all(input).await?;
            drop(stdin);
            Ok::<_, std::io::Error>(())
        };
        tokio::try_join!(write, stdout.read_to_end(&mut bytes))?;
        if bytes.is_empty() || bytes.len() > limit || !child.wait().await?.success() {
            return Err(invalid());
        }
        Ok(bytes)
    })
    .await
    .map_err(|_| invalid())?
}

/// Decode to a bounded mono WAV. The extra second detects overlong clips even
/// when the original container has incorrect or missing duration metadata.
pub async fn speech_input(data: &[u8], mime: &str) -> AppResult<Vec<u8>> {
    if data.is_empty() || data.len() > MAX_BYTES {
        return Err(invalid());
    }
    let format = match mime.split(';').next().unwrap_or("").trim() {
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/webm" => "matroska",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/mp3" | "audio/mpeg" => "mp3",
        "audio/flac" => "flac",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "mov",
        _ => return Err(invalid()),
    };
    let max_pcm = PCM_HZ * 2 * MAX_SECONDS;
    let data = convert(
        data,
        &[
            "-f",
            format,
            "-i",
            "pipe:0",
            "-vn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-t",
            &(MAX_SECONDS + 1).to_string(),
            "-f",
            "s16le",
        ],
        max_pcm,
    )
    .await?;
    let len = data.len() as u32;
    let mut wav = Vec::with_capacity(44 + data.len());
    wav.extend(b"RIFF");
    wav.extend((len + 36).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]);
    wav.extend((PCM_HZ as u32).to_le_bytes());
    wav.extend((PCM_HZ as u32 * 2).to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(len.to_le_bytes());
    wav.extend(data);
    Ok(wav)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_discord_attachment_origins() {
        assert!(discord_url("https://cdn.discordapp.com/attachments/1/2/note.ogg?x=1").is_ok());
        for url in [
            "http://cdn.discordapp.com/attachments/a",
            "https://example.org/attachments/file",
            "https://cdn.discordapp.com/misc",
        ] {
            assert!(discord_url(url).is_err());
        }
    }

    #[tokio::test]
    async fn rejects_invalid_audio_before_upload() {
        assert!(speech_input(&[], "audio/wav").await.is_err());
        assert!(speech_input(&[1], "text/html").await.is_err());
        assert!(
            speech_input(&vec![1; MAX_BYTES + 1], "audio/ogg")
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn download_checks_status_and_size() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
        let mock = MockServer::start().await;
        for (code, limit, accepted) in [
            (200, 4, true),
            (200, 3, false),
            (302, 4, false),
            (500, 4, false),
        ] {
            let path_name = format!("/{code}-{limit}");
            Mock::given(path(path_name.clone()))
                .respond_with(ResponseTemplate::new(code).set_body_bytes(vec![1; 4]))
                .mount(&mock)
                .await;
            let response = reqwest::get(format!("{}{path_name}", mock.uri()))
                .await
                .unwrap();
            assert_eq!(read_bounded(response, limit).await.is_ok(), accepted);
        }
    }
}

#[cfg(test)]
mod codec_tests {
    use super::*;

    #[tokio::test]
    async fn decode_synthetic_speech_and_reject_excess_duration() {
        // Generate compressed silence so the duration guard is independent of input size.
        for seconds in [1, 301] {
            let ogg = convert(
                &vec![0; seconds * 8000 * 2],
                &[
                    "-f", "s16le", "-ar", "8000", "-ac", "1", "-i", "pipe:0", "-c:a", "libopus",
                    "-f", "ogg",
                ],
                MAX_BYTES,
            )
            .await
            .expect("FFmpeg with libopus is required for voice tests");
            let result = speech_input(&ogg, "audio/ogg; codecs=opus").await;
            if seconds == 1 {
                let wav = result.unwrap();
                assert_eq!(&wav[..4], b"RIFF");
                assert_eq!(wav.len(), 44 + 32000);
            } else {
                assert!(result.is_err());
            }
        }
    }
}
