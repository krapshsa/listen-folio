#include "acc.cuh"
#include "add-id.cuh"
#include "arange.cuh"
#include "argmax.cuh"
#include "argsort.cuh"
#include "clamp.cuh"
#include "conv-transpose-1d.cuh"
#include "conv2d-dw.cuh"
#include "conv2d-transpose.cuh"
#include "conv2d.cuh"
#include "count-equal.cuh"
#include "cross-entropy-loss.cuh"
#include "cumsum.cuh"
#include "diag.cuh"
#include "diagmask.cuh"
#include "fattn.cuh"
#include "fill.cuh"
#include "gla.cuh"
#include "mmf.cuh"
#include "mmq.cuh"
#include "mmvq.cuh"
#include "opt-step-adamw.cuh"
#include "opt-step-sgd.cuh"
#include "out-prod.cuh"
#include "pad.cuh"
#include "pool2d.cuh"
#include "quantize.cuh"
#include "roll.cuh"
#include "rope.cuh"
#include "set-rows.cuh"
#include "set.cuh"
#include "softcap.cuh"
#include "solve_tri.cuh"
#include "ssm-conv.cuh"
#include "ssm-scan.cuh"
#include "sum.cuh"
#include "sumrows.cuh"
#include "top-k.cuh"
#include "topk-moe.cuh"
#include "tri.cuh"
#include "tsembd.cuh"
#include "upscale.cuh"
#include "wkv.cuh"

namespace {
// Avoid __FILE__ so the release executable never embeds local build paths.
[[noreturn]] void abort_disabled_kernel(const char * name) {
    ggml_abort("disabled-kernels.cu", 0, "CUDA kernel is disabled in ListenFolio: %s", name);
}
} // namespace

// Capability probes return false so ggml-cuda falls back to cuBLAS or standard paths.
bool ggml_cuda_flash_attn_ext_supported(int, const ggml_tensor *) {
    return false;
}

bool ggml_cuda_should_use_mmq(enum ggml_type, int, int64_t, int64_t) {
    return false;
}

bool ggml_cuda_should_use_mmf(
    enum ggml_type, int, int, const int64_t *, const size_t *, const int, bool) {
    return false;
}

bool ggml_cuda_should_use_topk_moe(
    const ggml_tensor *, const ggml_tensor *, const ggml_tensor *, const ggml_tensor *, const ggml_tensor *, int) {
    return false;
}

std::initializer_list<enum ggml_op> ggml_cuda_topk_moe_ops(bool, bool) {
    return {};
}

// Disabled kernels never called by ListenFolio's F16 Whisper inference graph.
void ggml_cuda_flash_attn_ext(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("flash_attn_ext");
}

void ggml_cuda_mul_mat_q(
    ggml_backend_cuda_context &, const ggml_tensor *, const ggml_tensor *, const ggml_tensor *, ggml_tensor *) {
    abort_disabled_kernel("mul_mat_q");
}

void ggml_cuda_op_mul_mat_q(
    ggml_backend_cuda_context &, const ggml_tensor *, const ggml_tensor *, ggml_tensor *, const char *, const float *,
    const char *, float *, int64_t, int64_t, int64_t, int64_t, cudaStream_t) {
    abort_disabled_kernel("op_mul_mat_q");
}

void ggml_cuda_mul_mat_f(
    ggml_backend_cuda_context &, const ggml_tensor *, const ggml_tensor *, const ggml_tensor *, ggml_tensor *) {
    abort_disabled_kernel("mul_mat_f");
}

void ggml_cuda_mul_mat_vec_q(
    ggml_backend_cuda_context &, const ggml_tensor *, const ggml_tensor *, const ggml_tensor *, ggml_tensor *,
    const ggml_cuda_mm_fusion_args_host *) {
    abort_disabled_kernel("mul_mat_vec_q");
}

void ggml_cuda_op_mul_mat_vec_q(
    ggml_backend_cuda_context &, const ggml_tensor *, const ggml_tensor *, ggml_tensor *, const char *, const float *,
    const char *, float *, int64_t, int64_t, int64_t, int64_t, cudaStream_t) {
    abort_disabled_kernel("op_mul_mat_vec_q");
}

void quantize_row_q8_1_cuda(
    const float *, const int32_t *, void *, ggml_type, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t,
    int64_t, cudaStream_t) {
    abort_disabled_kernel("quantize_row_q8_1");
}

void quantize_mmq_q8_1_cuda(
    const float *, const int32_t *, void *, ggml_type, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t,
    int64_t, cudaStream_t) {
    abort_disabled_kernel("quantize_mmq_q8_1");
}

void ggml_cuda_op_acc(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("acc");
}

void ggml_cuda_op_add_id(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("add_id");
}

void ggml_cuda_op_arange(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("arange");
}

void ggml_cuda_argmax(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("argmax");
}

void ggml_cuda_op_argsort(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("argsort");
}

void ggml_cuda_op_clamp(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("clamp");
}

void ggml_cuda_op_conv_transpose_1d(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("conv_transpose_1d");
}

void ggml_cuda_op_conv2d(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("conv2d");
}

void ggml_cuda_op_conv2d_dw(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("conv2d_dw");
}

void ggml_cuda_conv_2d_transpose_p0(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("conv_2d_transpose_p0");
}

void ggml_cuda_count_equal(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("count_equal");
}

void ggml_cuda_cross_entropy_loss(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("cross_entropy_loss");
}

void ggml_cuda_cross_entropy_loss_back(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("cross_entropy_loss_back");
}

void ggml_cuda_op_cumsum(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("cumsum");
}

void ggml_cuda_op_diag(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("diag");
}

void ggml_cuda_op_diag_mask_inf(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("diag_mask_inf");
}

void ggml_cuda_op_fill(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("fill");
}

void ggml_cuda_op_gated_linear_attn(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("gated_linear_attn");
}

void ggml_cuda_opt_step_adamw(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("opt_step_adamw");
}

void ggml_cuda_opt_step_sgd(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("opt_step_sgd");
}

void ggml_cuda_out_prod(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("out_prod");
}

void ggml_cuda_op_pad(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("pad");
}

void ggml_cuda_op_pool2d(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("pool2d");
}

void ggml_cuda_op_roll(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("roll");
}

void ggml_cuda_op_rope(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("rope");
}

void ggml_cuda_op_rope_back(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("rope_back");
}

void ggml_cuda_op_rope_fused(ggml_backend_cuda_context &, ggml_tensor *, ggml_tensor *) {
    abort_disabled_kernel("rope_fused");
}

void ggml_cuda_op_set(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("set");
}

void ggml_cuda_op_set_rows(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("set_rows");
}

void ggml_cuda_op_softcap(ggml_backend_cuda_context &, ggml_tensor *, ggml_tensor *) {
    abort_disabled_kernel("softcap");
}

void ggml_cuda_op_solve_tri(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("solve_tri");
}

void ggml_cuda_op_ssm_conv(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("ssm_conv");
}

void ggml_cuda_op_ssm_scan(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("ssm_scan");
}

void ggml_cuda_op_sum(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("sum");
}

void ggml_cuda_op_sum_rows(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("sum_rows");
}

void ggml_cuda_op_top_k(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("top_k");
}

void ggml_cuda_op_topk_moe(
    ggml_backend_cuda_context &, const ggml_tensor *, ggml_tensor *, ggml_tensor *, const bool, const bool,
    ggml_tensor *) {
    abort_disabled_kernel("topk_moe");
}

void ggml_cuda_op_tri(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("tri");
}

void ggml_cuda_op_timestep_embedding(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("timestep_embedding");
}

void ggml_cuda_op_upscale(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("upscale");
}

void ggml_cuda_op_rwkv_wkv6(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("rwkv_wkv6");
}

void ggml_cuda_op_rwkv_wkv7(ggml_backend_cuda_context &, ggml_tensor *) {
    abort_disabled_kernel("rwkv_wkv7");
}
