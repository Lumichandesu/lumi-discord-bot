# Lumi Discord Bot: a self-hosted Discord music bot in Rust

Lumi is a self-hosted Discord music bot written in Rust with serenity and songbird. It plays audio in voice channels from YouTube and SoundCloud links or plain search text, using yt-dlp to find the audio stream. Spotify, Apple Music and TIDAL links are read only for the track title and artist; the audio then comes from a YouTube search for that text. It runs as a single binary with no Lavalink server. Live streams and other HLS sources are decoded by FFmpeg; everything else plays without it.


## Features

- 18 commands, each available both as a `\` prefix command and as a slash command.
- A now-playing message with buttons: pause or resume, skip, loop, shuffle, stop, queue and lyrics.
- Queue controls: skip, loop (off, track, queue), shuffle, remove a track, clear, and seek to a time.
- Lyrics from LRCLIB.
- YouTube Opus audio is passed to Discord without decoding and re-encoding when the format allows it.
- The bot leaves the voice channel 30 seconds after the last person leaves, and 3 minutes after the queue runs out.

## Commands

| Command | Alias | What it does |
| :--- | :--- | :--- |
| `\play <query or URL>` | `\p` | Play or queue a track |
| `\pause`, `\resume` | | Pause or resume |
| `\skip` | `\s` | Skip the current track |
| `\stop` | | Stop, clear the queue and leave the voice channel |
| `\seek <time>` | | Jump to a time such as `1:45`, `1:02:03` or `90` |
| `\nowplaying` | `\np` | Show the current track |
| `\queue` | `\q` | Show the queue |
| `\loop` | | Cycle the repeat mode |
| `\shuffle` | | Shuffle the queue |
| `\remove <position>` | | Remove a queued track |
| `\clear` | | Clear upcoming tracks |
| `\lyrics [query]` | `\l` | Show lyrics for the current track or a search |
| `\ping` | | Show latency, memory use and uptime |
| `\help` | `\h` | List commands |
| `\stats [me]` | | Server listening stats, or your own with `me`; `/stats user:` shows another member's |
| `\mystats` | | Your listening stats in this server |
| `\top` | `\leaderboard` | The server's 10 most played songs |

The slash commands have the same names, for example `/play query:...` and `/seek position:1:45`. Play history for the stats commands is kept in `data/stats.sqlite`.

## Setup

1. Install Rust (https://rustup.rs) and yt-dlp (https://github.com/yt-dlp/yt-dlp). Install FFmpeg too if you want live streams and HLS sources to play.
2. Create a bot application in the Discord Developer Portal and enable the Message Content intent, which the prefix commands need.
3. Copy `.env.example` to `.env` and fill it in. Never commit `.env`.

   | Variable | Required | Meaning |
   | :--- | :--- | :--- |
   | `DISCORD_TOKEN` | yes | Bot token |
   | `DISCORD_CLIENT_ID` | for `--deploy` | Application ID |
   | `DISCORD_GUILD_ID` | no | With `--deploy`, register commands in this server only (updates instantly) instead of globally |
   | `YTDLP_PATH` | no | Path to the yt-dlp program; otherwise `~/bin/yt-dlp`, then `yt-dlp` on `PATH` |
   | `YTDLP_EXTRA_ARGS` | no | Extra yt-dlp arguments, split on spaces. The old TypeScript bot used `--extractor-args youtube:player_client=android`; set that if `--selftest` fails on your server with a sign-in or bot-check error |
   | `YTDLP_WORKER` | no | Set to `0` to spawn yt-dlp for every lookup instead of keeping the warm yt-dlp worker (see Notes) |
   | `FFMPEG_PATH` | no | Path to the ffmpeg program used for live streams and HLS; otherwise `ffmpeg` on `PATH` |
   | `RUST_LOG` | no | Log filter, default `lumi_discord_bot=info,serenity=warn,songbird=warn` |

4. Build and run:

   ```bash
   cargo build --release
   ./target/release/lumi-discord-bot --deploy     # register slash commands once
   ./target/release/lumi-discord-bot              # start the bot
   ```

   The release profile uses fat LTO with one codegen unit, and the final link needs well over 1 GB of memory. On a small server such as a 1 GB e2-micro, build on another Linux machine (or WSL or Docker) with the same or an older glibc and copy `target/release/lumi-discord-bot` over. To build on the server itself, add swap and lower the link cost:

   ```bash
   CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=4 cargo build --release -j 1
   ```

`./target/release/lumi-discord-bot --selftest` checks the parts that do not need Discord: it searches YouTube through yt-dlp, opens the audio stream and checks that it can be decoded. It also prints how long each lookup path takes (spawned yt-dlp, the worker cold and warm, the InnerTube search, a prefetch) and the worker's memory. It skips the test if yt-dlp is not installed.

## Development

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```

Unit tests cover the queue, shuffle, loop modes, seek time parsing, link classification and the parsing of yt-dlp and web page metadata.

Timing loops for the parts that run without Discord (link classification, yt-dlp output parsing, the stats queries on a 200,000-play database, memory after a burst of lookups, the disk cache with 200,000 entries) are ignored tests. Run them with a release build, one at a time:

```bash
cargo test --release bench_ -- --ignored --nocapture --test-threads=1
```

## Notes

- Audio for Spotify, Apple Music and TIDAL links comes from YouTube, so the result can differ from the original track.
- yt-dlp and the sites it reads change often. Update yt-dlp if playback stops working.
- When yt-dlp is the Python release (the `yt-dlp` zipapp or a pip script) and `python3` is installed, the bot keeps one warm Python process that imports yt-dlp once and answers up to two lookups at a time, instead of paying about two seconds of Python startup per song. The worker script is built into the binary and written to `$XDG_CACHE_HOME/lumi-discord-bot` (or `~/.cache/lumi-discord-bot`), where the zipapp is also unpacked so later starts load cached bytecode. It uses about 100 MB while running, stops after 15 minutes without lookups or playback, and is restarted on the next lookup or after a crash. When it cannot run (a standalone yt-dlp binary, no Python, or repeated crashes) yt-dlp is spawned per lookup as before, one at a time. `YTDLP_PATH` and `YTDLP_EXTRA_ARGS` apply to both paths.
- Plain search text is looked up with YouTube's search API first (about 0.4 s), then the first video is opened with yt-dlp; if that fails the bot falls back to a yt-dlp `ytsearch1:` search. The voice channel is joined while the track resolves, and when a track starts the next one's stream URL is refreshed in the background if it would be stale by then, so skips do not wait for yt-dlp.
- At startup the warm yt-dlp process starts first, and the play history opens beside the Discord login rather than before it. A song's genre for the stats comes from a keyword match, then from the server's own history, and only then from the iTunes search API.
- Results are kept in memory for an hour (up to 150 entries) and on disk in `data/search-cache.sqlite` for 30 days, up to 1 GB, so a song found once is found again without a YouTube search, also after a restart, and the same search text always gives the same video. Case and repeated spaces in search text do not matter. When the file grows past the cap the entries used longest ago are dropped and the space is handed back to the disk. Set `SEARCH_CACHE_PATH` to keep it elsewhere (for example on an HDD), `SEARCH_CACHE_MB` to change the cap, or `SEARCH_CACHE_MB=0` to turn it off. The file opens in the background, a lookup waits at most 0.25 s for a slow or sleeping disk before searching online, and a full disk only skips saving. A saved stream URL older than 30 minutes is replaced before the track plays, as before. If the disk has not answered within 30 ms (a sleeping HDD), the online lookup starts beside it and the first answer wins. A hit only reads the file; which entries were used is written with the next save or once a minute. The file holds search text and track details, not who searched. On Linux and macOS yt-dlp and the worker run with `nice -n 19`.

## License

MIT, see `LICENSE`.
