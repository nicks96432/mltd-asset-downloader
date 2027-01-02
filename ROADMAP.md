# Roadmap

With the (extremely) tremendous leap in AI recently, nothing seems to be impossible anymore. Therefore, as a producer, I decided to go even further and keep everything in our memories forever.

## Vision

This project started with a simple goal: preserving *THE iDOLM@STER® MILLION LIVE! THEATER DAYS* (MLTD) so the game is never truly lost.

To achieve that, the project is evolving from an asset downloader and unpacker into a modular toolkit including:

1. **Asset extraction** — structured data, 3D scenes, characters, animations, and game-specific formats exported into open standards.
1. **Protocol & data preservation** — support for the game's server protocol and tools to archive personal account progress.
1. **Self-hosted server** — an offline/private game and asset server capable of running the game independently.
1. **Standalone client ecosystem** — an open, cross-platform client built on top of the exported standard formats.

## Current Status

These features are already implemented in the existing Rust workspace:

- **Manifest & downloads**: fetch version metadata via `api.matsurihi.me`, parse and diff MessagePack manifests, download bundles from the asset CDN.
- **Pure-Rust Unity unpacking via `rabex`**: extract `TextAsset`, `Texture2D`, and `Sprite` (including puzzle reconstruction and 4-koma strip assembly).
- **Media decoding**: AES-192-CBC text decryption and ADX2 (`.acb`/`.awb`) audio decoding via `vgmstream` and FFmpeg.
- **WebAssembly component**: exposes text decryption, manifest parsing/diffing, Unity unpacking with puzzle and 4-koma composition, and audio decoding (including separate `.awb` files) for browser and cross-language use.

## Repository & Architecture Strategy

- **Core workspace (`mltd-tools`)**: Pure-Rust libraries and binaries that share core types and have no game-engine dependency:
  - Asset downloading, manifest handling, and archival (`mltd-assets`)
  - UnityFS parsing and standard-format export (`mltd-unity`)
  - Text, audio, and video decoding (`mltd-decode`)
  - Shared file-name, path, and temporary-file helpers (`mltd-util`)
  - Server communication protocol and generated schemas (`mltd-protocol`)
  - CLI binary (`mltd`) and WebAssembly component (`mltd-wasm`)
- **Server (`mltd-server`)**: Standalone repository for the self-hosted game and asset server, depending on `mltd-protocol`, `mltd-assets`, and `mltd-unity` from `mltd-tools`.
- **Client (`mltd-client`)**: Standalone viewer/player/client with its own repo, communicating via standard exported formats, `mltd-wasm`, and the server protocol.

---

## Phase 0: Workspace Restructuring & Automation

Lay the groundwork so the library, server, and future code can share types together.

- [x] Release v3.0 (with the `AssetRipper` backend deprecated) before beginning v4 development; remove `AssetRipper` in v4.0.
- [ ] Rename the repository from `mltd-asset-downloader` to `mltd-tools` and update docs, badges, and release/versioning conventions.
- [x] Split core functionality into focused workspace crates (`mltd-assets`, `mltd-unity`, `mltd-decode`, `mltd-util`, `mltd-wasm`), with `mltd` as the CLI / facade crate. `mltd-protocol` comes with Phase 2.
- [x] Prototype Phase 1.1 to validate API design: `mltd-unity` reads `MonoBehaviour` objects with the type trees in the bundles, and a `TypeTreeProvider` can supply the missing ones.
- [ ] *(Deferred to Phase 2)* Build a schema/codegen pipeline (preferably from Il2CppDumper output) from client metadata dumps to generate:
  - MonoBehaviour TypeTree definitions (needed only for stripped files such as `data.unity3d` in the APK; bundles from the asset CDN contain their type trees).
  - Typed Rust request/response models for the game's JSON-RPC 2.0 API.

## Phase 1: Expanded Asset & Unity Object Export (Near-Term Focus)

Prioritize open, engine-agnostic output formats (glTF 2.0 / GLB for 3D and JSON for structured data) so every exported asset is immediately usable in Blender, web viewers, and a future standalone client.

### 1.1 Structured Unity Data
- [ ] `MonoBehaviour` and `ScriptableObject` deserialization and JSON export (using generated TypeTrees when bundles strip type trees).

### 1.2 Remaining Core Media
- [ ] Standalone `Sprite` slicing and export (beyond puzzle reconstruction).
- [ ] `AudioClip` and `Font` extraction.
- [ ] CRI USM video decoding (OPs, MVs, in-game videos).

### 1.3 Static 3D Assets & Scenes
- [ ] `Transform`, `GameObject`, `Mesh`, and `Material` extraction.
- [ ] Export static meshes, props, and `Scene`/`Prefab` hierarchies to glTF 2.0 / GLB.
- [ ] Preserve Unity shader and toon-rendering parameters (via glTF `extras` or sidecar material JSON) so downstream tools and clients can reproduce the game's art style.

### 1.4 3D Characters & Animations
- [ ] Manifest-backed cross-bundle dependency resolver (`m_Externals`) to link split head, body, costume, texture, skeleton, and stage bundles automatically.
- [ ] `SkinnedMeshRenderer`, `Avatar`, skeleton hierarchy, and facial blend shapes (morph targets).
- [ ] Character assembly (head + body + costume + materials) exported to glTF 2.0 / GLB.
- [ ] `AnimationClip` and MLTD-specific motion formats (`CharaImasMotion`, `CameraImasMotion`) exported as glTF animations.
- [ ] *(Optional)* VRM 1.0 export built on top of the glTF character pipeline.

### 1.5 Game-Specific Formats & Master Data
- [ ] Commu script parser (dialogue, voice mapping, timing, expressions, camera cues -> JSON / readable transcripts / subtitles).
- [ ] Live chart and song metadata parser (notes, lyrics, multi-track / part-split audio mixing).
- [ ] Compile unpacked static tables into a queryable SQLite/JSON database (cards, idols, costumes, songs, events) for both the server and community tools.

### 1.6 WebAssembly Parity
- [ ] Expose new extractors (including structured JSON and glTF/GLB model export) through `mltd-wasm` for zero-install browser tooling.

## Phase 2: Server Protocol & Data Preservation Tools

Build protocol library shared by both client tooling and the self-hosted server.

- [ ] Implement the `mltd-protocol` crate (JSON-RPC 2.0, transport encryption/decryption, gzip compression, request headers).
- [ ] Build a direct official API client for version and manifest lookup.
- [ ] Account Archiver: export a player's own account state (cards, awakenings, costumes, affection, titles, profile, live records, unlocked stories, mail/blog, theater setup) into a portable save format.

## Phase 3: Self-Hosted Game Server (Separate Repository)

Develop incrementally by playable milestones.

### 3.1 Local Asset Server & Archive
- [ ] Built-in asset server replacing the official CDN.
- [ ] Cache-through proxy mode (serve locally when present; fetch and cache on miss).
- [ ] Content-addressed, SHA-1 deduplicated storage for preserving multiple historical manifest versions efficiently.

### 3.2 Milestone A — Boot & Login
- [ ] Implement boot, version check, registration/login, asset version delivery, and initial user profile endpoints.
- [ ] Zero-config `SQLite` backend by default, with optional `PostgreSQL` support.

### 3.3 Milestone B — Core Offline Gameplay
- [ ] Theater interactions, idol/card/unit/costume management.
- [ ] Story playback (main, event, idol, card commus) and mobile content (mail/blog).
- [ ] Live start, finish, and result.

### 3.4 Milestone C — Preservation & Administration
- [ ] Import archived player saves from Phase 2's Account Archiver.
- [ ] On-demand event replay, gacha simulation, and item/shop systems.
- [ ] Local web admin panel for managing unlocks, stamina, events, and server state.

## Phase 4: Client Ecosystem (Separate Repository)

1. **Asset & 3D Viewer** — browse cards, play audio, and inspect glTF characters/stages (Web via `mltd-wasm` or desktop).
1. **Commu & MV Player** — play back stories and 3D performances using parsed scripts, motions, and camera tracks.
1. **Live Simulator** — rhythm gameplay with configurable note charts, audio mixing, and scoring.

---

## Non-Goals

These are some good-to-have features that are not part of the core roadmap, but may be implemented later if time and resources allow:

- **Full Standalone Client** — rhythm gameplay, theater interactions, and UI backed by the self-hosted server, free from reliance on legacy mobile OS/APK versions.
- **Cross-Game Support** — while the tools are designed to be modular and reusable, the roadmap focuses on MLTD first. Other iDOLM@STER games may be supported later if the community expresses interest.
