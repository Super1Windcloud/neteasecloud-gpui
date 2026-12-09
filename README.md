# NetEase-Music-GPUI

An independent NetEase Cloud Music desktop client written in Rust. This learning project explores native UI, shared application state, and streaming audio with GPUI Kit and GPUI Fast.

Development and runtime testing focus on macOS. The release workflow also builds packages for Windows and Linux, where runtime testing is still limited.

![NetEase-Music-GPUI home screen in dark mode](docs/images/screenshot-dark.png)

## Features

- **Sign in and browse your library.** Scan a QR code with the NetEase Cloud Music mobile app, or sign in with a phone number and an SMS code or password. Browse your playlists and liked songs.
- **Discover music.** Browse Daily Recommendations, recommended playlists, and Personal Radar. Heartbeat Mode mixes your liked songs with similar tracks.
- **Control playback.** View the queue, play a song next, and choose repeat, shuffle, and audio quality settings. The app saves the queue, playback position, and preferences between launches.
- **Follow lyrics and comments.** Open Now Playing for a rotating record and synchronized lyrics. Click a lyric line to seek, or scroll down to browse song comments.
- **Manage playlists.** Create playlists, add songs to them, and search or sort tracks within a playlist.
- **Choose an appearance.** The app follows the system theme by default. The appearance button in the header lets you switch to a fixed light or dark theme.

## Run from source

Use a recent stable Rust toolchain. On macOS, install the Xcode Command Line Tools. Windows builds require the Visual Studio C++ Build Tools and Windows SDK. For Linux build dependencies, see the [release workflow](.github/workflows/release.yml).

Run this command from the repository root.

```bash
cargo run --locked
```

Cargo fetches the registry dependencies and the pinned `ncm-api-rs` Git revision. Keep the locally stored `session.cookie` private.

The default Cargo `dev` profile keeps incremental compilation and debug assertions enabled and sets `debug = 0` to speed up compilation.

## Use the official NetEase Cloud Music CLI

Install [NetEase Cloud Music CLI](https://developer.music.163.com/st/developer/document?docId=2327e302009c437eb02af48f63d6e514), then run `ncm-cli configure` to enter your AppID and PrivateKey and choose a player. In GPUI, open **Settings → Music API**, check the CLI login, scan the QR code if prompted, and enable official mode. Set an absolute CLI path if the app cannot find the command. On Windows, select the package's `dist/index.js` if npm uses a custom installation directory.

Official mode uses `ncm-cli` for song and playlist search, daily recommendations, your playlists, and playback controls. Audio plays in the player configured in the CLI. Use **Settings** to return to the GPUI library and local player.

## Build a distributable package

Install Python 3.9 or later and run the packaging script on the target platform.

```bash
python3 scripts/package.py
```

On Windows, use `py -3 scripts/package.py`. The script builds a release binary and copies the resources needed at runtime to `target/bundle/`. It produces a macOS `.app`, a Windows ZIP, or a Linux `.tar.gz`. Keep the bundle or extracted package together when distributing it. Linux packages require compatible system libraries, a graphical session, and a Vulkan driver. [Packaging guide (Chinese)](scripts/README.md)

## Architecture

| Layer | Responsibility |
| --- | --- |
| `src/ui/` | Views and interaction state, using GPUI Kit 0.9.1 with the GPUI Fast 0.1.15 backend |
| `src/state/` | Shared GPUI entities that refresh page data in the background and keep existing results visible during refreshes |
| `src/api/` and `src/models/` | NetEase Cloud Music requests through `ncm-api-rs`, plus typed response parsing |
| `src/playback/` | Queue management, HTTP Range streaming and caching, Symphonia decoding, and CPAL audio output |

Music requests and audio downloads use Tokio and Reqwest. GPUI image requests use a separate `gpui-pre-reqwest-client` adapter and connection pool. [Architecture notes (Chinese)](docs/architecture.md) · [GPUI Kit 0.9.1](https://docs.rs/gpui-kit/0.9.1/gpui_kit/) · [GPUI Fast](https://github.com/longbridge/gpui-fast)

## Development checks

```bash
cargo fmt --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The standard test suite runs headlessly with local fixtures. Tests against the live API are opt-in. The library smoke test uses `COOKIE` when set and otherwise loads the saved session.

```bash
cargo test --locked cookie_can_load_real_library -- --ignored
```

Development logs show request outcomes and timings. Set `RUST_LOG=warn,netease_music_gpui=debug` before launching to select the log level explicitly.

## Current limitations

- Audio quality and playback availability depend on the account and track. The service may return a lower quality, a preview, or a playback error.
- The disk cache holds up to 2 GiB, with a 512 MiB limit per track. Servers that ignore HTTP Range requests use sequential downloads, so seeking into an undownloaded segment may require waiting.
- MP3 uses coarse seeking, so seeking in variable-bitrate files can be approximate.
- Queue reordering and removal, downloads, sharing, and the playlist Collectors tab are still pending.
