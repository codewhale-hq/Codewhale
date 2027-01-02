//! Zapformer (`zapformer_v10`, causal) encoder for tinyasr.
//!
//! Shares the TZF weight format, SIMD `Linear` / `gemm` kernels, Fbank front-end, and TDT + LSTM
//! decoder/joiner with Zipformer2. Activations are row-major `t x channels`.

use alloc::vec;
use alloc::vec::Vec;

#[cfg(not(feature = "std"))]
use crate::compat::{F32Ext, F64Ext};
use crate::kernels::{Linear, Packed, Quant, QuantF, Weight, exp, gemm, gemm_attn_qk, gemm_attn_wv, ln, map, sigmoid, sigmoid_inplace};
use crate::model::{Data, R, SHAPE, Tensors};
use crate::pool::{any, copy, give, zeros};

const FW: usize = 19; // frequency width after the 3 front-end 3x3 convolutions
const C3: usize = 128; // channels out of conv.5 / into ConvNeXt
const NUM_FREQS: usize = 64;

#[inline(always)]
fn softplus(x: f32) -> f32 {
    x.max(0.0) + ln(1.0 + exp(-x.abs()))
}

/// Swash(x) = 0.25 * softplus(4*x - 1.0) - 0.08 * x - 0.07831542175, in place.
fn swash(x: &mut [f32]) {
    #[cfg(any(target_arch = "aarch64", all(target_arch = "wasm32", target_feature = "simd128")))]
    let x = {
        let n = x.len() / 4 * 4;
        crate::kernels::swash4(&mut x[..n]);
        &mut x[n..]
    };
    map(x, |v| 0.25 * softplus(4.0 * v - 1.0) - 0.08 * v - 0.078_315_42);
}

/// SiLU(x) = x * sigmoid(x), in place.
fn silu(x: &mut [f32]) {
    #[cfg(any(target_arch = "aarch64", all(target_arch = "wasm32", target_feature = "simd128")))]
    let x = {
        let n = x.len() / 4 * 4;
        crate::kernels::silu4(&mut x[..n]);
        &mut x[n..]
    };
    map(x, |v| v * sigmoid(v));
}

#[inline(always)]
fn add(a: &mut [f32], b: &[f32]) {
    for (x, &y) in a.iter_mut().zip(b) {
        *x += y;
    }
}

fn transpose_2d(x: &[f32], rows: usize, cols: usize) -> Vec<f32> {
    let mut y = vec![0.0; rows * cols];
    for r in 0..rows {
        for c in 0..cols {
            y[c * rows + r] = x[r * cols + c];
        }
    }
    y
}

/// Depthwise tap accumulation: `a[c] = bias[c] + sum_k w_k[c] * x_k[c]`, register-blocked in chunks of 64/16 channels.
#[inline(always)]
fn taps<'a>(a: &mut [f32], b: Option<&[f32]>, it: impl Iterator<Item = (&'a [f32], &'a [f32])> + Clone) {
    #[inline(always)]
    fn block<'a, const B: usize>(out: &mut [f32], init: Option<&[f32]>, c0: usize, it: impl Iterator<Item = (&'a [f32], &'a [f32])>) {
        let mut acc: [f32; B] = match init {
            Some(bias) => bias[c0..c0 + B].try_into().unwrap(),
            None => [0.0; B],
        };
        for (w, x) in it {
            let (w, x): (&[f32; B], &[f32; B]) = (w[c0..c0 + B].try_into().unwrap(), x[c0..c0 + B].try_into().unwrap());
            for l in 0..B {
                acc[l] += w[l] * x[l];
            }
        }
        out[c0..c0 + B].copy_from_slice(&acc);
    }
    crate::kernels::vector(#[inline(always)] || {
        let d = a.len();
        let mut c0 = 0;
        while c0 + 64 <= d {
            block::<64>(a, b, c0, it.clone());
            c0 += 64;
        }
        while c0 + 16 <= d {
            block::<16>(a, b, c0, it.clone());
            c0 += 16;
        }
        if c0 < d {
            match b {
                Some(bias) => a[c0..].copy_from_slice(&bias[c0..]),
                None => a[c0..].fill(0.0),
            }
            for (w, x) in it {
                for ((o, &wi), &xi) in a[c0..].iter_mut().zip(&w[c0..]).zip(&x[c0..]) {
                    *o += wi * xi;
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------- norms

struct RmsNorm {
    scale: f32,
    eps2: f32,
}

impl RmsNorm {
    fn load(w: &mut Tensors, k: &str) -> R<Self> {
        let scale = w.scalar(&crate::compat::cat2(k, ".scale"))?;
        let eps = w.scalar(&crate::compat::cat2(k, ".eps"))?;
        if !scale.is_finite() || !eps.is_finite() {
            return Err(SHAPE);
        }
        Ok(Self { scale, eps2: (eps * eps).max(1e-12) })
    }

    fn apply(&self, x: &mut [f32], d: usize) {
        let inv_d = 1.0 / d as f32;
        for row in x.chunks_exact_mut(d) {
            let s = crate::kernels::sum_sq(row);
            let mult = self.scale / (s * inv_d + self.eps2).sqrt();
            for v in row.iter_mut() {
                *v *= mult;
            }
        }
    }
}

struct CausalSeqNorm {
    scale: f32,
    offset: f32,
    ballast_frames: f32,
    ballast_sum: f32,
}

impl CausalSeqNorm {
    fn load(w: &mut Tensors, k: &str) -> R<Self> {
        let scale = w.scalar(&crate::compat::cat2(k, ".scale"))?;
        let offset = w.scalar(&crate::compat::cat2(k, ".offset"))?;
        let ballast_rms = w.scalar(&crate::compat::cat2(k, ".ballast_rms"))?;
        let bf_raw = w.scalar(&crate::compat::cat2(k, ".ballast_frames"))?;
        if !scale.is_finite() || !offset.is_finite() || !ballast_rms.is_finite() || !bf_raw.is_finite() {
            return Err(SHAPE);
        }
        let ballast_frames = 100.0 * bf_raw.abs();
        let ballast_sum = ballast_frames * ballast_rms * ballast_rms;
        Ok(Self { scale, offset, ballast_frames, ballast_sum })
    }

    fn apply(&self, x: &mut [f32], d: usize) {
        let inv_d = 1.0 / d as f32;
        let mut run = self.ballast_sum;
        for (t, row) in x.chunks_exact_mut(d).enumerate() {
            let s = crate::kernels::sum_sq(row);
            run += s * inv_d;
            let len = self.ballast_frames + (t + 1) as f32;
            let mult = self.scale * (len / run.max(1e-12)).sqrt() + self.offset;
            for v in row.iter_mut() {
                *v *= mult;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------- frontend

struct ZapEmbed {
    c0: Linear,     // 1 -> 16, 3x3 stride (1,1) pad (0,1)
    c1: Linear,     // 16 -> 64, 3x3 stride (2,2) pad (0,0)
    c2: Linear,     // 64 -> 128, 3x3 stride (1,2) pad (0,0)
    dw_w: Vec<f32>, // 7 x 7 x 128 (tap-major)
    dw_b: Vec<f32>,
    pw1: Linear,
    pw2: Linear,
    out: Linear, // input order (f, c) permuted at load from PyTorch's (c, f)
}

#[allow(clippy::too_many_arguments)]
fn conv3_swash<const CIN: usize>(
    x: &[f32],
    t: usize,
    f: usize,
    lin: &Linear,
    st: usize,
    sf: usize,
    pf: usize,
    pad: usize,
) -> (Vec<f32>, usize, usize) {
    let cin = CIN;
    let to = (t - 3) / st + 1;
    let fo = (f + 2 * pf - 3) / sf + 1;
    let tb = ((1 << 18) / (fo * 9 * cin)).max(1);
    let n = lin.n();
    let mut y = zeros((to + 2 * pad) * fo * n);
    crate::par::chunks_mut(&mut y[pad * fo * n..(pad + to) * fo * n], tb * fo * n, to * fo * 9 * cin * n, |blk, yo| {
        let (i0, nb) = (blk * tb, yo.len() / (fo * n));
        let mut col = zeros(nb * fo * 9 * cin);
        for i in i0..i0 + nb {
            for j in 0..fo {
                let row = &mut col[((i - i0) * fo + j) * 9 * cin..((i - i0) * fo + j + 1) * 9 * cin];
                for a in 0..3 {
                    for b in 0..3 {
                        let (tt, ff) = (i * st + a, (j * sf + b) as isize - pf as isize);
                        let d: &mut [f32; CIN] = (&mut row[(a * 3 + b) * cin..(a * 3 + b + 1) * cin]).try_into().unwrap();
                        *d = if ff >= 0 && (ff as usize) < f {
                            let s0 = (tt * f + ff as usize) * cin;
                            x[s0..s0 + cin].try_into().unwrap()
                        } else {
                            [0.0; CIN]
                        };
                    }
                }
            }
        }
        let mut yb = lin.apply(&col, nb * fo);
        swash(&mut yb);
        yo.copy_from_slice(&yb);
        give(col);
        give(yb);
    });
    (y, to, fo)
}

impl ZapEmbed {
    #[cold]
    fn load(w: &mut Tensors, d0: usize) -> R<Self> {
        let (od, odata) = w.take("encoder_embed.out.weight")?;
        let ok = FW * C3;
        if od.first() != Some(&d0) || od[1..].iter().product::<usize>() != ok {
            return Err(SHAPE);
        }
        let perm = |p: usize| (p % C3) * FW + p / C3;
        let out_w = match odata {
            Data::Int(q) if q.per_row(ok) => Weight::I8(QuantF::new(d0, ok, |j, p| q.code(j, perm(p)), |j| q.scale(j, 0))),
            data => {
                let ow = data.f32(&od);
                let ow2: Vec<f32> = (0..d0 * ok).map(|i| ow[(i / ok) * ok + perm(i % ok)]).collect();
                Weight::F32(Packed::from_rows(&ow2, d0, ok))
            }
        };
        let pw1 = w.linear("encoder_embed.convnext.pointwise_conv1", true, None, C3)?;
        Ok(Self {
            c0: w.conv_linear("encoder_embed.conv.0", 16, 1)?,
            c1: w.conv_linear("encoder_embed.conv.3", 64, 16)?,
            c2: w.conv_linear("encoder_embed.conv.5", C3, 64)?,
            dw_w: transpose_2d(&w.vec("encoder_embed.convnext.depthwise_conv.weight", C3 * 49)?, C3, 49),
            dw_b: w.vec("encoder_embed.convnext.depthwise_conv.bias", C3)?,
            pw2: w.linear("encoder_embed.convnext.pointwise_conv2", true, Some(C3), pw1.n())?,
            pw1,
            out: Linear { w: out_w, b: Some(w.vec("encoder_embed.out.bias", d0)?) },
        })
    }

    /// Features (t x 80) -> (t' x d0), t' = (t - 7) / 2.
    fn forward(&self, feats: &[f32], t: usize) -> (Vec<f32>, usize) {
        let (x0, t0, f0) = conv3_swash::<1>(feats, t, 80, &self.c0, 1, 1, 1, 0);
        let (x1, t1, f1) = conv3_swash::<16>(&x0, t0, f0, &self.c1, 2, 2, 0, 0);
        give(x0);
        // ConvNeXt uses symmetric padding (3, 3) in time and freq.
        let (rows, tc, _) = conv3_swash::<64>(&x1, t1, f1, &self.c2, 1, 2, 0, 3);
        give(x1);

        let row = FW * C3;
        let tb = (128 / FW).max(1);
        let mut z = zeros(tc * row);
        let work = tc * FW * (2 * C3 * self.pw1.n() + 49 * C3);
        crate::par::chunks_mut(&mut z, tb * row, work, |blk, zo| {
            let (i0, nb) = (blk * tb, zo.len() / row);
            let mut y = zeros(nb * row);
            for i in i0..i0 + nb {
                for f in 0..FW {
                    let a = &mut y[(i - i0) * row + f * C3..(i - i0) * row + (f + 1) * C3];
                    let (f0, f1) = (3usize.saturating_sub(f), 7.min(FW + 3 - f));
                    let tap = |dt: usize, df: usize| {
                        let ff = f + df - 3;
                        (
                            &self.dw_w[(dt * 7 + df) * C3..(dt * 7 + df + 1) * C3],
                            &rows[(i + dt) * row + ff * C3..(i + dt) * row + (ff + 1) * C3],
                        )
                    };
                    taps(a, Some(&self.dw_b), (0..7).flat_map(|dt| (f0..f1).map(move |df| (dt, df))).map(|(dt, df)| tap(dt, df)));
                }
            }
            let mut h = self.pw1.apply(&y, nb * FW);
            swash(&mut h);
            let mut zb = self.pw2.apply(&h, nb * FW);
            add(&mut zb, &rows[(3 + i0) * row..(3 + i0 + nb) * row]);
            zo.copy_from_slice(&zb);
            [y, h, zb].into_iter().for_each(give);
        });
        give(rows);

        let mut out = self.out.apply(&z, tc);
        give(z);
        for v in out.iter_mut() {
            *v *= 0.15;
        }
        (out, tc)
    }
}

// ---------------------------------------------------------------------------------------------- relpos basis

/// Triangular angular-frequency basis for relative lags `-(t-1)..=(t-1)`.
/// Returns row-major `(2*t - 1) x (2 * NUM_FREQS)` where each row is `[re[0..64], im[0..64]]`.
fn angular_freq_basis(t: usize) -> Vec<f32> {
    let low = 0.001f64;
    let lo = low.ln();
    let hi = (1.0 + low).ln();
    let mut freqs = [0.0f64; NUM_FREQS];
    for k in 1..NUM_FREQS {
        let a = lo + (hi - lo) * (k as f64) / ((NUM_FREQS - 1) as f64);
        freqs[k] = core::f64::consts::PI * (core::f64::consts::E.powf(a) - low);
    }
    let mut wl = [0.0f64; NUM_FREQS];
    let mut wr = [0.0f64; NUM_FREQS];
    let mut sf = [0.0f64; NUM_FREQS];
    for k in 0..NUM_FREQS {
        wl[k] = if k == 0 { freqs[1] - freqs[0] } else { freqs[k] - freqs[k - 1] };
        wr[k] = if k + 1 == NUM_FREQS { freqs[NUM_FREQS - 1] - freqs[NUM_FREQS - 2] } else { freqs[k + 1] - freqs[k] };
        sf[k] = 0.5 * (wl[k] + wr[k]);
    }

    let n_lags = 2 * t - 1;
    let nf2 = 2 * NUM_FREQS;
    let mut basis = vec![0.0f32; n_lags * nf2];
    let zero_idx = t - 1;
    for k in 0..NUM_FREQS {
        basis[zero_idx * nf2 + k] = 1.0;
    }
    // Exact symmetry: re(-dt) = re(dt), im(-dt) = -im(dt) -> half the cos/sin evaluations.
    for d in 1..t {
        let dt = d as f64;
        let t2 = dt * dt;
        let pos_off = (zero_idx + d) * nf2;
        let neg_off = (zero_idx - d) * nf2;
        for k in 0..NUM_FREQS {
            let c = freqs[k];
            let ang = c * dt;
            let ang_r = (c - wr[k]) * dt;
            let ang_l = (c + wl[k]) * dt;
            let inv_sf = 1.0 / sf[k];
            let re = (((ang.cos() - ang_r.cos()) / (wr[k] * t2) + (ang.cos() - ang_l.cos()) / (wl[k] * t2)) * inv_sf) as f32;
            let im = (((ang.sin() - ang_r.sin()) / (wr[k] * t2) + (ang.sin() - ang_l.sin()) / (wl[k] * t2)) * inv_sf) as f32;
            basis[pos_off + k] = re;
            basis[pos_off + NUM_FREQS + k] = im;
            basis[neg_off + k] = re;
            basis[neg_off + NUM_FREQS + k] = -im;
        }
    }
    basis
}

// ---------------------------------------------------------------------------------------------- blocks

struct ZapFfn {
    in_proj: Linear,
    out_proj: Linear, // ActivationAndLinear(SiLU)
}

impl ZapFfn {
    fn load(w: &mut Tensors, p: &str, dim: usize) -> R<Self> {
        let in_proj = w.linear(&crate::compat::cat2(p, ".in_proj"), true, None, dim)?;
        let out_proj = w.linear(&crate::compat::cat2(p, ".out_proj"), true, Some(dim), in_proj.n())?;
        Ok(Self { in_proj, out_proj })
    }

    fn forward(&self, x: &[f32], t: usize) -> Vec<f32> {
        let mut h = self.in_proj.apply(x, t);
        silu(&mut h);
        let y = self.out_proj.apply(&h, t);
        give(h);
        y
    }
}

struct ZapConv {
    in_proj: Linear,
    dw_w: Vec<f32>, // kernel x dim (tap-major)
    wm_w: Vec<f32>, // dim
    out_proj: Linear, // ActivationAndLinear(SiLU)
    dim: usize,
    kernel: usize,
}

impl ZapConv {
    fn load(w: &mut Tensors, p: &str, dim: usize, kernel: usize) -> R<Self> {
        Ok(Self {
            in_proj: w.linear(&crate::compat::cat2(p, ".in_proj"), true, Some(2 * dim), dim)?,
            dw_w: transpose_2d(&w.vec(&crate::compat::cat2(p, ".depthwise_conv.weight"), dim * kernel)?, dim, kernel),
            wm_w: w.vec(&crate::compat::cat2(p, ".weighted_mean.weights"), dim)?,
            out_proj: w.linear(&crate::compat::cat2(p, ".out_proj"), true, Some(dim), dim)?,
            dim,
            kernel,
        })
    }

    fn forward(&self, x: &[f32], t: usize) -> Vec<f32> {
        let d = self.dim;
        let k = self.kernel;
        let left_pad = k - 1;
        // input_scale = 3.0
        let mut xs = copy(x);
        for v in xs.iter_mut() {
            *v *= 3.0;
        }
        let xy = self.in_proj.apply(&xs, t);
        give(xs);

        // Split (x_part, y_gate) and vectorize sigmoid on y_gate
        let mut x_part = any(t * d);
        let mut y_gate = any(t * d);
        for i in 0..t {
            let src = &xy[i * 2 * d..(i + 1) * 2 * d];
            x_part[i * d..(i + 1) * d].copy_from_slice(&src[..d]);
            y_gate[i * d..(i + 1) * d].copy_from_slice(&src[d..2 * d]);
        }
        give(xy);
        sigmoid_inplace(&mut y_gate);

        // Causal depthwise conv1d + causal weighted mean, then multiply by y_gate
        let mut h = any(t * d);
        let mut cumsum = vec![0.0f32; d];
        for i in 0..t {
            let cur = &x_part[i * d..(i + 1) * d];
            for c in 0..d {
                cumsum[c] += cur[c];
            }
            let inv_n = 1.0 / (i + 1) as f32;
            let dst = &mut h[i * d..(i + 1) * d];
            // tap j in 0..k reads time (i + j - left_pad); valid when i + j >= left_pad
            let j0 = left_pad.saturating_sub(i);
            taps(
                dst,
                None,
                (j0..k).map(|j| {
                    let ti = i + j - left_pad;
                    (&self.dw_w[j * d..(j + 1) * d], &x_part[ti * d..(ti + 1) * d])
                }),
            );
            let yg = &y_gate[i * d..(i + 1) * d];
            for c in 0..d {
                dst[c] = (dst[c] + cumsum[c] * inv_n * self.wm_w[c]) * yg[c];
            }
        }
        give(x_part);
        give(y_gate);

        silu(&mut h);
        let out = self.out_proj.apply(&h, t);
        give(h);
        out
    }
}

struct ZapAttn {
    in_norm: RmsNorm,
    qkp_in_proj: Linear,
    rel_w: Vec<f32>, // heads * pd * (2*NUM_FREQS)
    vg_in_proj: Linear,
    wm_w: Vec<f32>, // heads * vd
    out_proj: Linear,
    heads: usize,
    qd: usize,
    pd: usize,
    vd: usize,
}

impl ZapAttn {
    fn load(w: &mut Tensors, p: &str, dim: usize, heads: usize, qd: usize, pd: usize, vd: usize) -> R<Self> {
        let nf2 = 2 * NUM_FREQS;
        Ok(Self {
            in_norm: RmsNorm::load(w, &crate::compat::cat2(p, ".in_norm"))?,
            qkp_in_proj: w.linear(&crate::compat::cat2(p, ".qkp_in_proj"), true, Some(heads * (2 * qd + pd)), dim)?,
            rel_w: w.vec(&crate::compat::cat2(p, ".rel_pos.weight"), heads * pd * nf2)?,
            vg_in_proj: w.linear(&crate::compat::cat2(p, ".vg_in_proj"), true, Some(3 * heads * vd), dim)?,
            wm_w: w.vec(&crate::compat::cat2(p, ".weighted_mean.weights"), heads * vd)?,
            out_proj: w.linear(&crate::compat::cat2(p, ".out_proj"), true, Some(dim), heads * vd)?,
            heads,
            qd,
            pd,
            vd,
        })
    }

    fn forward(
        &self,
        x_qkp: &[f32],
        x_vg: &[f32],
        t: usize,
        dim: usize,
        basis_p: &Packed, // packed (2*t - 1) x (2*NUM_FREQS)
        chunk_s: usize, // 0 = full context, >0 = chunk size at this stack's rate
        left_chunks: usize,
    ) -> Vec<f32> {
        let (h, qd, pd, vd) = (self.heads, self.qd, self.pd, self.vd);
        let qdim = h * qd;
        let vdim = h * vd;
        let qkp_dim = 2 * qdim + h * pd;
        let n_lags = 2 * t - 1;

        let mut xq = copy(x_qkp);
        self.in_norm.apply(&mut xq, dim);
        let qkp = self.qkp_in_proj.apply(&xq, t);
        give(xq);

        // Precompute rel_w_basis = rel_w @ basis.T: (h * pd) x n_lags
        let rwb = gemm(&self.rel_w, h * pd, basis_p, None);

        // Value & gates: vg_in_proj(x_vg) -> (t x 3*vdim), vectorized sigmoid
        let vg = self.vg_in_proj.apply(x_vg, t);
        let mut v_all = any(t * vdim);
        let mut g_in = any(t * vdim);
        let mut g_out = any(t * vdim);
        for i in 0..t {
            let src = &vg[i * 3 * vdim..(i + 1) * 3 * vdim];
            v_all[i * vdim..(i + 1) * vdim].copy_from_slice(&src[..vdim]);
            g_in[i * vdim..(i + 1) * vdim].copy_from_slice(&src[vdim..2 * vdim]);
            g_out[i * vdim..(i + 1) * vdim].copy_from_slice(&src[2 * vdim..3 * vdim]);
        }
        give(vg);
        sigmoid_inplace(&mut g_in);
        sigmoid_inplace(&mut g_out);
        for (v, &g) in v_all.iter_mut().zip(&g_in) {
            *v *= g;
        }
        give(g_in);

        // Causal weighted mean over gated v_all
        let mut wm = any(t * vdim);
        let mut cumsum = vec![0.0f32; vdim];
        for i in 0..t {
            let vrow = &v_all[i * vdim..(i + 1) * vdim];
            let wrow = &mut wm[i * vdim..(i + 1) * vdim];
            let inv_n = 1.0 / (i + 1) as f32;
            for c in 0..vdim {
                cumsum[c] += vrow[c];
                wrow[c] = cumsum[c] * inv_n * self.wm_w[c];
            }
        }

        // Per-head Q, K*scale, P, V -> attention -> out_v (t x vdim)
        let k_scale = 1.0 / (qd as f32).sqrt();
        let mut out_v = any(t * vdim);

        let mut head_outs = any(h * t * vd);
        crate::par::chunks_mut(&mut head_outs, t * vd, h * t * t * (qd + vd), |hi, out_h| {
            let mut qh = any(t * qd);
            let mut ph = any(t * pd);
            for i in 0..t {
                let row = &qkp[i * qkp_dim..(i + 1) * qkp_dim];
                let qs = &row[hi * qd..(hi + 1) * qd];
                let qd_dst = &mut qh[i * qd..(i + 1) * qd];
                for c in 0..qd {
                    qd_dst[c] = qs[c] * k_scale;
                }
                ph[i * pd..(i + 1) * pd].copy_from_slice(&row[2 * qdim + hi * pd..2 * qdim + (hi + 1) * pd]);
            }

            // scores = (qh * k_scale) @ kh^T: (t x t)
            let mut scores = gemm_attn_qk(&qh, t, &qkp, t, qd, qkp_dim, qdim + hi * qd);

            // pos_all = ph @ rwb_h: ph is (t x pd), rwb_h is (pd x n_lags)
            let rwb_h = &rwb[hi * pd * n_lags..(hi + 1) * pd * n_lags];
            let rwb_p = Packed::from_cols(rwb_h, pd, n_lags);
            let pos_all = gemm(&ph, t, &rwb_p, None);

            // Add strided pos_scores, apply chunk mask if streaming, softmax each row
            for i in 0..t {
                let srow = &mut scores[i * t..(i + 1) * t];
                let prow = &pos_all[i * n_lags + (t - 1 - i)..i * n_lags + (t - 1 - i) + t];
                let (lo_j, hi_j) = if chunk_s > 0 {
                    let tc = i / chunk_s;
                    let lo_c = tc.saturating_sub(left_chunks);
                    (lo_c * chunk_s, ((tc + 1) * chunk_s).min(t))
                } else {
                    (0, t)
                };
                if lo_j == 0 && hi_j == t {
                    for j in 0..t {
                        srow[j] += prow[j];
                    }
                } else {
                    for j in 0..t {
                        srow[j] = if j < lo_j || j >= hi_j { -1000.0 } else { srow[j] + prow[j] };
                    }
                }
                crate::kernels::softmax_inplace(srow);
            }

            // out_h = scores (t x t) @ vh (t x vd)
            let oh = gemm_attn_wv(&scores, t, t, &v_all, vd, vdim, hi * vd);
            out_h.copy_from_slice(&oh);
            give(oh);

            [qh, ph, scores, pos_all].into_iter().for_each(give);
        });

        for hi in 0..h {
            let oh = &head_outs[hi * t * vd..(hi + 1) * t * vd];
            for i in 0..t {
                out_v[i * vdim + hi * vd..i * vdim + (hi + 1) * vd].copy_from_slice(&oh[i * vd..(i + 1) * vd]);
            }
        }
        give(head_outs);
        give(qkp);
        give(rwb);
        give(v_all);

        for i in 0..t * vdim {
            out_v[i] = (out_v[i] + wm[i]) * g_out[i];
        }
        give(wm);
        give(g_out);

        let y = self.out_proj.apply(&out_v, t);
        give(out_v);
        y
    }
}

struct ZapLayer {
    ff1: ZapFfn,
    attn: ZapAttn,
    conv: Option<ZapConv>,
    ff2: Option<ZapFfn>,
    norm: CausalSeqNorm,
}

impl ZapLayer {
    fn forward(
        &self,
        src: &mut [f32],
        t: usize,
        dim: usize,
        basis_p: &Packed,
        chunk_s: usize,
        left_chunks: usize,
    ) {
        let src_orig = copy(src);

        // ff1
        let f1 = self.ff1.forward(src, t);
        add(src, &f1);
        give(f1);

        // self_attn(src_pre_ff1 = src_orig, src)
        let sa = self.attn.forward(&src_orig, src, t, dim, basis_p, chunk_s, left_chunks);
        add(src, &sa);
        give(sa);

        // optional conv + ff2
        if let Some(conv) = &self.conv {
            let cv = conv.forward(src, t);
            add(src, &cv);
            give(cv);
            if let Some(ff2) = &self.ff2 {
                let f2 = ff2.forward(src, t);
                add(src, &f2);
                give(f2);
            }
        }

        // src = src_orig + 0.25 * (src - src_orig)
        for (s, &o) in src.iter_mut().zip(&src_orig) {
            *s = o + 0.25 * (*s - o);
        }
        give(src_orig);

        self.norm.apply(src, dim);
        for v in src.iter_mut() {
            *v = v.clamp(-5.0, 5.0);
        }
    }
}

struct ZapStack {
    ds: usize,
    dim: usize,
    proj: Linear,   // (dim x d0*ds)
    proj_t: Linear, // (d0*ds x dim)
    input_scale: f32,
    residual_scales: Vec<f32>, // nl + 1
    layers: Vec<ZapLayer>,
}

impl ZapStack {
    fn forward(&self, x_full: &mut [f32], t_pad: usize, d0: usize, chunk_size: usize, left_chunks: usize) {
        let t = t_pad / self.ds;
        let full_dim = d0 * self.ds;
        let dim = self.dim;
        let chunk_s = if chunk_size >= self.ds { chunk_size / self.ds } else { 0 };

        // Zero-copy downsample_by: x_full (t_pad x d0) is ALREADY row-major (t x (ds * d0))!
        let mut src = self.proj.apply(x_full, t);
        let mut bypass = vec![0.0f32; t * dim];
        let r0 = self.residual_scales[0];
        let isc = self.input_scale;
        for i in 0..t * dim {
            bypass[i] = r0 * src[i];
            src[i] *= isc;
        }

        let basis = angular_freq_basis(t);
        let basis_p = Packed::from_rows(&basis, 2 * t - 1, 2 * NUM_FREQS);
        for (l, layer) in self.layers.iter().enumerate() {
            layer.forward(&mut src, t, dim, &basis_p, chunk_s, left_chunks);
            let rl = self.residual_scales[l + 1];
            for (b, &s) in bypass.iter_mut().zip(&src) {
                *b += rl * s;
            }
        }
        give(src);

        let delta = self.proj_t.apply(&bypass, t);
        debug_assert_eq!(delta.len(), t * full_dim);
        add(x_full, &delta);
        give(delta);
        // Zero-copy upsample_by: x_full is back to (t_pad x d0)!
    }
}

// ---------------------------------------------------------------------------------------------- encoder

pub struct ZapEncoder {
    embed: ZapEmbed,
    stacks: Vec<ZapStack>,
    out_norm: RmsNorm,
    pub d0: usize,
    pub enc_dim: usize,
    ds_max: usize,
    out_ds: usize,
}

impl ZapEncoder {
    #[cold]
    pub(crate) fn load(w: &mut Tensors) -> R<Self> {
        let ns = w.c("n_stacks", 1, 16)?;
        let d0 = w.c("encoder_dim.0", 4, 4096)?;
        let out_ds = if w.cfg.contains_key("output_downsampling_factor") {
            w.c("output_downsampling_factor", 1, 16)?
        } else {
            2
        };
        let enc_dim = d0.checked_mul(out_ds).ok_or(SHAPE)?;

        let mut stacks = Vec::with_capacity(ns);
        let mut ds_max = 1usize;
        for s in 0..ns {
            let g = |w: &Tensors, k: &str, lo, hi| w.c(&crate::compat::cat_idx(&crate::compat::cat2(k, "."), s, ""), lo, hi);
            let dim = g(w, "encoder_dim", 4, 4096)?;
            let nl = g(w, "num_encoder_layers", 1, 64)?;
            let ds = g(w, "downsampling_factor", 1, 64)?;
            let heads = g(w, "num_heads", 1, 64)?;
            let qd = g(w, "query_head_dim", 1, 1024)?;
            let vd = g(w, "value_head_dim", 1, 1024)?;
            let pd = g(w, "pos_head_dim", 1, 1024)?;
            let kernel = g(w, "cnn_module_kernel", 0, 255)?;
            ds_max = ds_max.max(ds);

            let base = crate::compat::cat_idx("encoder.encoders.", s, "");
            let full_dim = d0.checked_mul(ds).ok_or(SHAPE)?;
            // Load proj.weight once as f32 (or dequantized) and pack BOTH proj and proj_t
            let (pd_dims, pdata) = w.take(&crate::compat::cat2(&base, ".proj.weight"))?;
            if pd_dims.first() != Some(&dim) || pd_dims[1..].iter().product::<usize>() != full_dim {
                return Err(SHAPE);
            }
            let (proj, proj_t) = match pdata {
                Data::Int(q) if q.row == full_dim && q.group % 16 == 0 => {
                    let proj_w = Weight::Int(Quant::new(dim, full_dim, q.group, q.bits == 4, |j, p| q.code(j, p), |j, c| q.scale(j, c * q.group)));
                    let pw_f32 = Data::Int(q).f32(&pd_dims);
                    let pwt_f32 = transpose_2d(&pw_f32, dim, full_dim);
                    (Linear { w: proj_w, b: None }, Linear { w: Weight::F32(Packed::from_rows(&pwt_f32, full_dim, dim)), b: None })
                }
                data => {
                    let pw_f32 = data.f32(&pd_dims);
                    let pwt_f32 = transpose_2d(&pw_f32, dim, full_dim);
                    (
                        Linear { w: Weight::F32(Packed::from_rows(&pw_f32, dim, full_dim)), b: None },
                        Linear { w: Weight::F32(Packed::from_rows(&pwt_f32, full_dim, dim)), b: None },
                    )
                }
            };

            let input_scale = w.scalar(&crate::compat::cat2(&base, ".input_scale"))?;
            if !input_scale.is_finite() {
                return Err(SHAPE);
            }
            let residual_scales = w.vec(&crate::compat::cat2(&base, ".residual_scales"), nl + 1)?;

            let mut layers = Vec::with_capacity(nl);
            for l in 0..nl {
                let p = crate::compat::cat_idx(&crate::compat::cat2(&base, ".layers."), l, "");
                let ff1 = ZapFfn::load(w, &crate::compat::cat2(&p, ".feed_forward1"), dim)?;
                let attn = ZapAttn::load(w, &crate::compat::cat2(&p, ".self_attn"), dim, heads, qd, pd, vd)?;
                let (conv, ff2) = if kernel > 0 {
                    (
                        Some(ZapConv::load(w, &crate::compat::cat2(&p, ".conv_module"), dim, kernel)?),
                        Some(ZapFfn::load(w, &crate::compat::cat2(&p, ".feed_forward2"), dim)?),
                    )
                } else {
                    (None, None)
                };
                let norm = CausalSeqNorm::load(w, &crate::compat::cat2(&p, ".norm"))?;
                layers.push(ZapLayer { ff1, attn, conv, ff2, norm });
            }

            stacks.push(ZapStack { ds, dim, proj, proj_t, input_scale, residual_scales, layers });
        }

        if ds_max % out_ds != 0 {
            return Err(SHAPE);
        }
        let out_norm = RmsNorm::load(w, "encoder.out_norm")?;
        let embed = ZapEmbed::load(w, d0)?;

        Ok(Self { embed, stacks, out_norm, d0, enc_dim, ds_max, out_ds })
    }

    /// Encode fbank features `(t x 80)` -> `(t_out x enc_dim)`.
    /// `chunk_size == 0` runs full-context; `chunk_size > 0` runs causal chunked streaming with `left_frames`.
    pub fn encode(&self, feats: &[f32], t: usize, lang_vec: &[f32], chunk_size: usize, left_frames: usize) -> (Vec<f32>, usize) {
        if t < 7 || feats.len() < t * 80 || lang_vec.len() != self.d0 {
            return (Vec::new(), 0);
        }
        let (mut e, tc) = self.embed.forward(feats, t);
        if tc == 0 {
            return (Vec::new(), 0);
        }
        let d0 = self.d0;
        e.chunks_exact_mut(d0).for_each(|r| add(r, lang_vec));

        // Pad to multiple of ds_max by repeating the last frame
        let t_pad = tc.div_ceil(self.ds_max) * self.ds_max;
        if t_pad > tc {
            let last = e[(tc - 1) * d0..tc * d0].to_vec();
            e.resize(t_pad * d0, 0.0);
            for i in tc..t_pad {
                e[i * d0..(i + 1) * d0].copy_from_slice(&last);
            }
        }

        let left_chunks = if chunk_size > 0 { left_frames / chunk_size } else { 0 };
        for st in &self.stacks {
            st.forward(&mut e, t_pad, d0, chunk_size, left_chunks);
        }

        // Output downsample_by(out_ds) + truncate to ceil(tc / out_ds) + out_norm
        let t_out = tc.div_ceil(self.out_ds);
        let enc_dim = self.enc_dim;
        e.truncate(t_out * enc_dim);
        self.out_norm.apply(&mut e, enc_dim);
        (e, t_out)
    }
}
