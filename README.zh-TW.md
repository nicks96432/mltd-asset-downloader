# MLTD 小工具

[![GitHub Build Status](https://img.shields.io/github/actions/workflow/status/nicks96432/mltd-tools/build.yaml)][build status]
![GitHub Repo stars](https://img.shields.io/github/stars/nicks96432/mltd-tools)
![GitHub top language](https://img.shields.io/github/languages/top/nicks96432/mltd-tools)
[![License](https://img.shields.io/github/license/nicks96432/mltd-tools)](LICENSE)

[build status]: https://github.com/nicks96432/mltd-tools/actions/workflows/build.yaml

[English](README.md) | 繁體中文

用Rust寫的偶像大師 百萬人演唱會！ 劇場時光 (MLTD) 遊戲資源下載和提取器

## 為什麼要做這個專案

因為我不想再[失去我最喜歡的遊戲][MLTD TW server end of service]了！

[MLTD TW server end of service]: https://web.archive.org/web/20211126111856/https://millionlive.idolmaster.jp/theaterdays-ch/


## 用法

```console
$ ./mltd --help
偶像大師 百萬人演唱會！ 劇場時光 (MLTD) 遊戲資源工具

用法: mltd [OPTIONS] <COMMAND>

Commands:
  manifest  列出、下載和比較資源包列表
  asset     下載資源包
  bundle    列出資源包的內容和解包
  decode    解密文字和解碼音訊
  help      顯示這個說明訊息或是以上指令的說明

選項:
  -v, --verbose...  顯示更多輸出訊息
  -q, --quiet...    顯示更少輸出訊息
  -h, --help        顯示說明
  -V, --version     顯示版本
```

例如：

```shell
# 下載最新的 Android 版資源包中檔名包含 014mir 的檔案到 ./assets
mltd asset download android --include '*014mir*'

# 列出資源包裡的物件，以 tab 分隔
mltd bundle list 'assets/*.unity3d'

# 解包到 ./output，並解密文字、解碼音訊
mltd bundle unpack 'assets/*.unity3d'

# 解碼已經解包的檔案
mltd decode 'output/**/*.acb'
```

指令的結果會輸出到 stdout，log 和進度條則輸出到 stderr。

### 與 3.0 的差異

| 3.0 | 4.0 |
| :-- | :-- |
| `mltd download` | `mltd asset download` |
| `mltd unpack` | `mltd bundle unpack` |
| `mltd unpack --no-decrypt` | `mltd bundle unpack --raw` |
| `mltd unpack --backend`、`--asset-ripper-path` | 已移除，一律使用內建的解析器 |
| | 新增 `mltd bundle list`、`mltd decode text` 和 `mltd decode audio` |
| log 輸出到 stdout | log 輸出到 stderr |

## 下載

1. 下載主程式（Linux 需要 glibc 2.39 以上）
    - [Github 最新版本](https://github.com/nicks96432/mltd-tools/releases/latest)
    - [main 自動編譯版](https://nightly.link/nicks96432/mltd-tools/workflows/build.yaml/main)
2. 安裝 FFmpeg 9.x 共享函式庫版
    - [FFmpeg 官網連結](https://www.ffmpeg.org/download.html)
    - 確保 FFmpeg 共享函式庫在你的 `PATH` (Windows) 或 `LD_LIBRARY_PATH` (Linux) 裡面
    - Windows上可以用 `winget` 來安裝 FFmpeg，這樣它就會被自動加進 `PATH` 裡，例如
      `winget install BtbN.FFmpeg.LGPL.Shared.9.0` 。用 `winget search ffmpeg` 可以查看更多選擇
    - Linux 發行版如果沒有 FFmpeg 9.x，可以從 [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds/releases) 下載 `shared` 版
    - Apple 晶片的 MacOS 可以用 `brew install ffmpeg` 安裝
    - 因為 [Homebrew 取消對 Intel Mac 的支援](https://brew.sh/2026/09/13/homebrew-7.0.0/)，所以我們改用
      [MacPorts](https://www.macports.org/install.php)，用 `sudo port install ffmpeg` 安裝

## 編譯

你需要這些工具:

- git
- rust 編譯工具 ([安裝教學](https://www.rust-lang.org/tools/install))
- cmake >= 3.6 (vgmstream 要用到)
- clang (bindgen 要用到) ([安裝教學](https://rust-lang.github.io/rust-bindgen/requirements.html))

    Windows上要記得設定 `LIBCLANG_PATH` 環境變數

- pkg-config (Linux/MacOS)
- 在你的 `PATH` (Windows) 或 `LD_LIBRARY_PATH` (Linux/MacOS) 中有 FFmpeg 9.x 共享函式庫版

    Windows上要額外設定 `FFMPEG_DIR` 環境變數為FFmpeg安裝資料夾

編譯：

```shell
git clone --recurse-submodules https://github.com/nicks96432/mltd-tools.git
cd mltd-tools
cargo build --release
```

執行檔會出現在 `target/release` 資料夾裡。

### WebAssembly component

Release 也包含 `mltd-wasm-<version>.wasm`，這是可以直接在記憶體中讀取資源包列表、資源包、文字和音訊的
WebAssembly component，介面定義在 [mltd.wit](crates/mltd-wasm/wit/mltd.wit)。

與 3.0 的差異：

- package 從 `mltd:mltd@0.1.0` 改為 `mltd:tools@4.0.0`，world 改為 `tools`
- 錯誤從字串改為含 `kind` 和 `message` 的 record，請只用 `kind` 判斷錯誤類別
- `audio` 改用 `decoder` resource，可以同時開啟 `.acb` 和它的 `.awb`
- `unity` 可以還原拼圖和拼接四格漫畫

編譯前請安裝 `wasm32-wasip2` target 和 [WASI SDK](https://github.com/WebAssembly/wasi-sdk) 34，並把
`WASI_SDK_PATH` 環境變數設為 SDK 的資料夾。編譯時不需要 FFmpeg。

```shell
rustup target add wasm32-wasip2
cargo build -p mltd-wasm --release --target wasm32-wasip2
```

## 授權條款

本軟體遵守 [MIT](LICENSE) 授權條款。

本軟體在 [LGPLv2.1](https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html) 授權條款下使用
[FFmpeg](https://ffmpeg.org) 的程式，它的原始碼可以在[這裡](https://github.com/FFmpeg/FFmpeg)
下載。

本軟體包含 [vgmstream](https://github.com/vgmstream/vgmstream)，請見它的
[授權條款](https://github.com/vgmstream/vgmstream/blob/master/COPYING)。

本程式為個人專案，與萬代南夢宮娛樂無關，亦未受其贊助或認可。本程式的任何輸出內容之著作權均屬其作者所有。
使用或散布本程式的輸出內容，須遵循使用者所在地的相關法律規範。

使用本程式即表示您同意自行承擔因使用本程式而可能產生的任何法律責任。
