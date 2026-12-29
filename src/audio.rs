use std::process::Stdio;

use anyhow::{bail, Context, Result};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;

use crate::config::AudioConfig;

pub struct RecordingSession {
    child: Child,
    reader: JoinHandle<Result<Vec<u8>>>,
    sample_rate: u32,
}

impl RecordingSession {
    pub fn start(cfg: &AudioConfig) -> Result<Self> {
        let rate_str = cfg.sample_rate.to_string();
        let mut cmd = Command::new("parec");
        cmd.args([
            "--raw",
            "--format=s16le",
            "--channels=1",
            "--rate",
            &rate_str,
        ]);
        if !cfg.source.trim().is_empty() {
            cmd.args(["-d", cfg.source.trim()]);
        }
        cmd.stdout(Stdio::piped()).stderr(Stdio::null());

        let mut child = cmd
            .spawn()
            .context("Failed to spawn `parec` for audio capture")?;
        let mut stdout = child
            .stdout
            .take()
            .context("Failed to capture `parec` stdout")?;

        let reader = tokio::spawn(async move {
            let mut buf = Vec::with_capacity(64 * 1024);
            stdout.read_to_end(&mut buf).await?;
            Ok(buf)
        });

        Ok(Self {
            child,
            reader,
            sample_rate: cfg.sample_rate,
        })
    }

    pub async fn stop(mut self) -> Result<Vec<u8>> {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
        let pcm = self
            .reader
            .await
            .context("Audio reader task panicked")??;
        if pcm.is_empty() {
            bail!("Recorded audio is empty");
        }
        Ok(pcm_s16le_mono_to_wav(&pcm, self.sample_rate))
    }
}

pub fn pcm_s16le_mono_to_wav(pcm: &[u8], sample_rate: u32) -> Vec<u8> {
    let channels: u16 = 1;
    let bits_per_sample: u16 = 16;
    let byte_rate: u32 = sample_rate * u32::from(channels) * u32::from(bits_per_sample / 8);
    let block_align: u16 = channels * (bits_per_sample / 8);
    let data_len: u32 = pcm.len().min(u32::MAX as usize) as u32;
    let riff_chunk_size: u32 = 36u32.saturating_add(data_len);

    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_chunk_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&bits_per_sample.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(&pcm[..data_len as usize]);
    wav
}
