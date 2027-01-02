# MLTD Tools

[![GitHub Build Status](https://img.shields.io/github/actions/workflow/status/nicks96432/mltd-asset-downloader/build.yaml)][build status]
![GitHub Repo stars](https://img.shields.io/github/stars/nicks96432/mltd-asset-downloader)
![GitHub top language](https://img.shields.io/github/languages/top/nicks96432/mltd-asset-downloader)
[![License](https://img.shields.io/github/license/nicks96432/mltd-asset-downloader)](LICENSE)


[build status]: https://github.com/nicks96432/mltd-asset-downloader/actions/workflows/build.yaml

English | [繁體中文](README.zh-TW.md)

A game asset downloader and extractor for THE iDOLM@STER® MILLION LIVE! THEATER DAYS (MLTD) written in Rust.

## Why

Because I don't want to [lose my favorite game][MLTD TW server end of service] again!

[MLTD TW server end of service]: https://web.archive.org/web/20211126111856/https://millionlive.idolmaster.jp/theaterdays-ch/

## Usage

```console
$ ./mltd --help
A CLI made for assets in THE iDOLM@STER® MILLION LIVE! THEATER DAYS (MLTD)

Usage: mltd [OPTIONS] <COMMAND>

Commands:
  decode    Decrypt text and audio assets
  download  Download assets from MLTD asset server
  unpack    Unpack files from MLTD asset bundles
  manifest  Download manifest from MLTD asset server
  help      Print this message or the help of the given subcommand(s)

Options:
  -v, --verbose...  Increase logging verbosity
  -q, --quiet...    Decrease logging verbosity
  -h, --help        Print help
  -V, --version     Print version
```

## Get Started

1. Download executable (glibc 2.39 or later is required on Linux)
    - [Github latest release](https://github.com/nicks96432/mltd-asset-downloader/releases/latest)
    - [main branch CI build](https://nightly.link/nicks96432/mltd-asset-downloader/workflows/build.yaml/main)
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
3. Download [AssetRipper](https://github.com/AssetRipper/AssetRipper) to extract
   assets in case it cannot extract files successfully (deprecated — will be removed in v4.0)
    - decompress the zip file and rename the folder to `./AssetRipper`.
    - you can also specify the path via the `--asset-ripper-path` option.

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
git clone --recurse-submodules https://github.com/nicks96432/mltd-asset-downloader.git
cd mltd-asset-downloader
cargo build --release
```

The executable will be in the `target/release` directory.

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
