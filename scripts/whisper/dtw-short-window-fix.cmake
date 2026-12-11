include_guard(GLOBAL)

# Work around an upstream whisper.cpp 1.8.3 (whisper-rs-sys 0.15.0) crash where
# DTW token timestamping aborts on short decoding windows (seek_delta < 16 or
# seek_end - seek < 16) with:
#   WHISPER_ASSERT(.../whisper.cpp:8772: filter_width < a->ne[2])
# See TODO.md for upstream status, trigger, and removal checklist.
function(listenfolio_patch_whisper_dtw)
    set(whisper_src "${CMAKE_CURRENT_SOURCE_DIR}/src/whisper.cpp")
    if (NOT EXISTS "${whisper_src}")
        message(FATAL_ERROR "Expected whisper.cpp source at ${whisper_src}")
    endif()

    file(READ "${whisper_src}" content)
    string(REPLACE "\r\n" "\n" content "${content}")

    set(patch_marker "// ListenFolio DTW patch")
    string(FIND "${content}" "${patch_marker}" already_patched)
    if (NOT already_patched EQUAL -1)
        return()
    endif()

    set(upstream_fixed_marker "WHISPER_ASSERT(filter_width < a->ne[2] || filter_width == 1);")
    string(FIND "${content}" "${upstream_fixed_marker}" upstream_fixed)
    if (NOT upstream_fixed EQUAL -1)
        message(FATAL_ERROR
            "Upstream whisper.cpp now includes the median_filter short-window fix. "
            "See TODO.md to remove or trim scripts/whisper/dtw-short-window-fix.cmake.")
    endif()

    # 1. Narrow median_filter width on short audio token sequences instead of aborting.
    set(median_old "    int filter_width = ((median_filter_user_data *) userdata)->filter_width;\n    WHISPER_ASSERT(filter_width < a->ne[2]);")
    set(median_new "    int filter_width = ((median_filter_user_data *) userdata)->filter_width;\n    ${patch_marker} (upstream ggml-org/whisper.cpp#4170): narrow filter on short windows.\n    if (filter_width >= a->ne[2]) {\n        filter_width = (a->ne[2] % 2) ? (int) a->ne[2] - 2 : (int) a->ne[2] - 1;\n        if (filter_width < 1) {\n            filter_width = 1;\n        }\n    }\n    WHISPER_ASSERT(filter_width < a->ne[2] || filter_width == 1);")
    string(FIND "${content}" "${median_old}" median_pos)
    if (median_pos EQUAL -1)
        message(FATAL_ERROR
            "Failed to locate whisper.cpp median_filter assertion in ${whisper_src}. "
            "See TODO.md to update or remove scripts/whisper/dtw-short-window-fix.cmake.")
    endif()
    string(REPLACE "${median_old}" "${median_new}" content "${content}")

    # 2. Skip DTW when n_frames < 4 (n_audio_tokens < 2), where ggml_n_dims(a) < 3.
    set(dtw_old "                    const int n_frames = std::min(std::min(WHISPER_CHUNK_SIZE * 100, seek_delta), seek_end - seek);\n                    whisper_exp_compute_token_level_timestamps_dtw(\n                            ctx, state, params, result_all.size() - n_segments, n_segments, seek, n_frames, 7, params.n_threads);")
    set(dtw_new "                    const int n_frames = std::min(std::min(WHISPER_CHUNK_SIZE * 100, seek_delta), seek_end - seek);\n                    if (n_frames >= 4) {\n                        whisper_exp_compute_token_level_timestamps_dtw(\n                                ctx, state, params, result_all.size() - n_segments, n_segments, seek, n_frames, 7, params.n_threads);\n                    }")
    string(FIND "${content}" "${dtw_old}" dtw_pos)
    if (dtw_pos EQUAL -1)
        message(FATAL_ERROR
            "Failed to locate whisper.cpp DTW call site in ${whisper_src}. "
            "See TODO.md to update or remove scripts/whisper/dtw-short-window-fix.cmake.")
    endif()
    string(REPLACE "${dtw_old}" "${dtw_new}" content "${content}")

    file(WRITE "${whisper_src}" "${content}")
    message(STATUS "ListenFolio: patched whisper.cpp DTW short-window handling (${whisper_src})")
endfunction()

listenfolio_patch_whisper_dtw()
