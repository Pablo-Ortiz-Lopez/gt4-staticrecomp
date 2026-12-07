@echo off
rem Fork: configure the GT4 v2.00 game (scripts/coregs2_bench/game/configure.cmd v200 with this checkout as the assets
rem root, the rebuilt EE library, the pinned memcard capsule; more -D options in GT4_FORK_EXTRA).
rem usage: configure-v200.cmd <build dir> <ee library> <sha256> <port main sha256>
setlocal
for %%I in ("%~dp0..\..") do set "A=%%~fI"
set "A=%A:\=/%"
cmake -S "%A%" -B "%~1" -G Ninja -DCMAKE_BUILD_TYPE=Release ^
 -DCMAKE_C_COMPILER="C:/Program Files/LLVM/bin/clang-cl.exe" -DCMAKE_CXX_COMPILER="C:/Program Files/LLVM/bin/clang-cl.exe" ^
 "-DCMAKE_CXX_FLAGS_RELEASE=/O2 /Ob2 /DNDEBUG" "-DCMAKE_C_FLAGS_RELEASE=/O2 /Ob2 /DNDEBUG" ^
 "-DCMAKE_EXE_LINKER_FLAGS_RELEASE=/INCREMENTAL:NO /OPT:REF /OPT:ICF" ^
 -DGT4_ASSETS_ROOT=%A% -DGT4_EE_PROFILE=aspect -DGT4_TARGET=v200 ^
 -DGT4_EE_LIBRARY=%~2 -DGT4_EE_LIBRARY_SHA256=%~3 -DGT4_FORK_PORT_MAIN_SHA256=%~4 ^
 -DGT4_HW_GS=ON -DGT4_HW_VULKAN_SDK=C:/VulkanSDK/1.4.341.1 -DGT4_HW_GLSLANG=C:/VulkanSDK/1.4.341.1/Bin/glslangValidator.exe ^
 -DGT4_IPU_RUNTIME_SOURCE=%A%/private/slice365-ipu-fast-runtime ^
 -DGT4_LICENSE_GUARD_SOURCE=%A%/private/slice277-license-guard-runtime ^
 -DGT4_MEMCARD_RUNTIME_SOURCE=%A%/private/slice200-memcard-runtime ^
 -DGT4_PERF_RUNTIME_SOURCE=%A%/private/slice262-frame-cost-runtime ^
 -DGT4_SPU2_RUNTIME_SOURCE=%A%/private/slice396-spu2-runtime ^
 -DGT4_PORT_DIR=%A%/private/slice200-port ^
 -DGT4_PYTHON=%A%/private/tooling-venv/Scripts/python.exe ^
 -DGT4_RELEASE_DISTRIBUTION=ON ^
 -DGT4_SDL3_ROOT=%A%/private/tooling/sdl3-3.4.18 ^
 -DGT4_SHADER_DIR=%A%/private/slice153-pacing-shaders ^
 -DGT4_VU0_GENERATED_DIR=%A%/private/slice394-v200-vu0-gen ^
 -DGT4_VU0_IMAGE_FILE=%A%/private/slice160-vu0-image/vu0_image.bin ^
 -DGT4_VU1_GENERATED_DIR=%A%/private/slice397-vu1-gen ^
 %GT4_FORK_EXTRA%
exit /b %errorlevel%
