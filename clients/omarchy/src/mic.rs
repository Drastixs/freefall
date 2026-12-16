//! Push-to-talk microphone: `parecord` (PipeWire's Pulse server, stock on
//! Omarchy) writes raw PCM16 LE, 24 kHz, mono; we read it in 40 ms chunks.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread;

/// 40 ms at 24 kHz, 2 bytes a sample.
pub const CHUNK: usize = 1920;

pub enum MicEvent {
    Chunk(Vec<u8>, f32),
    Ended(Option<String>),
}

pub struct Mic {
    child: Child,
}

impl Mic {
    pub fn start(tx: Sender<MicEvent>) -> Result<Mic, String> {
        let program = std::env::var("FREEFALL_MIC_COMMAND").unwrap_or_else(|_| "parecord".into());
        let mut parts = program.split_whitespace();
        let mut cmd = Command::new(parts.next().unwrap_or("parecord"));
        cmd.args(parts);
        if program.starts_with("parecord") {
            cmd.args([
                "--raw",
                "--format=s16le",
                "--rate=24000",
                "--channels=1",
                "--latency-msec=40",
                "--client-name=Freefall",
                "--stream-name=Push to talk",
            ]);
        }
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .stdin(Stdio::null())
            .spawn()
            .map_err(|e| format!("Microphone unavailable ({e})"))?;
        let mut out = child.stdout.take().ok_or("Microphone unavailable")?;
        thread::spawn(move || {
            let mut buf = vec![0u8; CHUNK];
            loop {
                match out.read_exact(&mut buf) {
                    Ok(()) => {
                        if tx.send(MicEvent::Chunk(buf.clone(), level(&buf))).is_err() {
                            return;
                        }
                    }
                    Err(e) => {
                        let why = (e.kind() != std::io::ErrorKind::UnexpectedEof).then(|| e.to_string());
                        let _ = tx.send(MicEvent::Ended(why));
                        return;
                    }
                }
            }
        });
        Ok(Mic { child })
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// RMS level, -50..0 dBFS mapped to 0..1 (as the macOS overlay).
pub fn level(pcm: &[u8]) -> f32 {
    let n = pcm.len() / 2;
    if n == 0 {
        return 0.0;
    }
    let sum: f64 = pcm
        .chunks_exact(2)
        .map(|b| {
            let v = i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.0;
            v * v
        })
        .sum();
    let rms = (sum / n as f64).sqrt();
    let db = 20.0 * rms.max(1e-9).log10();
    (((db + 50.0) / 50.0).clamp(0.0, 1.0)) as f32
}

#[cfg(test)]
mod tests {
    #[test]
    fn level_of_silence_and_full_scale() {
        assert_eq!(super::level(&[0u8; 1920]), 0.0);
        let loud: Vec<u8> = (0..960)
            .flat_map(|i| if i % 2 == 0 { 32767i16 } else { -32767 }.to_le_bytes())
            .collect();
        assert!(super::level(&loud) > 0.99);
    }
}
