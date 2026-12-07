# Fork: only the VU emitter (gt4_vu_recomp) of tools/vu_recomp, to generate the VU tables before the game build.
cmake_minimum_required(VERSION 3.24)
project(gt4_vu_recomp_only LANGUAGES CXX)
set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(R "${CMAKE_CURRENT_SOURCE_DIR}/../../..")
set(D "${R}/private/references/ps2-web-recomp")
add_executable(gt4_vu_recomp "${R}/tools/vu_recomp/src/vurecomp_main.cpp" "${R}/tools/vu_recomp/src/vurecomp.cpp" "${R}/tools/vu_recomp/src/sha256.cpp")
target_include_directories(gt4_vu_recomp PRIVATE "${R}/tools/vu_recomp/src" "${D}/runtime/include" "${D}/runtime/src")
