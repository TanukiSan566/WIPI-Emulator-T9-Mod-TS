cmake_minimum_required(VERSION 3.22)
project(wipi_mt LANGUAGES C CXX)

# 推理速度对优化级别极其敏感：即使 Gradle 打 debug 包，这个库也始终按 Release 编译
set(CMAKE_BUILD_TYPE Release CACHE STRING "" FORCE)

# llama.cpp 由 CI 克隆到本目录的 llama.cpp/（固定版本，见 .github/workflows/build-apk.yml）。
# 没有这个目录时不编译本地模型库，App 其余功能不受影响（Kotlin 侧会提示“本地模型不可用”）。
set(LLAMA_DIR ${CMAKE_CURRENT_SOURCE_DIR}/llama.cpp)
if(NOT EXISTS ${LLAMA_DIR}/CMakeLists.txt)
  message(WARNING "llama.cpp not found, skipping local translation library")
  return()
endif()

set(BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_COMMON OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_TOOLS OFF CACHE BOOL "" FORCE)
set(LLAMA_OPENSSL OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_SERVER OFF CACHE BOOL "" FORCE)
set(LLAMA_CURL OFF CACHE BOOL "" FORCE)
set(GGML_OPENMP OFF CACHE BOOL "" FORCE)
set(GGML_LLAMAFILE OFF CACHE BOOL "" FORCE)
# 不用 -march=native（交叉编译无意义）；运行时由 ggml 按 CPU 能力选择 NEON/dotprod 等内核
set(GGML_NATIVE OFF CACHE BOOL "" FORCE)
set(GGML_CPU_ARM_ARCH "armv8.2-a+dotprod" CACHE STRING "" FORCE)

add_subdirectory(${LLAMA_DIR} llama_build EXCLUDE_FROM_ALL)

add_library(wipi_mt SHARED mt_core.cpp mt_jni.cpp)
target_include_directories(wipi_mt PRIVATE ${LLAMA_DIR}/include ${LLAMA_DIR}/ggml/include)
target_link_libraries(wipi_mt PRIVATE llama ggml log)
target_compile_options(wipi_mt PRIVATE -O2 -fvisibility=hidden)
# Android 15+ 要求 16KB 页对齐（与 Rust 库的设置一致）
target_link_options(wipi_mt PRIVATE -Wl,--gc-sections -Wl,-z,max-page-size=16384)
