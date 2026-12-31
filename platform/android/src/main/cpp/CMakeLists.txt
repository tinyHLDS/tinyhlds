cmake_minimum_required(VERSION 3.18)
project(tinyhlds_jni C)

# platform/android/src/main/cpp -> the repository root, for include/tinyhlds.h.
get_filename_component(REPO_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../../../../.." ABSOLUTE)
set(FFI_SO "${CMAKE_CURRENT_SOURCE_DIR}/../jniLibs/${ANDROID_ABI}/libtinyhlds_ffi.so")
if(NOT EXISTS "${FFI_SO}")
  message(FATAL_ERROR "${FFI_SO} is missing: run platform/android/build_rust.sh first")
endif()

add_library(tinyhlds_ffi SHARED IMPORTED)
set_target_properties(tinyhlds_ffi PROPERTIES IMPORTED_LOCATION "${FFI_SO}")

add_library(tinyhlds_jni SHARED tinyhlds_jni.c)
target_include_directories(tinyhlds_jni PRIVATE "${REPO_ROOT}/include")
target_compile_options(tinyhlds_jni PRIVATE -std=c11 -Wall -Wextra -Werror)
target_link_options(tinyhlds_jni PRIVATE "-Wl,-z,max-page-size=16384")
target_link_libraries(tinyhlds_jni PRIVATE tinyhlds_ffi)
