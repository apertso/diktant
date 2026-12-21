cmake_minimum_required(VERSION 3.22)
project(diktant LANGUAGES C CXX)
set(CMAKE_CXX_STANDARD 17)
set(DEPS ${CMAKE_CURRENT_SOURCE_DIR}/../deps)
set(BUILD_SHARED_LIBS OFF)
set(GGML_NATIVE OFF CACHE BOOL "")
set(GGML_OPENMP OFF CACHE BOOL "")
set(GGML_LLAMAFILE OFF CACHE BOOL "")
set(GGML_CPU_ARM_ARCH "armv8.2-a+dotprod+fp16+i8mm" CACHE STRING "")
set(LLAMA_OPENSSL OFF CACHE BOOL "")
# The source archive has no .git. Keep llama and ggml from embedding Diktant's HEAD.
set(LLAMA_BUILD_COMMIT b13171)
set(GIT_EXE OFF)
add_subdirectory(${DEPS}/llama.cpp-${LLAMA_BUILD_COMMIT} llama EXCLUDE_FROM_ALL)

# Speech, VAD and segmentation live in the Rust core (core). This library
# only hosts the optional local Polish model.
add_library(diktant SHARED polish.cpp)
target_link_libraries(diktant PRIVATE llama log android)
target_link_options(diktant PRIVATE "-Wl,--exclude-libs,ALL")
