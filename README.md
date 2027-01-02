# MLTD Tools

[![GitHub Build Status](https://img.shields.io/github/actions/workflow/status/nicks96432/mltd-tools/build.yaml)][build status]
![GitHub Repo stars](https://img.shields.io/github/stars/nicks96432/mltd-tools)
![GitHub top language](https://img.shields.io/github/languages/top/nicks96432/mltd-tools)
[![License](https://img.shields.io/github/license/nicks96432/mltd-tools)](LICENSE)


[build status]: https://github.com/nicks96432/mltd-tools/actions/workflows/build.yaml

English | [繁體中文](README.zh-TW.md)

Tools to download, unpack and decode the game assets of THE iDOLM@STER® MILLION LIVE! THEATER DAYS (MLTD), written in Rust.

## Why

Because I don't want to [lose my favorite game][MLTD TW server end of service] again!

[MLTD TW server end of service]: https://web.archive.org/web/20211126111856/https://millionlive.idolmaster.jp/theaterdays-ch/

## Usage

```console
$ ./mltd --help
A CLI made for assets in THE iDOLM@STER® MILLION LIVE! THEATER DAYS (MLTD)

Usage: mltd [OPTIONS] <COMMAND>

Commands:
  manifest  List, download and compare asset manifests
  asset     Download assets
  bundle    List and unpack Unity asset bundles
  decode    Decrypt text files and decode audio files
  help      Print this message or the help of the given subcommand(s)

Options:
  -v, --verbose...  Increase logging verbosity
  -q, --quiet...    Decrease logging verbosity
  -h, --help        Print help
  -V, --version     Print version
```

For example:

```shell
# download the latest Android assets that have `014mir` in their names to ./assets
mltd asset download android --include '*014mir*'

# list the objects in the bundles, as tab-separated values
mltd bundle list 'assets/*.unity3d'

# unpack the bundles to ./output, then decrypt the texts and decode the audio
mltd bundle unpack 'assets/*.unity3d'

# decode files that are already unpacked
mltd decode 'output/**/*.acb'
```

The results of a command go to the standard output. Logs and progress bars go to the standard error.

### Changes from 3.0

| 3.0 | 4.0 |
| :-- | :-- |
| `mltd download` | `mltd asset download` |
| `mltd unpack` | `mltd bundle unpack` |
| `mltd unpack --no-decrypt` | `mltd bundle unpack --raw` |
| `mltd unpack --backend`, `--asset-ripper-path` | removed, only the built-in parser is left |
| | `mltd bundle list`, `mltd decode text` and `mltd decode audio` are new |
| logs on the standard output | logs on the standard error |

## Get Started

1. Download executable (glibc 2.39 or later is required on Linux)
    - [Github latest release](https://github.com/nicks96432/mltd-tools/releases/latest)
    - [main branch CI build](https://nightly.link/nicks96432/mltd-tools/workflows/build.yaml/main)
2. Install FFmpeg 9.x shared library
    - [FFmpeg official link](https://www.ffmpeg.org/download.html)
    - Make sure FFmpeg shared library is in your `PATH` (Windows) or `LD_LIBRARY_PATH` (Linux)
    - On Windows, you can use `winget` to install FFmpeg so that it will be added
      to your `PATH` automatically. For example,
      `winget install BtbN.FFmpeg.LGPL.Shared.9.0`. See `winget search ffmpeg`
      for more options.
    - On Linux, if your distribution does not have FFmpeg 9.x, you can download a `shared`
      build from [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds/releases).
    - On MacOS with Apple silicon, use `brew install ffmpeg`.
    - Homebrew just [dropped support for Intel Macs](https://brew.sh/2026/09/13/homebrew-7.0.0/), so we use 
      [MacPorts](https://www.macports.org/install.php) instead. Use `sudo port install ffmpeg`.
      The executable cannot use FFmpeg from Homebrew.

## Build From Source

The following tools are required:

- git
- Latest stable rust toolchain ([installation guide](https://www.rust-lang.org/tools/install))
- cmake >= 3.6 (for vgmstream)
- clang (for bindgen) ([installation guide](https://rust-lang.github.io/rust-bindgen/requirements.html))

    Remember to set `LIBCLANG_PATH` environment variable on Windows.

- pkg-config (Linux/MacOS)
- FFmpeg 9.x shared library in your `PATH` (Windows) or `LD_LIBRARY_PATH` (Linux/MacOS)

    On Windows, `FFMPEG_DIR` should set to the folder where FFmpeg is installed.


To compile:

```shell
git clone --recurse-submodules https://github.com/nicks96432/mltd-tools.git
cd mltd-tools
cargo build --release
```

The executable will be in the `target/release` directory.

### WebAssembly component

Releases also include `mltd-wasm-<version>.wasm`, a WebAssembly component that reads manifests, bundles,
texts and audio in memory. Its interface is in [mltd.wit](crates/mltd-wasm/wit/mltd.wit).

These are the changes from 3.0:

- The package is `mltd:tools@4.0.0` instead of `mltd:mltd@0.1.0`, and the world is `tools`.
- An error is a record with a `kind` and a `message` instead of a string. Use only `kind` to make decisions.
- `audio` has a `decoder` resource, which opens an `.acb` file together with its `.awb` files.
- `unity` can solve puzzles and join the strips of comics.

To compile it, install the `wasm32-wasip2` target and [WASI SDK](https://github.com/WebAssembly/wasi-sdk) 34, and
set the `WASI_SDK_PATH` environment variable to the directory of the SDK. FFmpeg is not necessary.

```shell
rustup target add wasm32-wasip2
cargo build -p mltd-wasm --release --target wasm32-wasip2
```

## License

Licensed under [MIT](LICENSE).

This software uses code of [FFmpeg](https://ffmpeg.org) licensed under the
[LGPLv2.1](https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html) and its
source can be downloaded at its [repository](https://github.com/FFmpeg/FFmpeg).

This software includes [vgmstream](https://github.com/vgmstream/vgmstream). See
its [license](https://github.com/vgmstream/vgmstream/blob/master/COPYING).

This program is an independent project and is not affiliated with, sponsored by,
or endorsed by Bandai Namco Entertainment. The copyright of any output generated
by this program belongs to its author. Use or distribution of the program's
output must comply with the laws and regulations of the user's jurisdiction.

BY USING THIS PROGRAM, YOU AGREE TO ASSUME ANY LEGAL RESPONSIBILITY ARISING FROM
ITS USE.
