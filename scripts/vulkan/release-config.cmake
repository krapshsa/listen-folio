include_guard(GLOBAL)

include("${CMAKE_CURRENT_LIST_DIR}/../whisper/dtw-short-window-fix.cmake")

# Limit multi-config Visual Studio generators to Release so whisper-rs-sys does not
# emit unused Debug/MinSizeRel/RelWithDebInfo directories that bloat rustc search paths.
set(CMAKE_CONFIGURATION_TYPES "Release" CACHE STRING "Supported build configurations" FORCE)

# Omit C/C++ PDB debug info in release objects so the worker stays compact and avoids mspdbsrv.
set(CMAKE_POLICY_DEFAULT_CMP0141 NEW CACHE STRING "" FORCE)
set(CMAKE_MSVC_DEBUG_INFORMATION_FORMAT "" CACHE STRING "" FORCE)

# Keep vulkan-shaders-gen under a short ExternalProject prefix so Windows builds
# stay below MAX_PATH even in nested workspace paths.
include(ExternalProject)
function(ExternalProject_Add name)
    if (name STREQUAL "vulkan-shaders-gen")
        _ExternalProject_Add(${name} PREFIX "${CMAKE_BINARY_DIR}/ep" ${ARGN}
            CMAKE_CACHE_ARGS
                -DCMAKE_POLICY_DEFAULT_CMP0141:STRING=NEW
                -DCMAKE_MSVC_DEBUG_INFORMATION_FORMAT:STRING=
        )
    else()
        _ExternalProject_Add(${name} ${ARGN})
    endif()
endfunction()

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

cmake_language(DEFER CALL listenfolio_ensure_msvc_release_flags)
