//! The networks, one step of 10 ms at a time.

use super::math::{add_product, add_scaled, dot, gelu, multiply, softmax};
use super::model::{Attention, HEAD, HEADS, Linear, Norm, Speaker, Stack, WIDTH};

/// Steps the listener looks back, 4 s. It looks at one of each four.
const PAST: usize = 400;

impl Linear {
    /// Only for processors that [`super::math::supported`] accepts.
    #[allow(unused_unsafe)]
    pub fn apply(&self, x: &[f32], y: &mut [f32]) {
        // SAFETY: a model is only created after checking the processor.
        unsafe { multiply(&self.weights, x, y) };
        for (y, b) in y.iter_mut().zip(&self.bias) {
            *y += b;
        }
    }
}

impl Norm {
    #[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
    pub fn apply(&self, x: &[f32], y: &mut [f32]) {
        let size = x.len() as f32;
        let mut sums = [0.0_f32; 8];
        for x in x.as_chunks::<8>().0 {
            for i in 0..8 {
                sums[i] += x[i];
            }
        }
        let mean = sums.iter().sum::<f32>() / size;
        for (y, x) in y.iter_mut().zip(x) {
            *y = x - mean;
        }
        let scale = 1.0 / (dot(y, y) / size + 1e-5).sqrt();
        for ((y, g), b) in y.iter_mut().zip(&self.gain).zip(&self.bias) {
            *y = (*y * scale).mul_add(*g, *b);
        }
    }
}

/// What an attention looks at: rows from `first`, one in `every`.
struct Memory<'a> {
    keys: &'a [f32],
    values: &'a [f32],
    first: usize,
    every: usize,
}

impl Attention {
    #[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
    fn look(&self, query: &[f32], memory: &Memory, x: &mut [f32], scores: &mut Vec<f32>, spare: &mut [f32]) {
        let mut found = [0.0_f32; WIDTH];
        let rows = |all| <[f32]>::chunks_exact(all, WIDTH).skip(memory.first).step_by(memory.every);
        for head in 0..HEADS {
            let part = head * HEAD..(head + 1) * HEAD;
            scores.clear();
            // Dividing by the square root of the size keeps scores moderate.
            let scale = 1.0 / (HEAD as f32).sqrt();
            for key in rows(memory.keys) {
                scores.push(dot(&query[part.clone()], &key[part.clone()]) * scale);
            }
            softmax(scores);
            for (value, score) in rows(memory.values).zip(scores.iter()) {
                add_scaled(&mut found[part.clone()], *score, &value[part.clone()]);
            }
        }
        let out = &mut spare[..x.len()];
        self.out.apply(&found, out);
        add_scaled(x, 1.0, out);
    }
}

/// What a network remembers between steps.
pub struct StackState {
    seen: Vec<f32>,
    /// Per block, the last inputs of its filter, going round.
    filters: Vec<Vec<f32>>,
    keys: Vec<Vec<f32>>,
    values: Vec<Vec<f32>>,
    step: usize,
    scores: Vec<f32>,
    spare: Vec<f32>,
    inner: Vec<f32>,
}

impl StackState {
    pub fn new(stack: &Stack) -> Self {
        let size = stack.embed.outputs;
        // Only the one with its own past writes to it.
        let own_past =
            |b: &super::model::Block| b.attention.as_ref().is_some_and(|a| a.query.outputs == WIDTH * 3);
        let memory = || {
            stack
                .blocks
                .iter()
                .map(|b| vec![0.0; if own_past(b) { PAST * WIDTH } else { 0 }])
                .collect::<Vec<_>>()
        };
        Self {
            seen: vec![0.0; stack.embed.inputs],
            filters: stack.blocks.iter().map(|b| vec![0.0; b.filter.len()]).collect(),
            keys: memory(),
            values: memory(),
            step: 0,
            scores: Vec::with_capacity(super::model::TRAITS),
            spare: vec![0.0; size.max(WIDTH * 3)],
            inner: vec![0.0; stack.blocks.iter().map(|b| b.up.outputs).max().unwrap_or(0)],
        }
    }

    pub fn reset(&mut self) {
        self.step = 0;
        self.seen.fill(0.0);
        self.filters.iter_mut().for_each(|f| f.fill(0.0));
    }
}

impl Stack {
    /// With a `speaker`, it looks at that voice instead of its own past.
    #[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
    pub fn step(&self, s: &mut StackState, input: &[f32], speaker: Option<&Speaker>, x: &mut [f32]) {
        let size = x.len();
        s.seen.copy_within(input.len().., 0);
        let new = s.seen.len() - input.len();
        s.seen[new..].copy_from_slice(input);
        self.embed.apply(&s.seen, x);
        if let Some(norm) = &self.norm {
            norm.apply(x, &mut s.spare[..size]);
            x.copy_from_slice(&s.spare[..size]);
        }
        for (i, block) in self.blocks.iter().enumerate() {
            if let Some(attention) = &block.attention {
                attention.norm.apply(x, &mut s.spare[..size]);
                let mut query = [0.0; WIDTH * 3];
                let query = &mut query[..attention.query.outputs];
                attention.query.apply(&s.spare[..size], query);
                let memory = if let Some(speaker) = speaker {
                    Memory { keys: &speaker.keys[i], values: &speaker.values[i], first: 0, every: 1 }
                } else {
                    let slot = s.step % PAST * WIDTH;
                    s.keys[i][slot..slot + WIDTH].copy_from_slice(&query[WIDTH..WIDTH * 2]);
                    s.values[i][slot..slot + WIDTH].copy_from_slice(&query[WIDTH * 2..]);
                    let filled = (s.step + 1).min(PAST) * WIDTH;
                    Memory {
                        keys: &s.keys[i][..filled],
                        values: &s.values[i][..filled],
                        first: s.step % 4,
                        every: 4,
                    }
                };
                attention.look(&query[..WIDTH], &memory, x, &mut s.scores, &mut s.spare);
            }

            let past = &mut s.filters[i];
            let length = past.len() / size;
            let now = s.step % length;
            past[now * size..(now + 1) * size].copy_from_slice(x);
            let y = &mut s.spare[..size];
            y.copy_from_slice(&block.filter_bias);
            for (k, weights) in block.filter.chunks_exact(size).enumerate() {
                let at = (now + 1 + k) % length * size;
                add_product(y, weights, &past[at..at + size]);
            }
            let inner = &mut s.inner[..block.up.outputs];
            if let Some(norm) = &block.norm {
                let mut normed = [0.0; 256];
                norm.apply(y, &mut normed[..size]);
                block.up.apply(&normed[..size], inner);
            } else {
                block.up.apply(y, inner);
            }
            gelu(inner);
            block.down.apply(inner, y);
            add_scaled(x, 1.0, y);
        }
        if let Some(norm) = &self.out_norm {
            norm.apply(x, &mut s.spare[..size]);
            x.copy_from_slice(&s.spare[..size]);
        }
        s.step += 1;
    }
}
