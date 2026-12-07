include_guard(GLOBAL)

# Whisper uses DTW token timestamps, which cannot run with Flash Attention.
set(GGML_CUDA_FA OFF CACHE BOOL "Build CUDA Flash Attention" FORCE)
# ListenFolio ships the verified F16 Whisper model; fall back to cuBLAS for GEMM.
set(GGML_CUDA_FORCE_CUBLAS ON CACHE BOOL "Use cuBLAS instead of MMQ" FORCE)
# Outer release packaging compresses the binary with ZIP; avoid slow fatbin size compression.
set(GGML_CUDA_COMPRESSION_MODE "speed" CACHE STRING "CUDA fatbin compression mode" FORCE)

# Cover Windows desktop NVIDIA GPUs from Maxwell through Blackwell without datacenter/SoC targets (70, 121a).
if (NOT DEFINED CMAKE_CUDA_ARCHITECTURES OR CMAKE_CUDA_ARCHITECTURES STREQUAL "")
    set(CMAKE_CUDA_ARCHITECTURES
        "50-virtual;61-virtual;75-virtual;80-virtual;86-real;89-real;120a-real"
        CACHE STRING "ListenFolio Windows desktop CUDA architectures" FORCE)
endif()

# Allowlist only the ggml-cuda kernels required by whisper.cpp F16 inference.
set(LISTENFOLIO_WHISPER_CUDA_SOURCES
    ggml-cuda.cu
    binbcast.cu
    concat.cu
    convert.cu
    cpy.cu
    getrows.cu
    im2col.cu
    mean.cu
    mmvf.cu
    norm.cu
    pad_reflect_1d.cu
    scale.cu
    softmax.cu
    unary.cu
)

function(listenfolio_ensure_msvc_release_flags)
    # cmake-rs overrides CMAKE_*_FLAGS_RELEASE on auto-detected Visual Studio generators without /O2 or /DNDEBUG.
    if (MSVC)
        foreach(flag_var IN ITEMS CMAKE_C_FLAGS_RELEASE CMAKE_CXX_FLAGS_RELEASE)
            if (NOT "${${flag_var}}" MATCHES "(/|-)O[12x]")
                set(${flag_var} "${${flag_var}} /O2 /Ob2 /DNDEBUG" CACHE STRING "Release compiler flags" FORCE)
            endif()
        endforeach()
    endif()
endfunction()

function(listenfolio_select_cuda_sources)
    get_target_property(all_sources ggml-cuda SOURCES)
    set(selected_sources "")
    set(matched_names "")

    foreach(src IN LISTS all_sources)
        if (src MATCHES "[.]cu$")
            get_filename_component(src_name "${src}" NAME)
            if (src_name IN_LIST LISTENFOLIO_WHISPER_CUDA_SOURCES)
                list(APPEND selected_sources "${src}")
                list(APPEND matched_names "${src_name}")
            endif()
        else()
            list(APPEND selected_sources "${src}")
        endif()
    endforeach()

    foreach(required IN LISTS LISTENFOLIO_WHISPER_CUDA_SOURCES)
        if (NOT required IN_LIST matched_names)
            message(FATAL_ERROR "ListenFolio CUDA allowlist is missing upstream source: ${required}")
        endif()
    endforeach()

    set_property(TARGET ggml-cuda PROPERTY SOURCES "${selected_sources}")
    get_target_property(cuda_source_dir ggml-cuda SOURCE_DIR)
    target_include_directories(ggml-cuda PRIVATE "${cuda_source_dir}")
    target_sources(ggml-cuda PRIVATE "${CMAKE_CURRENT_FUNCTION_LIST_DIR}/disabled-kernels.cu")
    list(LENGTH matched_names cuda_kernel_count)
    message(STATUS "ListenFolio CUDA: ${cuda_kernel_count} Whisper CUDA sources plus dispatcher stubs")
endfunction()

cmake_language(DEFER CALL listenfolio_ensure_msvc_release_flags)
cmake_language(DEFER CALL listenfolio_select_cuda_sources)
