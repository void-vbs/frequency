//! DeepFilterNet3, the neural network that takes out what is not a voice, even
//! sudden sounds like typing. It takes less than 1 ms of every 10.

use crate::FRAME;
use df::tract::{DfParams, DfTract, RuntimeParams};
use ndarray::{ArrayView2, ArrayViewMut2};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::Instant;

/// Part of the time it may take on average, to leave the processor something
/// for games.
const TOO_SLOW: f32 = 0.5;

type Frame = [f32; FRAME];

/// The network cannot move between threads, so it stays in one of its own and
/// this is how the audio thread reaches it. Each frame is waited for.
pub struct Deep {
    input: SyncSender<Frame>,
    output: Receiver<Frame>,
    load: f32,
    frames: u32,
}

impl Deep {
    /// Samples from what goes in to what comes out.
    pub const DELAY: usize = 1440;

    /// Loads the network, which takes a moment, hands over the way to reach it
    /// and works until that is dropped.
    pub fn serve(ready: impl FnOnce(Self)) {
        // Under the first limit there is no voice at all. With the usual ones
        // the network skips steps and damages speech that has typing on top.
        let settings = RuntimeParams::default_with_ch(1).with_thresholds(-15.0, 35.0, 35.0);
        let Ok(mut network) = DfTract::new(DfParams::default(), &settings) else { return };
        if network.hop_size != FRAME {
            return;
        }
        let (input, frames) = sync_channel::<Frame>(1);
        let (clean, output) = sync_channel(1);
        ready(Self { input, output, load: 0.0, frames: 0 });
        while let Ok(frame) = frames.recv() {
            let mut result = [0.0; FRAME];
            let done = ArrayView2::from_shape((1, FRAME), &frame)
                .ok()
                .zip(ArrayViewMut2::from_shape((1, FRAME), &mut result).ok())
                .is_some_and(|(input, output)| network.process(input, output).is_ok());
            if clean.send(if done { result } else { frame }).is_err() {
                return;
            }
        }
    }

    pub fn process(&mut self, frame: &Frame) -> Frame {
        let start = Instant::now();
        let result = self.input.send(*frame).ok().and_then(|()| self.output.recv().ok());
        // One long pause is the system's doing, and says nothing of the rest.
        let part = (start.elapsed().as_secs_f32() * 100.0).min(1.0);
        self.load += (part - self.load) * 0.005;
        self.frames = self.frames.saturating_add(1);
        result.unwrap_or(*frame)
    }

    /// Part of the time it takes.
    pub fn load(&self) -> f32 {
        self.load
    }

    pub fn too_slow(&self) -> bool {
        self.frames > 500 && self.load > TOO_SLOW
    }
}
