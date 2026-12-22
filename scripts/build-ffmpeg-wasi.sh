#!/bin/sh
# Builds static FFmpeg libraries for WASI. To build the Rust code with these libraries, set:
#
#   WASI_SYSROOT=SYSROOT
#   FFMPEG_DIR=PREFIX
#   BINDGEN_EXTRA_CLANG_ARGS_wasm32_wasip2="--sysroot=SYSROOT -fvisibility=default"
#
# where SYSROOT is the WASI sysroot.
#
# Usage: scripts/build-ffmpeg-wasi.sh [PREFIX]
#
# Environment:
#   WASI_SDK_PATH   wasi-sdk directory. Its clang is used if it exists.
#   WASI_SYSROOT    WASI sysroot. Default: $WASI_SDK_PATH/share/wasi-sysroot.
#   WASI_RT_DIR     directory of libclang_rt.builtins.a for the target, if the
#                   clang that is used does not have it.
#   WASI_TARGET     target triple. Default: wasm32-wasip2.
#   WASM_LD         wasm-ld to link the test programs of configure: a path, or
#                   lld for the wasm-ld on PATH. Default: the wasm-ld of
#                   wasi-sdk, or else the one that comes with Rust.
#   FFMPEG_VERSION  FFmpeg version. Default: 9.1.
#   FFMPEG_SOURCE   FFmpeg source directory. Default: download the version.
#   BUILD_DIR       build directory. Default: target/ffmpeg-wasi-build.
#                   FFmpeg is built in FFMPEG_SOURCE, and old outputs there
#                   are removed.
#   MAKE            make command. Default: make, or mingw32-make on Windows.
#   JOBS            number of make jobs. Default: number of CPUs.

set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
prefix=${1:-$root/target/ffmpeg-wasi}
target=${WASI_TARGET:-wasm32-wasip2}
version=${FFMPEG_VERSION:-9.1}
build_dir=${BUILD_DIR:-$root/target/ffmpeg-wasi-build}

# Prints the absolute path of a directory. The build changes the directory, and
# clang and make for Windows cannot read MSYS paths like /c/dir.
abs_dir() {
    dir=$(cd "$1" && pwd) || return 1
    if command -v cygpath > /dev/null 2>&1; then
        cygpath -m "$dir"
    else
        printf '%s\n' "$dir"
    fi
}

if [ -n "${WASI_SDK_PATH:-}" ]; then
    WASI_SDK_PATH=$(abs_dir "$WASI_SDK_PATH")
fi

if [ -n "${WASI_SYSROOT:-}" ]; then
    sysroot=$WASI_SYSROOT
elif [ -n "${WASI_SDK_PATH:-}" ]; then
    sysroot=$WASI_SDK_PATH/share/wasi-sysroot
else
    echo "set WASI_SYSROOT or WASI_SDK_PATH" >&2
    exit 1
fi
sysroot=$(abs_dir "$sysroot")

if [ -n "${WASI_SDK_PATH:-}" ] && [ -x "$WASI_SDK_PATH/bin/clang" ]; then
    bin=$WASI_SDK_PATH/bin/
else
    bin=
fi

if [ -z "${MAKE:-}" ]; then
    if command -v make > /dev/null 2>&1; then
        MAKE=make
    else
        MAKE=mingw32-make
    fi
fi
jobs=${JOBS:-$(nproc 2> /dev/null || echo 4)}

# configure links test programs. Link them as core modules with wasm-ld.
if [ -n "${WASM_LD:-}" ]; then
    case $WASM_LD in
        */*) wasm_ld=$(abs_dir "$(dirname "$WASM_LD")")/$(basename "$WASM_LD") ;;
        *) wasm_ld=$WASM_LD ;;
    esac
elif [ -n "$bin" ]; then
    wasm_ld=lld
else
    host=$(cd "$root" && rustc -vV | sed -n 's/^host: //p')
    wasm_ld=$(cd "$root" && rustc --print sysroot)/lib/rustlib/$host/bin/gcc-ld/wasm-ld
    case $host in
        *windows*) wasm_ld=$wasm_ld.exe ;;
    esac
    if command -v cygpath > /dev/null 2>&1; then
        wasm_ld=$(cygpath -m "$wasm_ld")
    fi
    if [ ! -f "$wasm_ld" ]; then
        echo "cannot find the wasm-ld of Rust at $wasm_ld: set WASM_LD" >&2
        exit 1
    fi
fi

mkdir -p "$build_dir" "$prefix"
build_dir=$(cd "$build_dir" && pwd)
prefix=$(cd "$prefix" && pwd)

# clang looks for libclang_rt.builtins.a in its resource directory. If it is
# not there, make a resource directory that has it. The headers in it must be
# the ones of the same clang version.
resource_flag=
if [ -n "${WASI_RT_DIR:-}" ]; then
    resource_dir=$build_dir/resource-dir-$("${bin}clang" -dumpversion)
    rt_dir=$resource_dir/lib/$(echo "$target" | sed 's/^wasm32-/wasm32-unknown-/')
    if [ ! -d "$resource_dir/include" ]; then
        mkdir -p "$resource_dir"
        cp -R "$("${bin}clang" -print-resource-dir)/include" "$resource_dir/include"
    fi
    mkdir -p "$rt_dir"
    cp "$WASI_RT_DIR/libclang_rt.builtins.a" "$rt_dir/"
    resource_flag="-resource-dir=$resource_dir"
fi

if [ -z "${FFMPEG_SOURCE:-}" ]; then
    FFMPEG_SOURCE=$build_dir/ffmpeg-$version
    if [ ! -f "$FFMPEG_SOURCE/configure" ]; then
        curl --fail --silent --show-error --location --retry 5 --retry-all-errors --retry-delay 10 \
            --connect-timeout 30 --output "$build_dir/ffmpeg.tar.xz" \
            "https://ffmpeg.org/releases/ffmpeg-$version.tar.xz"
        # rename the directory after tar succeeds, so that an interrupted run
        # does not leave an incomplete source directory
        extract_dir=$build_dir/extract
        rm -rf "$extract_dir" "$FFMPEG_SOURCE"
        mkdir "$extract_dir"
        tar -xJf "$build_dir/ffmpeg.tar.xz" -C "$extract_dir"
        mv "$extract_dir/ffmpeg-$version" "$FFMPEG_SOURCE"
        rmdir "$extract_dir"
        rm "$build_dir/ffmpeg.tar.xz"
    fi
fi
FFMPEG_SOURCE=$(abs_dir "$FFMPEG_SOURCE")
build_dir=$(abs_dir "$build_dir")
prefix=$(abs_dir "$prefix")

flags="--target=$target --sysroot=$sysroot $resource_flag"
# libavutil uses clock(), so we use the process clock emulation of wasi-libc
cflags="$flags -D_WASI_EMULATED_PROCESS_CLOCKS"
ldflags="$flags -fuse-ld=$wasm_ld"

# encoders and muxers for the output formats of the audio decoder
encoders=pcm_s16le,flac,aac
muxers=wav,flac,adts,ipod,mp4

mkdir -p "$build_dir/tmp"
# configure cannot use a Windows TMPDIR with backslashes
export TMPDIR="$build_dir/tmp"

# Build in the source directory. For an out-of-tree build, configure writes the
# source path as an MSYS path on Windows, which mingw32-make cannot read.
cd "$FFMPEG_SOURCE"
if [ -f ffbuild/config.mak ]; then
    "$MAKE" distclean
fi

./configure \
    --prefix="$prefix" \
    --enable-cross-compile \
    --target-os=none \
    --arch=wasm32 \
    --cc="${bin}clang" \
    --cxx="${bin}clang++" \
    --ar="${bin}llvm-ar" \
    --ranlib="${bin}llvm-ranlib" \
    --nm="${bin}llvm-nm" \
    --strip="${bin}llvm-strip" \
    --extra-cflags="$cflags" \
    --extra-ldflags="$ldflags" \
    --enable-static \
    --disable-shared \
    --disable-autodetect \
    --disable-asm \
    --disable-pthreads \
    --disable-w32threads \
    --disable-os2threads \
    --disable-network \
    --disable-programs \
    --disable-doc \
    --disable-debug \
    --disable-everything \
    --disable-avdevice \
    --disable-avfilter \
    --disable-swscale \
    --enable-avcodec \
    --enable-avformat \
    --enable-swresample \
    --enable-protocol=file \
    --enable-encoder="$encoders" \
    --enable-muxer="$muxers"

"$MAKE" -j"$jobs"
# V=1 prints less for each installed file, so that the commands are short
# enough for make on Windows
"$MAKE" install V=1 > /dev/null

# This build has no hardware acceleration. ffmpeg-sys-next binds each
# hwcontext_*.h that it finds, and its Vulkan stub fails on 32-bit targets.
find "$prefix/include/libavutil" -name 'hwcontext_*.h' -delete

# libavutil uses clock(), which needs the process clock emulation of wasi-libc.
# The build script of mltd links this library.
cp "$sysroot/lib/$target/libwasi-emulated-process-clocks.a" "$prefix/lib/"
