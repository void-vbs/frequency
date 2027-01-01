//! Windows: WASAPI through `cpal`, and VB-CABLE as the virtual microphone.

use super::OutputDevice;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use frequency_core::audio::output::OutputFeed;
use frequency_core::receiver::Receiver;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The driver also has a 16-channel device, which is not the one to play on. Windows
/// may call the right one "Speakers", in its language, until the driver names it.
pub fn is_cable(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains("cable input") || name.ends_with("(vb-audio virtual cable)") && !name.contains("16")
}

pub fn devices() -> Vec<OutputDevice> {
    let Ok(devices) = cpal::default_host().output_devices() else { return Vec::new() };
    let mut found: Vec<OutputDevice> = devices
        .filter_map(|device| {
            let name = device.description().ok()?.name().to_owned();
            Some(OutputDevice { id: device.id().ok()?.to_string(), is_cable: is_cable(&name), name })
        })
        .collect();
    found.sort_by_key(|d| (!d.is_cable, d.name.to_lowercase()));
    found
}

/// An open device. Dropping it closes it.
pub struct Playing {
    pub id: String,
    failed: Arc<AtomicBool>,
    _stream: Stream,
}

impl Playing {
    pub fn start(id: &str, receiver: &Receiver) -> Result<Self, cpal::Error> {
        let missing = || cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable);
        let device = cpal::default_host()
            .output_devices()?
            .find(|d| d.id().is_ok_and(|found| found.to_string() == id))
            .ok_or_else(missing)?;
        let supported = device.default_output_config()?;
        let config = supported.config();
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        let feed = receiver.open_output(config.sample_rate);
        let stream = match supported.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config, feed, flag),
            SampleFormat::I16 => build::<i16>(&device, config, feed, flag),
            SampleFormat::I24 => build::<cpal::I24>(&device, config, feed, flag),
            SampleFormat::I32 => build::<i32>(&device, config, feed, flag),
            _ => Err(cpal::Error::new(cpal::ErrorKind::UnsupportedConfig)),
        }?;
        stream.play()?;
        Ok(Self { id: id.into(), failed, _stream: stream })
    }

    /// The device was unplugged, disabled or changed its format.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
}

fn build<T: SizedSample + FromSample<f32> + Send + 'static>(
    device: &Device,
    config: StreamConfig,
    mut feed: OutputFeed,
    failed: Arc<AtomicBool>,
) -> Result<Stream, cpal::Error> {
    let channels = usize::from(config.channels).max(1);
    // Far more than a device asks for at once, so that one call fills it all.
    let mut mono = vec![0.0_f32; 16_384];
    device.build_output_stream(
        config,
        move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
            // Real-time code: nothing here locks, waits or allocates.
            for part in out.chunks_mut(mono.len() * channels) {
                let mono = &mut mono[..part.len() / channels];
                feed.fill(mono);
                for (frame, sample) in part.chunks_mut(channels).zip(mono) {
                    let value = T::from_sample(*sample);
                    // Two channels are enough; the rest of a surround set stay quiet.
                    for (channel, out) in frame.iter_mut().enumerate() {
                        *out = if channel < 2 { value } else { T::EQUILIBRIUM };
                    }
                }
            }
        },
        move |error: cpal::Error| {
            // An occasional gap or a refused priority is not a lost device.
            if !matches!(error.kind(), cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied) {
                failed.store(true, Ordering::Relaxed);
            }
        },
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_cable_by_its_names() {
        for cable in ["CABLE Input (VB-Audio Virtual Cable)", "Altavoces (VB-Audio Virtual Cable)"] {
            assert!(is_cable(cable), "{cable}");
        }
        for other in ["Altavoces (Realtek)", "CABLE In 16 Ch (VB-Audio Virtual Cable)"] {
            assert!(!is_cable(other), "{other}");
        }
    }
}
