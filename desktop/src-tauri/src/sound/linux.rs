//! Linux: the sound server and a virtual microphone of our own.
//!
//! Everything goes through PulseAudio's protocol, which PipeWire also speaks, so
//! the same program works with either. The microphone needs no driver and no
//! administrator: the server makes an output that nobody hears, and a microphone
//! that records it. Both disappear when Frequency quits.
//!
//! Any program may play on that output, and the server itself chooses it when the
//! computer has no other. That must never be heard by the person on the other
//! side of a call. So the voice travels alone on a third channel, where stereo
//! and mono sound does not go, and the microphone records only that channel.

use super::OutputDevice;
use crate::system;
use frequency_core::SAMPLE_RATE;
use frequency_core::audio::output::OutputFeed;
use frequency_core::receiver::Receiver;
use libpulse_binding::callbacks::ListResult;
use libpulse_binding::channelmap::{Map, Position};
use libpulse_binding::context::{self, Context, introspect::Introspector};
use libpulse_binding::def::BufferAttr;
use libpulse_binding::mainloop::standard::Mainloop;
use libpulse_binding::operation::{Operation, State as Progress};
use libpulse_binding::sample::{Format, Spec};
use libpulse_binding::stream::{self, FlagSet, SeekMode, Stream};
use libpulse_binding::time::MicroSeconds;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const OUTPUT: &str = "frequency_output";
const MICROPHONE: &str = "frequency_microphone";
/// As people see it in Discord or OBS.
const MICROPHONE_NAME: &str = "Frequency";
/// The channel of the voice is the last one.
const CHANNELS: [Position; 3] = [Position::FrontLeft, Position::FrontRight, Position::Lfe];

/// How long the server may take to answer.
const PATIENCE: Duration = Duration::from_secs(3);
/// Sound that the server keeps ready, and how much it asks for at a time.
const BUFFER_MS: u32 = 20;
const REQUEST_MS: u32 = 5;

fn output_arguments() -> String {
    format!(
        "sink_name={OUTPUT} format=float32le rate={SAMPLE_RATE} channels=3 \
         channel_map=front-left,front-right,lfe \
         sink_properties='device.description=\"Frequency (internal)\" priority.session=0'"
    )
}

fn microphone_arguments() -> String {
    format!(
        "source_name={MICROPHONE} master={OUTPUT}.monitor channels=1 channel_map=mono \
         master_channel_map=lfe remix=no source_properties='device.description=\"{MICROPHONE_NAME}\"'"
    )
}

/// A connection to the sound server.
struct Server {
    // Dropped in this order: the context uses the loop.
    context: Context,
    mainloop: Mainloop,
}

impl Server {
    fn connect() -> Option<Self> {
        let mut mainloop = Mainloop::new()?;
        let mut context = Context::new(&mainloop, "Frequency")?;
        context.connect(None, context::FlagSet::NOFLAGS, None).ok()?;
        let end = Instant::now() + PATIENCE;
        loop {
            turn(&mut mainloop, Duration::from_millis(50))?;
            match context.get_state() {
                context::State::Ready => return Some(Self { context, mainloop }),
                context::State::Failed | context::State::Terminated => return None,
                _ if Instant::now() > end => return None,
                _ => {}
            }
        }
    }

    fn introspect(&self) -> Introspector {
        self.context.introspect()
    }

    fn finish<F: ?Sized>(&mut self, operation: Operation<F>) -> Option<()> {
        let end = Instant::now() + PATIENCE;
        loop {
            match operation.get_state() {
                Progress::Done => return Some(()),
                Progress::Cancelled => return None,
                Progress::Running if Instant::now() > end => return None,
                Progress::Running => turn(&mut self.mainloop, Duration::from_millis(50))?,
            }
        }
    }

    fn outputs(&mut self) -> Option<Vec<OutputDevice>> {
        let found = Rc::new(RefCell::new(Vec::new()));
        let list = found.clone();
        let operation = self.introspect().get_sink_info_list(move |result| {
            if let ListResult::Item(sink) = result
                && let Some(id) = &sink.name
            {
                let name = sink.description.as_ref().unwrap_or(id).to_string();
                list.borrow_mut().push(OutputDevice { is_cable: id == OUTPUT, id: id.to_string(), name });
            }
        });
        self.finish(operation)?;
        Some(found.take())
    }

    fn has_microphone(&mut self) -> Option<bool> {
        let found = Rc::new(RefCell::new(false));
        let seen = found.clone();
        let operation = self.introspect().get_source_info_list(move |result| {
            if let ListResult::Item(source) = result {
                *seen.borrow_mut() |= source.name.as_deref() == Some(MICROPHONE);
            }
        });
        self.finish(operation)?;
        Some(found.take())
    }

    /// The output and microphone that programs use when nobody chose one.
    fn defaults(&mut self) -> Option<(String, String)> {
        let found = Rc::new(RefCell::new((String::new(), String::new())));
        let seen = found.clone();
        let operation = self.introspect().get_server_info(move |server| {
            let name = |name: &Option<std::borrow::Cow<str>>| name.as_deref().unwrap_or("").to_owned();
            *seen.borrow_mut() = (name(&server.default_sink_name), name(&server.default_source_name));
        });
        self.finish(operation)?;
        Some(found.take())
    }

    /// Modules that an earlier run of Frequency left, for example after a crash.
    fn our_modules(&mut self) -> Option<Vec<u32>> {
        let found = Rc::new(RefCell::new(Vec::new()));
        let list = found.clone();
        let operation = self.introspect().get_module_info_list(move |result| {
            if let ListResult::Item(module) = result {
                let argument = module.argument.as_deref().unwrap_or("");
                let mut words = argument.split_ascii_whitespace();
                if words.any(|w| {
                    w.strip_prefix("sink_name=") == Some(OUTPUT)
                        || w.strip_prefix("source_name=") == Some(MICROPHONE)
                }) {
                    list.borrow_mut().push(module.index);
                }
            }
        });
        self.finish(operation)?;
        Some(found.take())
    }

    fn load(&mut self, module: &str, arguments: &str) -> Option<()> {
        let index = Rc::new(RefCell::new(None));
        let given = index.clone();
        let operation =
            self.introspect().load_module(module, arguments, move |index| *given.borrow_mut() = Some(index));
        self.finish(operation)?;
        // The highest number stands for a failure.
        index.take().filter(|index| *index != u32::MAX).map(|_| ())
    }

    fn unload_ours(&mut self) -> Option<()> {
        // The microphone first, since it hangs from the output.
        for index in self.our_modules()?.into_iter().rev() {
            let operation = self.introspect().unload_module(index, |_| {});
            self.finish(operation)?;
        }
        Some(())
    }

    fn create_microphone(&mut self) -> Option<()> {
        let output = self.outputs()?.iter().any(|d| d.is_cable);
        if output && self.has_microphone()? {
            return Some(());
        }
        self.unload_ours()?;
        let (speakers, microphone) = self.defaults()?;
        let made = self
            .load("module-null-sink", &output_arguments())
            .and_then(|()| self.load("module-remap-source", &microphone_arguments()));
        if made.is_none() {
            self.unload_ours();
            return None;
        }
        self.keep_defaults(&speakers, &microphone);
        Some(())
    }

    /// Some computers switch to any device that appears. The sound of the PC
    /// has to stay where it was.
    fn keep_defaults(&mut self, speakers: &str, microphone: &str) -> Option<()> {
        let end = Instant::now() + Duration::from_millis(300);
        while Instant::now() < end {
            turn(&mut self.mainloop, Duration::from_millis(50))?;
        }
        let (new_speakers, new_microphone) = self.defaults()?;
        let existed = |name: &str| !name.is_empty() && !name.starts_with('@') && name != "auto_null";
        if new_speakers == OUTPUT && speakers != OUTPUT && existed(speakers) {
            let operation = self.context.set_default_sink(speakers, |_| {});
            self.finish(operation)?;
        }
        // The monitor of some speakers is not a microphone anybody chose.
        let chosen = existed(microphone) && !microphone.ends_with(".monitor");
        if new_microphone == MICROPHONE && microphone != MICROPHONE && chosen {
            let operation = self.context.set_default_source(microphone, |_| {});
            self.finish(operation)?;
        }
        Some(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.context.disconnect();
    }
}

/// Waits for news from the server, up to `most`, and deals with them.
fn turn(mainloop: &mut Mainloop, most: Duration) -> Option<()> {
    mainloop.prepare(Some(MicroSeconds(most.as_micros() as u64))).ok()?;
    mainloop.poll().ok()?;
    mainloop.dispatch().ok()?;
    Some(())
}

/// Two threads at once would make two microphones. True once the program is
/// closing, so that none is made after the last one was removed.
static CLOSING: Mutex<bool> = Mutex::new(false);

/// Makes the virtual microphone, unless it is there. False when it could not.
pub fn create_microphone() -> bool {
    let closing = CLOSING.lock().unwrap_or_else(|e| e.into_inner());
    !*closing && Server::connect().and_then(|mut server| server.create_microphone()).is_some()
}

/// For good: the program is closing.
pub fn remove_microphone() {
    let mut closing = CLOSING.lock().unwrap_or_else(|e| e.into_inner());
    *closing = true;
    if let Some(mut server) = Server::connect() {
        server.unload_ours();
    }
}

/// The name other programs show, when the microphone exists.
pub fn microphone() -> Option<&'static str> {
    Server::connect()?.has_microphone()?.then_some(MICROPHONE_NAME)
}

pub fn devices() -> Vec<OutputDevice> {
    let mut found = Server::connect().and_then(|mut server| server.outputs()).unwrap_or_default();
    found.sort_by_key(|d| (!d.is_cable, d.name.to_lowercase()));
    found
}

#[derive(Debug)]
pub struct NotOpened;

/// An open device. Dropping it closes it.
pub struct Playing {
    pub id: String,
    failed: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Playing {
    pub fn start(id: &str, receiver: &Receiver) -> Result<Self, NotOpened> {
        let failed = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let feed = receiver.open_output(SAMPLE_RATE);
        let (ready, opened) = mpsc::channel();
        let (name, has_failed, must_stop) = (id.to_owned(), failed.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("frequency-play".into())
            .spawn(move || {
                system::prioritize_thread();
                if let Some(player) = Player::open(&name) {
                    let _ = ready.send(());
                    player.run(feed, &must_stop);
                }
                // Harmless when we were asked to stop: nobody looks any more.
                has_failed.store(true, Ordering::Relaxed);
            })
            .map_err(|_| NotOpened)?;
        // If it fails, its end of the channel closes and this returns.
        let started = opened.recv().is_ok();
        let playing = Self { id: id.into(), failed, stop, thread: Some(thread) };
        if started { Ok(playing) } else { Err(NotOpened) }
    }

    /// The device went away, or the sound server did.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Player {
    // Dropped in this order: the stream uses the connection.
    stream: Stream,
    server: Server,
    channels: usize,
    /// Play only on the last channel.
    alone: bool,
}

impl Player {
    fn open(id: &str) -> Option<Self> {
        let mut server = Server::connect()?;
        let alone = id == OUTPUT;
        let mut map = Map::default();
        if alone {
            map.init();
            map.set_len(CHANNELS.len() as u8);
            map.get_mut().copy_from_slice(&CHANNELS);
        } else {
            map.init_stereo();
        }
        let channels = map.len();
        let spec = Spec { format: Format::F32le, rate: SAMPLE_RATE, channels };
        let bytes = |ms: u32| ms * SAMPLE_RATE / 1000 * u32::from(channels) * 4;
        let attributes = BufferAttr {
            maxlength: u32::MAX,
            tlength: bytes(BUFFER_MS),
            prebuf: 0,
            minreq: bytes(REQUEST_MS),
            fragsize: u32::MAX,
        };
        let mut stream = Stream::new(&mut server.context, "Frequency", &spec, Some(&map))?;
        // If this output goes away the voice must stop, never move to the speakers.
        let flags = FlagSet::DONT_MOVE | FlagSet::ADJUST_LATENCY;
        stream.connect_playback(Some(id), Some(&attributes), flags, None, None).ok()?;
        let end = Instant::now() + PATIENCE;
        loop {
            turn(&mut server.mainloop, Duration::from_millis(50))?;
            match stream.get_state() {
                stream::State::Ready => break,
                stream::State::Failed | stream::State::Terminated => return None,
                _ if Instant::now() > end => return None,
                _ => {}
            }
        }
        // The server may pick another device when it does not know the name.
        if stream.get_device_name().as_deref() != Some(id) {
            return None;
        }
        Some(Self { stream, server, channels: channels.into(), alone })
    }

    /// Plays until told to stop or until something breaks.
    fn run(mut self, mut feed: OutputFeed, stop: &AtomicBool) -> Option<()> {
        // All the room that the loop needs: half a second.
        let mut mono = vec![0.0_f32; SAMPLE_RATE as usize / 2];
        let mut bytes = vec![0_u8; mono.len() * self.channels * 4];
        while !stop.load(Ordering::Relaxed) {
            turn(&mut self.server.mainloop, Duration::from_millis(100))?;
            if self.stream.get_state() != stream::State::Ready {
                return None;
            }
            let frames = (self.stream.writable_size()? / (self.channels * 4)).min(mono.len());
            if frames == 0 {
                continue;
            }
            feed.fill(&mut mono[..frames]);
            let out = &mut bytes[..frames * self.channels * 4];
            for (frame, sample) in out.chunks_exact_mut(self.channels * 4).zip(&mono) {
                for (channel, out) in frame.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let quiet = self.alone && channel + 1 < self.channels;
                    *out = if quiet { 0.0 } else { *sample }.to_le_bytes();
                }
            }
            self.stream.write_copy(out, 0, SeekMode::Relative).ok()?;
        }
        Some(())
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.stream.disconnect();
    }
}
