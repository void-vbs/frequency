//! Writes the processed sound to a 24-bit WAV file from its own thread.

use crate::SAMPLE_RATE;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;

/// A recording starts in the middle of a sound, and that cut is a click. Coming
/// in during 10 ms takes it away.
const FADE: f32 = SAMPLE_RATE as f32 * 0.01;

pub struct Recorder {
    path: PathBuf,
    blocks: SyncSender<Vec<f32>>,
    writer: JoinHandle<Result<(), hound::Error>>,
}

impl Recorder {
    pub fn start(path: &Path) -> Result<Self, hound::Error> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 24,
            sample_format: hound::SampleFormat::Int,
        };
        let writer = hound::WavWriter::create(path, spec)?;
        // Several seconds of room for a slow disk.
        let (blocks, incoming) = sync_channel(2000);
        let writer = std::thread::Builder::new()
            .name("frequency-wav".into())
            .spawn(move || write(writer, incoming))?;
        Ok(Self { path: path.into(), blocks, writer })
    }

    /// Returns false when writing failed and the recording is over.
    pub fn add(&self, samples: &[f32]) -> bool {
        !matches!(self.blocks.try_send(samples.to_vec()), Err(TrySendError::Disconnected(_)))
    }

    /// Finishes the file.
    pub fn stop(self) -> Result<PathBuf, hound::Error> {
        drop(self.blocks);
        self.writer
            .join()
            .map_err(|_| hound::Error::IoError(std::io::Error::other("writer thread failed")))??;
        Ok(self.path)
    }
}

fn write(
    mut writer: hound::WavWriter<std::io::BufWriter<std::fs::File>>,
    blocks: Receiver<Vec<f32>>,
) -> Result<(), hound::Error> {
    let mut unsaved = 0;
    let mut level = 0.0;
    for block in blocks {
        for sample in &block {
            writer.write_sample((sample.clamp(-1.0, 1.0) * level * 8_388_607.0).round() as i32)?;
            level = (level + 1.0 / FADE).min(1.0);
        }
        unsaved += block.len();
        // Updates the header, so a crash loses seconds and not the recording.
        if unsaved > SAMPLE_RATE as usize * 5 {
            writer.flush()?;
            unsaved = 0;
        }
    }
    writer.finalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_readable_file() {
        let path = std::env::temp_dir().join(format!("frequency-test-{}.wav", std::process::id()));
        let recorder = Recorder::start(&path).unwrap();
        // It starts in the middle of a loud sound.
        assert!(recorder.add(&[0.9; 600]));
        assert!(recorder.add(&[0.0, 0.5, -0.5]));
        assert!(recorder.add(&[2.0]));
        assert_eq!(recorder.stop().unwrap(), path);
        let mut wav = hound::WavReader::open(&path).unwrap();
        let samples: Vec<i32> = wav.samples().map(Result::unwrap).collect();
        assert_eq!(samples[600..], [0, 4_194_304, -4_194_304, 8_388_607]);
        assert_eq!((samples[0], samples[599]), (0, 7_549_746));
        assert!(samples[..600].windows(2).all(|w| (0..20_000).contains(&(w[1] - w[0]))), "no click");
        std::fs::remove_file(path).unwrap();
        assert!(Recorder::start(Path::new("/no/such/folder/x.wav")).is_err());
    }
}
