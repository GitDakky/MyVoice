#!/bin/bash
# Executed inside the Linux builder, with only /out and /work writable by the build.
set -euo pipefail
mkdir -p /work/whisper
tar -xzf /src/build/whisper.cpp.tar.gz -C /work/whisper
common=(-DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DGGML_NATIVE=OFF -DGGML_METAL=OFF -DGGML_OPENMP=OFF -DGGML_BLAS=OFF -DGGML_AVX=OFF -DGGML_AVX2=OFF -DGGML_FMA=OFF -DGGML_F16C=OFF -DWHISPER_BUILD_TESTS=OFF -DWHISPER_BUILD_SERVER=OFF -DCMAKE_SYSTEM_PROCESSOR=x86_64)
for system in linux windows; do
    build=/work/cpu-$system
    if [[ $system == linux ]]; then
        opts=(-DCMAKE_SYSTEM_NAME=Linux -DCMAKE_C_COMPILER=x86_64-linux-gnu-gcc -DCMAKE_CXX_COMPILER=x86_64-linux-gnu-g++)
        suffix=''
    else
        # This MinGW release lacks THREAD_POWER_THROTTLING_STATE; omit the optional power hint.
        opts=(-DCMAKE_SYSTEM_NAME=Windows -DCMAKE_C_FLAGS=-D_WIN32_WINNT=0x0601 -DCMAKE_CXX_FLAGS=-D_WIN32_WINNT=0x0601 -DCMAKE_C_COMPILER=x86_64-w64-mingw32-gcc-posix -DCMAKE_CXX_COMPILER=x86_64-w64-mingw32-g++-posix -DCMAKE_RC_COMPILER=x86_64-w64-mingw32-windres '-DCMAKE_EXE_LINKER_FLAGS=-static -static-libgcc -static-libstdc++')
        suffix=.exe
    fi
    cmake -S /work/whisper -B "$build" "${common[@]}" "${opts[@]}"
    cmake --build "$build" --target whisper-cli -j 4
    mkdir -p /out/"$system"
    cp "$build/bin/whisper-cli$suffix" /out/"$system"/
done
