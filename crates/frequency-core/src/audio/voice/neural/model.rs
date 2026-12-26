//! The file with the networks and the voices, in safetensors format.

use super::math::{half, supported};
use serde::Deserialize;
use std::collections::HashMap;

/// Channels of keys, values and queries, in all attentions.
pub const HEAD: usize = 32;
pub const HEADS: usize = 4;
pub const WIDTH: usize = HEAD * HEADS;
/// Vectors that describe how each voice sounds.
pub const TRAITS: usize = 384;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelError {
    /// Not a file of voices, or damaged.
    Invalid,
    /// The processor is too old.
    Unsupported,
}

pub struct Linear {
    pub weights: Vec<u16>,
    pub bias: Vec<f32>,
    pub inputs: usize,
    pub outputs: usize,
}

pub struct Norm {
    pub gain: Vec<f32>,
    pub bias: Vec<f32>,
}

pub struct Attention {
    pub norm: Norm,
    /// Query, and also key and value when it looks at its own past.
    pub query: Linear,
    pub out: Linear,
}

pub struct Block {
    pub attention: Option<Attention>,
    /// One filter per channel, by time and then by channel.
    pub filter: Vec<f32>,
    pub filter_bias: Vec<f32>,
    pub norm: Option<Norm>,
    pub up: Linear,
    pub down: Linear,
}

/// The common part of all the networks (ConvNeXt).
pub struct Stack {
    pub embed: Linear,
    pub norm: Option<Norm>,
    pub blocks: Vec<Block>,
    pub out_norm: Option<Norm>,
}

pub struct Speaker {
    pub embedding: Vec<f32>,
    /// By block of the first network of the vocoder.
    pub keys: Vec<Vec<f32>>,
    pub values: Vec<Vec<f32>>,
}

pub struct Model {
    pub ears: Vec<Linear>,
    pub ears_norm: Norm,
    pub phone: Stack,
    pub phone_head: Linear,
    pub spectrum: [Linear; 2],
    pub correlation: [Linear; 2],
    pub pitch: Stack,
    pub pitch_head: Linear,
    pub embed_phone: Linear,
    pub embed_features: Linear,
    pub embed_pitch: Vec<f32>,
    pub embed_formant: Vec<f32>,
    pub mix: Stack,
    pub pulse: (Stack, Linear),
    pub noise: (Stack, Linear),
    pub filter: (Stack, Linear),
    pub window: Vec<f32>,
    pub speakers: Vec<Speaker>,
}

#[derive(Deserialize)]
struct Entry {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: (usize, usize),
}

pub(super) struct File<'a> {
    entries: HashMap<String, Entry>,
    data: &'a [u8],
}

type Result<T> = std::result::Result<T, ModelError>;

impl<'a> File<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        let (length, rest) = bytes.split_first_chunk().ok_or(ModelError::Invalid)?;
        let length = usize::try_from(u64::from_le_bytes(*length)).map_err(|_| ModelError::Invalid)?;
        let (header, data) = rest.split_at_checked(length).ok_or(ModelError::Invalid)?;
        let header: HashMap<String, serde_json::Value> =
            serde_json::from_slice(header).map_err(|_| ModelError::Invalid)?;
        let entries = header
            .into_iter()
            .filter(|(name, _)| name != "__metadata__")
            .map(|(name, value)| Ok((name, serde_json::from_value(value).map_err(|_| ModelError::Invalid)?)))
            .collect::<Result<_>>()?;
        Ok(Self { entries, data })
    }

    fn bytes(&self, name: &str, kind: &str, shape: &[usize]) -> Result<&'a [u8]> {
        let entry = self.entries.get(name).ok_or(ModelError::Invalid)?;
        let bytes = self.data.get(entry.data_offsets.0..entry.data_offsets.1).ok_or(ModelError::Invalid)?;
        let size = if kind == "F16" { 2 } else { 4 };
        let fits = entry.dtype == kind
            && entry.shape == shape
            && bytes.len() == size * shape.iter().product::<usize>();
        if fits { Ok(bytes) } else { Err(ModelError::Invalid) }
    }

    pub fn numbers(&self, name: &str, shape: &[usize]) -> Result<Vec<f32>> {
        let numbers: Vec<f32> =
            self.bytes(name, "F32", shape)?.as_chunks().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        if numbers.iter().all(|n| n.is_finite()) { Ok(numbers) } else { Err(ModelError::Invalid) }
    }

    fn halves(&self, name: &str, shape: &[usize]) -> Result<Vec<u16>> {
        let halves: Vec<u16> =
            self.bytes(name, "F16", shape)?.as_chunks().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
        if halves.iter().all(|h| h & 0x7c00 != 0x7c00) { Ok(halves) } else { Err(ModelError::Invalid) }
    }

    fn table(&self, name: &str, shape: &[usize]) -> Result<Vec<f32>> {
        Ok(self.halves(name, shape)?.into_iter().map(half).collect())
    }

    fn linear(&self, name: &str, inputs: usize, outputs: usize) -> Result<Linear> {
        let bias = format!("{name}.b");
        Ok(Linear {
            weights: self.halves(&format!("{name}.w"), &[outputs, inputs])?,
            bias: if self.entries.contains_key(&bias) {
                self.numbers(&bias, &[outputs])?
            } else {
                Vec::new()
            },
            inputs,
            outputs,
        })
    }

    fn norm(&self, name: &str, size: usize) -> Result<Norm> {
        Ok(Norm {
            gain: self.numbers(&format!("{name}.g"), &[size])?,
            bias: self.numbers(&format!("{name}.b"), &[size])?,
        })
    }

    fn stack(&self, name: &str, shape: &Shape) -> Result<Stack> {
        let &Shape { inputs, embed, size, inner, filter, blocks, query, normed } = shape;
        let norm = |name: String| if normed { self.norm(&name, size).map(Some) } else { Ok(None) };
        let blocks = (0..blocks).map(|i| {
            let part = |part: &str| format!("{name}.{i}.{part}");
            Ok(Block {
                attention: match query {
                    None => None,
                    Some((query, outputs)) => Some(Attention {
                        norm: self.norm(&part("att_norm"), size)?,
                        query: self.linear(&part(query), size, outputs)?,
                        out: self.linear(&part("att_out"), WIDTH, size)?,
                    }),
                },
                filter: self.numbers(&part("dw.w"), &[filter * size])?,
                filter_bias: self.numbers(&part("dw.b"), &[size])?,
                norm: norm(part("norm"))?,
                up: self.linear(&part("up"), size, inner)?,
                down: self.linear(&part("down"), inner, size)?,
            })
        });
        Ok(Stack {
            embed: self.linear(&format!("{name}.embed"), inputs * embed, size)?,
            norm: norm(format!("{name}.norm"))?,
            blocks: blocks.collect::<Result<_>>()?,
            out_norm: norm(format!("{name}.out_norm"))?,
        })
    }

    fn model(&self, voices: &[&str]) -> Result<Model> {
        let ears = [(10, 16), (48, 32), (96, 64), (192, 128), (384, 128), (256, 128)];
        let last = Shape {
            inputs: 256,
            embed: 3,
            size: 256,
            inner: 512,
            filter: 33,
            blocks: 1,
            query: None,
            normed: false,
        };
        let end = |name: &str, blocks, outputs| {
            Ok((
                self.stack(name, &Shape { blocks, ..last })?,
                self.linear(&format!("{name}.post"), 256, outputs)?,
            ))
        };
        let mix = self
            .stack("pre", &Shape { embed: 7, blocks: 4, query: Some(("q", WIDTH)), normed: true, ..last })?;
        let projections: Vec<Linear> =
            (0..4).map(|i| self.linear(&format!("pre.{i}.kv"), WIDTH, WIDTH * 2)).collect::<Result<_>>()?;
        let speaker = |name: &&str| {
            let traits = self.table(&format!("voice.{name}.kv"), &[TRAITS, WIDTH])?;
            let mut speaker = Speaker {
                embedding: self.numbers(&format!("voice.{name}.speaker"), &[256])?,
                keys: Vec::new(),
                values: Vec::new(),
            };
            for projection in &projections {
                let (mut keys, mut values) = (Vec::new(), Vec::new());
                for one in traits.as_chunks::<WIDTH>().0 {
                    let mut both = [0.0; WIDTH * 2];
                    projection.apply(one, &mut both);
                    keys.extend_from_slice(&both[..WIDTH]);
                    values.extend_from_slice(&both[WIDTH..]);
                }
                speaker.keys.push(keys);
                speaker.values.push(values);
            }
            Ok(speaker)
        };
        Ok(Model {
            ears: (0..6)
                .map(|i| self.linear(&format!("phone.conv{i}"), ears[i].0, ears[i].1))
                .collect::<Result<_>>()?,
            ears_norm: self.norm("phone.in_norm", 128)?,
            phone: self.stack(
                "phone",
                &Shape {
                    inputs: 128,
                    embed: 9,
                    size: 128,
                    inner: 384,
                    filter: 17,
                    blocks: 20,
                    query: Some(("qkv", WIDTH * 3)),
                    normed: true,
                },
            )?,
            phone_head: self.linear("phone.head", 128, 128)?,
            spectrum: [self.linear("pitch.instfreq0", 192, 192)?, self.linear("pitch.instfreq1", 192, 192)?],
            correlation: [self.linear("pitch.corr0", 256, 192)?, self.linear("pitch.corr1", 192, 192)?],
            pitch: self.stack(
                "pitch",
                &Shape { inputs: 192, size: 192, inner: 384, blocks: 9, normed: true, ..last },
            )?,
            pitch_head: self.linear("pitch.head", 192, 448)?,
            embed_phone: self.linear("embed.phone", 128, 256)?,
            embed_features: self.linear("embed.features", 4, 256)?,
            embed_pitch: self.table("embed.pitch", &[448, 256])?,
            embed_formant: self.table("embed.formant", &[9, 256])?,
            mix,
            pulse: end("ir", 2, 512)?,
            noise: end("ap", 1, 240)?,
            filter: end("pf", 1, 512)?,
            window: self.numbers("ir.window", &[512])?,
            speakers: voices.iter().map(speaker).collect::<Result<_>>()?,
        })
    }
}

impl Model {
    /// Reads the file. `voices` are the names of the ones to prepare.
    pub fn parse(bytes: &[u8], voices: &[&str]) -> Result<Self> {
        if !supported() {
            return Err(ModelError::Unsupported);
        }
        File::parse(bytes)?.model(voices)
    }
}

struct Shape {
    inputs: usize,
    /// Steps of time that the first layer sees.
    embed: usize,
    size: usize,
    inner: usize,
    filter: usize,
    blocks: usize,
    query: Option<(&'static str, usize)>,
    normed: bool,
}
