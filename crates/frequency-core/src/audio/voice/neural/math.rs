//! The few operations the networks are made of.
//!
//! They are compiled for AVX2, which every PC of the last ten years has. That
//! makes them unsafe to call without checking first, which [`supported`] does.

/// Whether this processor can run what is in here.
pub fn supported() -> bool {
    #[cfg(target_arch = "x86_64")]
    let supported = is_x86_feature_detected!("avx2")
        && is_x86_feature_detected!("fma")
        && is_x86_feature_detected!("f16c");
    #[cfg(not(target_arch = "x86_64"))]
    let supported = false;
    supported
}

/// Half precision, which is how weights are kept: reading them from memory is
/// what takes the time.
pub fn half(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exponent = u32::from(bits >> 10 & 31);
    let mantissa = u32::from(bits & 1023);
    match exponent {
        0 => f32::from_bits(sign | (mantissa as f32 / 16_777_216.0).to_bits()),
        31 => f32::from_bits(sign | 0x7f80_0000 | mantissa << 13),
        _ => f32::from_bits(sign | (exponent + 112) << 23 | mantissa << 13),
    }
}

/// `y = w x`, with `w` by rows. The number of rows is a multiple of 8.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma,f16c")]
pub fn multiply(weights: &[u16], x: &[f32], y: &mut [f32]) {
    use std::arch::x86_64::{
        __m128i, _mm_loadu_si128, _mm256_cvtph_ps, _mm256_fmadd_ps, _mm256_loadu_ps, _mm256_setzero_ps,
        _mm256_storeu_ps,
    };
    let columns = x.len();
    assert!(weights.len() == columns * y.len() && y.len().is_multiple_of(8));
    let (whole, rest) = x.as_chunks::<8>();
    for (rows, y) in weights.chunks_exact(columns * 8).zip(y.as_chunks_mut::<8>().0) {
        let mut sums = [_mm256_setzero_ps(); 8];
        for (i, x) in whole.iter().enumerate() {
            // SAFETY: `x` has 8 numbers, and row `r` has `columns` from `r * columns`,
            // of which `i * 8 + 8` are at most `whole.len() * 8 <= columns`.
            unsafe {
                let x = _mm256_loadu_ps(x.as_ptr());
                for (r, sum) in sums.iter_mut().enumerate() {
                    let row = rows.as_ptr().add(r * columns + i * 8).cast::<__m128i>();
                    *sum = _mm256_fmadd_ps(_mm256_cvtph_ps(_mm_loadu_si128(row)), x, *sum);
                }
            }
        }
        for (r, (sum, y)) in sums.into_iter().zip(y).enumerate() {
            let mut parts = [0.0_f32; 8];
            // SAFETY: there is room for 8 numbers.
            unsafe { _mm256_storeu_ps(parts.as_mut_ptr(), sum) };
            let tail = &rows[(r + 1) * columns - rest.len()..(r + 1) * columns];
            *y = parts.iter().sum::<f32>() + tail.iter().zip(rest).map(|(&w, x)| half(w) * x).sum::<f32>();
        }
    }
}

#[cfg(not(target_arch = "x86_64"))]
pub fn multiply(weights: &[u16], x: &[f32], y: &mut [f32]) {
    for (row, y) in weights.chunks_exact(x.len()).zip(y) {
        *y = row.iter().zip(x).map(|(&w, x)| half(w) * x).sum();
    }
}

#[inline(always)]
pub fn exp(x: f32) -> f32 {
    let x = x.clamp(-87.0, 88.0);
    let n = (x * std::f32::consts::LOG2_E).round_ties_even();
    let r = n.mul_add(-0.693_359_4, x);
    let r = n.mul_add(2.121_944_4e-4, r);
    let p = 1.987_569_1e-4_f32
        .mul_add(r, 1.398_199_9e-3)
        .mul_add(r, 8.333_452e-3)
        .mul_add(r, 4.166_579_6e-2)
        .mul_add(r, 0.166_666_66)
        .mul_add(r, 0.5);
    let y = p.mul_add(r * r, r) + 1.0;
    y * f32::from_bits(((n as i32 + 127) as u32) << 23)
}

/// The rational approximation used by Eigen, right to the last digits.
#[inline(always)]
pub fn tanh(x: f32) -> f32 {
    let x = x.clamp(-7.905_331, 7.905_331);
    let s = x * x;
    let p = (-2.760_768_5e-16_f32)
        .mul_add(s, 2.000_188e-13)
        .mul_add(s, -8.604_672e-11)
        .mul_add(s, 5.122_297e-8)
        .mul_add(s, 1.485_722_4e-5)
        .mul_add(s, 6.372_619e-4)
        .mul_add(s, 4.893_524_6e-3);
    let q = 1.198_258_4e-6_f32.mul_add(s, 1.185_347_1e-4).mul_add(s, 2.268_434_6e-3).mul_add(s, 4.893_525e-3);
    x * p / q
}

#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
pub fn gelu(samples: &mut [f32]) {
    for x in samples {
        let inner = 0.797_884_6 * (0.044_715 * *x * *x).mul_add(*x, *x);
        *x *= 0.5_f32.mul_add(tanh(inner), 0.5);
    }
}

#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
pub fn silu(samples: &mut [f32]) {
    for x in samples {
        *x /= 1.0 + exp(-*x);
    }
}

#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sums = [0.0_f32; 8];
    for (a, b) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        for i in 0..8 {
            sums[i] = a[i].mul_add(b[i], sums[i]);
        }
    }
    sums.iter().sum()
}

/// `y += a x`
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
pub fn add_scaled(y: &mut [f32], a: f32, x: &[f32]) {
    for (y, x) in y.iter_mut().zip(x) {
        *y = a.mul_add(*x, *y);
    }
}

/// `y += a x`, number by number.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
pub fn add_product(y: &mut [f32], a: &[f32], x: &[f32]) {
    for ((y, a), x) in y.iter_mut().zip(a).zip(x) {
        *y = a.mul_add(*x, *y);
    }
}

#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
pub fn softmax(scores: &mut [f32]) {
    let top = scores.iter().fold(f32::MIN, |a, &b| a.max(b));
    let mut total = 0.0;
    for x in scores.iter_mut() {
        *x = exp(*x - top);
    }
    for x in scores.iter() {
        total += x;
    }
    for x in scores {
        *x /= total;
    }
}

#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
pub fn multiply_spectrum(a: &mut [realfft::num_complex::Complex32], b: &[realfft::num_complex::Complex32]) {
    for (a, b) in a.iter_mut().zip(b) {
        *a *= b;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_precision_is_read_well() {
        for (bits, value) in
            [(0x3c00, 1.0), (0xc000, -2.0), (0x3555, 0.333_251_95), (0, 0.0), (1, 5.960_464_5e-8)]
        {
            assert_eq!(half(bits), value);
        }
    }

    #[test]
    fn functions_match_the_exact_ones() {
        for i in -2000..2000 {
            let x = i as f32 * 0.01;
            assert!((exp(x) / x.exp() - 1.0).abs() < 1e-6, "exp {x}");
            assert!((tanh(x) - x.tanh()).abs() < 1e-6, "tanh {x}");
        }
    }

    #[test]
    #[allow(unused_unsafe)]
    fn matrices_multiply() {
        if !supported() {
            return;
        }
        // Widths with and without a remainder.
        for columns in [4, 10, 16, 35] {
            let weights: Vec<u16> = (0..columns * 16).map(|i| 0x3800 + (i * 37 % 2048) as u16).collect();
            let x: Vec<f32> = (0..columns).map(|i| (i as f32 * 0.7).sin()).collect();
            let mut y = [0.0; 16];
            // SAFETY: checked above.
            unsafe { multiply(&weights, &x, &mut y) };
            for (row, y) in weights.chunks(columns).zip(y) {
                let exact: f32 = row.iter().zip(&x).map(|(&w, x)| half(w) * x).sum();
                assert!((exact - y).abs() < 1e-4, "{exact} {y}");
            }
        }
    }
}
