//! Qwen3.5 解码器层
//!
//! 支持两种层类型:
//! - linear_attention: GatedDeltaNet (默认)
//! - full_attention: 标准 Self-Attention + RoPE

use candle_core::{DType, Device, Module, Result, Tensor};
use candle_nn::{linear_no_bias, Activation, Linear, VarBuilder};

use super::config::Qwen3_5Config;
use super::gated_delta::{GatedDeltaCache, GatedDeltaNet};

pub struct Qwen3_5Attention {
    q_proj: Linear,
    k_proj: Linear,
    v_proj: Linear,
    o_proj: Linear,
    num_heads: usize,
    num_kv_heads: usize,
    head_dim: usize,
    rope_theta: f64,
}

impl Qwen3_5Attention {
    pub fn new(cfg: &Qwen3_5Config, vb: VarBuilder) -> Result<Self> {
        let num_heads = cfg.num_attention_heads;
        let num_kv_heads = cfg.num_key_value_heads;
        let head_dim = cfg.hidden_size / num_heads;

        Ok(Self {
            q_proj: linear_no_bias(cfg.hidden_size, num_heads * head_dim, vb.pp("q_proj"))?,
            k_proj: linear_no_bias(cfg.hidden_size, num_kv_heads * head_dim, vb.pp("k_proj"))?,
            v_proj: linear_no_bias(cfg.hidden_size, num_kv_heads * head_dim, vb.pp("v_proj"))?,
            o_proj: linear_no_bias(num_heads * head_dim, cfg.hidden_size, vb.pp("o_proj"))?,
            num_heads,
            num_kv_heads,
            head_dim,
            rope_theta: cfg.rope_theta,
        })
    }

    pub fn forward(&self, hidden_states: &Tensor) -> Result<Tensor> {
        let (b, seq_len, _) = hidden_states.dims3()?;

        let q = self.q_proj.forward(hidden_states)?;
        let k = self.k_proj.forward(hidden_states)?;
        let v = self.v_proj.forward(hidden_states)?;

        let q = q.reshape((b, seq_len, self.num_heads, self.head_dim))?;
        let k = k.reshape((b, seq_len, self.num_kv_heads, self.head_dim))?;
        let v = v.reshape((b, seq_len, self.num_kv_heads, self.head_dim))?;

        let q = apply_rotary_emb(&q, self.rope_theta, hidden_states.device())?;
        let k = apply_rotary_emb(&k, self.rope_theta, hidden_states.device())?;

        let q = q.transpose(1, 2)?;
        let k = k.transpose(1, 2)?;
        let v = v.transpose(1, 2)?;

        let k = repeat_kv(k, self.num_heads / self.num_kv_heads)?;
        let v = repeat_kv(v, self.num_heads / self.num_kv_heads)?;

        let scale = 1.0 / (self.head_dim as f64).sqrt();
        let attn_weights = q.matmul(&k.transpose(2, 3)?)?;
        let attn_weights = (attn_weights * scale)?;

        let attn_weights = candle_nn::ops::softmax_last_dim(&attn_weights)?;

        let attn_output = attn_weights.matmul(&v)?;
        let attn_output = attn_output.transpose(1, 2)?.contiguous()?;
        let attn_output = attn_output.reshape((b, seq_len, self.num_heads * self.head_dim))?;

        self.o_proj.forward(&attn_output)
    }
}

fn repeat_kv(xs: Tensor, n_rep: usize) -> Result<Tensor> {
    if n_rep == 1 {
        return Ok(xs);
    }
    let (b, n_kv_heads, seq_len, head_dim) = xs.dims4()?;
    let xs = xs
        .unsqueeze(2)?
        .expand((b, n_kv_heads, n_rep, seq_len, head_dim), false)?
        .reshape((b, n_kv_heads * n_rep, seq_len, head_dim))?;
    Ok(xs)
}

fn apply_rotary_emb(xs: &Tensor, theta: f64, _device: &Device) -> Result<Tensor> {
    let (b, seq_len, num_heads, head_dim) = xs.dims4()?;
    let half_dim = head_dim / 2;
    if half_dim == 0 {
        return Ok(xs.clone());
    }

    let freqs: Vec<f64> = (0..half_dim)
        .map(|i| 1.0 / theta.powf((2 * i) as f64 / head_dim as f64))
        .collect();
    let positions: Vec<f64> = (0..seq_len).map(|i| i as f64).collect();

    let freqs_tensor = Tensor::from_vec(freqs, (1, half_dim), xs.device())?;
    let pos_tensor = Tensor::from_vec(positions, (seq_len, 1), xs.device())?;
    let angles = pos_tensor.matmul(&freqs_tensor)?;

    let cos = angles.cos()?.to_dtype(DType::F32)?;
    let sin = angles.sin()?.to_dtype(DType::F32)?;

    let cos = cos
        .unsqueeze(0)?
        .unsqueeze(2)?
        .expand((b, seq_len, num_heads, half_dim), false)?;
    let sin = sin
        .unsqueeze(0)?
        .unsqueeze(2)?
        .expand((b, seq_len, num_heads, half_dim), false)?;

    let xs_f32 = xs.to_dtype(DType::F32)?;
    let x1 = xs_f32.narrow(3, 0, half_dim)?;
    let x2 = xs_f32.narrow(3, half_dim, head_dim - half_dim)?;

    let out1 = x1
        .broadcast_mul(&cos)?
        .broadcast_sub(&x2.broadcast_mul(&sin)?)?;
    let out2 = x2
        .broadcast_mul(&cos)?
        .broadcast_add(&x1.broadcast_mul(&sin)?)?;

    let result = Tensor::cat(&[&out1, &out2], 3)?;
    result.to_dtype(xs.dtype())
}

/// Qwen3.5 解码器层
pub struct Qwen3_5DecoderLayer {
    linear_attn: Option<GatedDeltaNet>,
    self_attn: Option<Qwen3_5Attention>,
    mlp: Qwen3_5MLP,
    input_norm: candle_nn::LayerNorm,
    post_attn_norm: candle_nn::LayerNorm,
    is_linear: bool,
}

impl Qwen3_5DecoderLayer {
    pub fn new(cfg: &Qwen3_5Config, layer_idx: usize, vb: VarBuilder) -> Result<Self> {
        let is_linear = cfg.is_linear_layer(layer_idx);

        let (linear_attn, self_attn) = if is_linear {
            (Some(GatedDeltaNet::new(cfg, vb.pp("linear_attn"))?), None)
        } else {
            (None, Some(Qwen3_5Attention::new(cfg, vb.pp("self_attn"))?))
        };

        let mlp = Qwen3_5MLP::new(cfg, vb.pp("mlp"))?;
        let input_norm =
            candle_nn::layer_norm(cfg.hidden_size, cfg.rms_norm_eps, vb.pp("input_layernorm"))?;
        let post_attn_norm = candle_nn::layer_norm(
            cfg.hidden_size,
            cfg.rms_norm_eps,
            vb.pp("post_attention_layernorm"),
        )?;

        Ok(Self {
            linear_attn,
            self_attn,
            mlp,
            input_norm,
            post_attn_norm,
            is_linear,
        })
    }

    pub fn forward(
        &self,
        hidden_states: &Tensor,
        cache: &mut Option<&mut GatedDeltaCache>,
        layer_idx: usize,
    ) -> Result<Tensor> {
        let hidden = {
            let normed = self.input_norm.forward(hidden_states)?;
            let attn_out = if self.is_linear {
                let layer_cache = cache.as_mut().and_then(|c| c.get_mut(layer_idx));
                self.linear_attn
                    .as_ref()
                    .expect("linear_attn must be set for linear attention layers")
                    .forward(&normed, layer_cache)?
            } else {
                self.self_attn
                    .as_ref()
                    .expect("self_attn must be set for full attention layers")
                    .forward(&normed)?
            };
            hidden_states.add(&attn_out)?
        };
        let normed = self.post_attn_norm.forward(&hidden)?;
        let mlp_out = self.mlp.forward(&normed)?;
        hidden.add(&mlp_out)
    }
}

/// SwiGLU MLP: (x@W_gate ⊙ silu(x@W_up)) @ W_down
pub struct Qwen3_5MLP {
    gate_proj: Linear,
    up_proj: Linear,
    down_proj: Linear,
}

impl Qwen3_5MLP {
    pub fn new(cfg: &Qwen3_5Config, vb: VarBuilder) -> Result<Self> {
        Ok(Self {
            gate_proj: linear_no_bias(cfg.hidden_size, cfg.intermediate_size, vb.pp("gate_proj"))?,
            up_proj: linear_no_bias(cfg.hidden_size, cfg.intermediate_size, vb.pp("up_proj"))?,
            down_proj: linear_no_bias(cfg.intermediate_size, cfg.hidden_size, vb.pp("down_proj"))?,
        })
    }

    pub fn forward(&self, xs: &Tensor) -> Result<Tensor> {
        let gate = Activation::Silu.forward(&self.gate_proj.forward(xs)?)?;
        let up = self.up_proj.forward(xs)?;
        let gated = gate.mul(&up)?;
        self.down_proj.forward(&gated)
    }
}
