# XMage in Rust — handoff notes

Context for a future agent picking up this work. Last updated 2026-12-06.

## The goal

A Rust rewrite of XMage that stays **wire-compatible** with stock Java XMage:

- a **GPUI desktop client** that can log into a stock Java XMage server;
- a **Rust server** that the stock Java (Swing) client can use;
- an **updater** (`xmage-sync`) that follows upstream GitHub and regenerates the wire types;
- **WASM plugins** on both client and server.

The end state is full play: tables, decks, games and tournaments. So far only **lobby, tables (listing) and chat** exist.

## Hard rules

- **Use the real wire protocol.** That is JBoss Remoting 2 "bisocket" carrying Java serialization. No JSON bridge, no sidecar.
- **Generate the wire types.** They come from a schema extracted from the built jars, then `xmage-proto-gen` codegen. Never hand-translate Java classes.
- **Never take over the user's screen.** Run GUI tests headless, offscreen or on a hidden desktop.
- **Don't touch `D:\xmage\mage-src`.** It is the user's `feat/modern-gui` branch. The updater uses its own clone at `rust/vendor/mage`.
- **Git:** private GitHub repo `JammingDino/xmage-rust`, branch `main`. Commit only when asked; Conventional Commits with the `type(scope):` prefix padded to column 21.
- **Releases:** push a `vX.Y.Z` tag; `.github/workflows/release.yml` builds on windows-latest and publishes `xmage-gpui.exe`, its `.sha256` and an install zip. The `UPDATE_TOKEN` secret (fine-grained, Contents: read, this repo only) is baked into the exe for the in-app updater; tag builds fail without it. See README.md.
- **Stop sub-agents explicitly** with a stop message before collecting them.

## Environment

- **Shell is PowerShell.** Run `$env:PATH="$env:USERPROFILE\.cargo\bin;$env:PATH"` first.
- **Toolchain:**
  - Rust 1.95 MSVC, with the `wasm32-wasip2` target installed.
  - wasmtime is pinned to **48**, because newer versions need a newer rustc.
- **GPUI release build:** set this first or the build fails looking for fxc.exe.
  ```
  $env:GPUI_FXC_PATH="C:\Program Files (x86)\Windows Kits\10\bin\10.0.22621.0\x64\fxc.exe"
  ```
  Then run `cargo build --release -p xmage-gpui`. The exe lands in `rust\target\release\xmage-gpui.exe`.
- **JDK 25:** `C:\Program Files\Eclipse Adoptium\jdk-25.0.5.8-hotspot`.
- **Maven:** `D:\xmage\tools\apache-maven-3.9.11\bin\mvn.cmd`.
- **Stock XMage install:** `D:\xmage\xmage\mage-server`, version 1.4.63, port 17171.
- **Java test server copy:** `rust/.ref/java-server`, on ports 17271 and 17272. Run it from that directory:
  `java -Xmx1024m "-Dfile.encoding=UTF-8" "--add-opens=java.base/java.io=ALL-UNNAMED" -jar ./lib/mage-server-1.4.63.jar`
  - Java 17 and later need the `--add-opens` flag.
- **Java probe client:** run from `rust/tools/java-probe`:
  `java "--add-opens=java.base/java.io=ALL-UNNAMED" -cp "out;D:\xmage\xmage\mage-server\lib\*" JavaProbe host port user say "text" listen N`
- **Config:** `rust/config.toml` sets server host/port, client username, the `[mage]` checkout and maven paths, and the `[plugins]` dir.
  - `Config::load()` searches the current directory and then its parents.

## Workspace layout (`D:\xmage\rust`)

| Crate | What it is | Status |
|---|---|---|
| `javaser` | Java serialization reader/writer, plus JDK helpers (HashMap, ArrayList, UUID, Date, zipped objects) | Golden tests are byte-identical with the JDK |
| `jboss-remoting` | Bisocket client (`RemotingClient`) and server (`RemotingServer` + `Handler`), including lease, validator ping, secondary-port callbacks | Verified against Java; `tests/loopback.rs` passes |
| `xmage-proto` | Generated wire types (`schema/generated.rs`) and the `xmage-proto-gen` codegen | Pinned to **stock 1.4.63** (2026-12-03, `xmage-sync schema --lib D:\xmage\xmage\mage-server\lib`; identical to `schema/backup/generated.stock-1.4.63.rs`) |
| `xmage-cards` | Card index + images: `CardDb::load(cfg.cards_index())` (`by_name`, `find`, `by_set_number` → `CardInfo`), `ImageStore::new(cfg.card_images_dir())` (`image_bytes(set, number, name)`, `token_image_bytes`, `card_back`) reading the Java client's `plugins/images/<SET>.zip` | Index `rust/data/cards.idx` (gzipped TSV, 94,932 printings) is written by `xmage-sync cards` from XMage's `cards.h2.mv.db` (a copy, via `tools/cards-export` + the stock `h2-1.4.197.jar`; needs a JDK). Live tests skip if data is missing |
| `xmage-client-core` | `MageClient` covering connect (with `Profile` flag/avatar sent as `UserData`, optional SOCKS5/HTTP proxy), server state, rooms, users, chat, tables (`tables.rs`: create/join/join AI/leave/watch/start/remove), `.dck` decks (`deck.rs`), account actions (`account.rs`: register, reset-token, reset password) and an event stream (incl. `JoinedTable`, `StartGame`); the keep-alive ping sends Java-style `"12ms (avg: 15ms)"` info | Verified against the Java server; example `tables` runs the whole table flow |
| `xmage-gpui` | GPUI client: connection manager (saved servers, presets, remember password via Windows Credential Manager, auto-connect, Register/Forgot password), tabbed settings (Profile, Network/proxy, Appearance dark/light + font scale, Chat timestamps/ignore list), lobby, chat with `/ignore` and client plugins, tables (New Table dialog, join with deck, waiting panel), Players list with Ping and Online columns, XMage logo in the lobby header and as the exe/window icon | Headless test passes against the Rust and Java servers. Settings in `%APPDATA%\xmage-rust\client.toml` (`XMAGE_CLIENT_TOML` overrides). Not in `default-members` |
| `xmage-update` | Self-update from GitHub releases: `check()` (`/releases/latest`, newer than `current_version()`), `install()` (download via the asset API, follows the storage redirect without the token, SHA-256 check, renames the running exe to `*.exe.old` and drops the new one in place), `restart()`, `cleanup_old()`. Token from `XMAGE_UPDATE_TOKEN` at build time (XOR-masked in `build.rs`) or at run time; version from `XMAGE_VERSION` at build time. Disabled in debug builds unless `XMAGE_UPDATE_FORCE=1`; `XMAGE_NO_UPDATE` turns it off | Unit tests; `examples/check.rs` verified against the real API (no release yet → up to date). Install/swap not yet exercised end to end |
| `xmage-server` | Lobby server: connectUser, connectSetUserData (flag shown in user list), getServerState (stock 1.4.63 game/deck/tournament/player types, `src/server_state.rs`), rooms, chat, `/help` `/users`, plugin hooks, Java-format `infoPing` (ping + online/seen time). Tables and everything else return MageException "not implemented" | Verified with the Java probe and Rust clients, including idle over 60 s |
| `xmage-sync` | `update`, `build`, `schema`, `run`, `status`, `cards` against `rust/vendor/mage` | `update`, `run java`/`run rust` and `cards` verified |
| `xmage-plugin-api` | wasmtime 48 host, WIT `xmage:plugin@0.1.0`. `plugins/hello.wasm` handles `/hello` and `/roll N` | Tests pass |

**Key references**
- `rust/.ref/wire-protocol.md`: full protocol notes on framing, the session handshake, callbacks over the secondary socket, and exceptions.
- `rust/.ref/jboss-src`: the JBoss Remoting sources.
- `captures/`: real Java↔Java traffic.

**Debugging tools**
- `jboss-remoting` examples: `capture` (a proxy), `dump`, `descs`, `probe`, `xclient`.
- `xmage-client-core` examples: `lobby`, `tables` (`tables.exe HOST PORT [deck.dck]`: profile flag check, SOCKS5 proxy, create/join/leave, AI seat), `play` (`play.exe HOST PORT [deck.dck] [max_turns]`: plays a whole game against COMPUTER_MAD with a simple bot and tallies every callback; default deck is the Boros sample deck from `mage-client/sample-decks`. It has won games against the Java AI).
- `xmage-server` examples: `server_state` (dump/compare a server's `getServerState`; `--rust` prints it as Rust source), `profile_flag`.
- `xmage-gpui`: `--headless-test HOST PORT USER`, `--no-auto-connect`, `--settings TAB`; `tools/hidden-shot.ps1` takes screenshots on a hidden desktop (Windows PowerShell 5.1, pass `-ExeArgs` by name).

## Future steps, roughly in order

### 1. Polish what exists
- [x] Run the release `xmage-gpui.exe` by hand against the server started from the launcher on port 17171 (done by the user before 2026-12-03; their feedback produced the lobby polish below). The release build also passes `--headless-test` against 17171 and the Rust server.
- [x] `Config::load` also checks the exe's directory and its parents; `plugins` resolves relative to the config file.
- [x] `GPUI_FXC_PATH` is in `rust/.cargo/config.toml` `[env]`.
- [ ] Test the Rust server with the **real Swing client** on a hidden desktop or offscreen.
- [x] Rust server `getServerState` returns the stock gameTypes, tournamentTypes, deck types and player types.
- [x] Connection manager and settings screen (compared against the Java ConnectDialog/PreferencesDialog: per-server user/password, server list, presets, auto-connect, flag/avatar in `UserData`, proxy, Register/Forgot password, Check status).
- [ ] Click-through testing of the real window (only headless tests and hidden-desktop screenshots so far). Register/Forgot password not tried against a server with mail enabled.
- [x] Decided (2026-12-03): the live schema tracks stock 1.4.63, the version the user's servers run. To regenerate it:
  ```
  xmage-sync schema --lib D:\xmage\xmage\mage-server\lib
  ```
- [x] Smaller fixes:
  - [x] `javaser`: subclass fallback in `list_elements` and `map_entries`; `hash_map_object` is public.
  - [x] Schema-extract scripts are portable (`run.cmd`/`run.sh`, `MVN`/`JAVA_HOME`, script-relative paths). `check.cmd` has no `.sh` twin yet.
  - [x] Plugin fuel limit: `fuel_limit_traps_instead_of_running` in `xmage-plugin-api/tests`.
  - [x] `xmage-sync run java --port P` and `run rust --port P` both start servers that pass `--headless-test` (2026-12-03).
- [x] Lobby polish (2026-12-03): Players list has separate Ping and Online columns, parsed from Java's
  `User.getPingInfo()` shape (`model::split_ping`). The client now sends Java-style ping info
  (`"12ms (avg: 15ms)"`, pings at 1 s and 2 s after login, then every 20 s), and the Rust server formats
  `infoPing` like Java (`… (online: h:mm; seen: N sec ago)`). Header shows the XMage logo plus "Lobby";
  the exe embeds `assets/icon-mage.ico` as resource 1 (GPUI's window icon) via `build.rs` + `embed-resource`.

### 2. Tables and matches (client first, against the Java server)
- [x] Client: show the table list with real data.
- [x] Client: create table (incl. computer seats), join table (`.dck` parsing), leave, start, remove.
- [x] Client: handle table callbacks (`JOINED_TABLE`, `START_GAME`; others arrive as `TableMessage`).
- [ ] Client: sideboarding/construct, tournaments, watching games (need the game screen).
- [ ] Rust server: table and match bookkeeping (create, join, seats, start). This gets the Swing client as far as "game starting".

### Game preferences
`xmage_client_core::GamePrefs` (in `Profile.game`) carries every game `UserData` field: mana autopay, priority stops, skip steps, auto-order, auto-target level and the rest. Its defaults are the Java client's. Still deferred:
- Hotkeys (`control*`), GUI/card sizes (`guiCard*Size`, `gui*FontSize`), card images and rendering, sounds, background/battlefield images, remembered new-table/new-tournament defaults.

### 3. Card data
- [x] Card database in Rust (`xmage-cards`, from XMage's own `cards.h2.mv.db`).
- [x] Images from the Java client's per-set zips.
- [ ] Image download for missing sets (Scryfall etc., as the Java client's downloader does).
- [ ] Regenerate `cards.idx` automatically when the server's db changes (e.g. from the `xmage-sync` supervisor).

### 4. Playing games in the GPUI client (against the Java server)
- [x] Client-core `game.rs`: every `GAME_*` callback plus `END_GAME_INFO` and `USER_REQUEST_DIALOG` decode into `Event::Game(GameEvent)` / `Event::UserRequest`. One `Prompt { kind: PromptKind, … }` covers ask/select/target/mana/X/amount/multi-amount/pile/choice/ability. `GameState` tracks the view and the open prompt (`clickable()`, `playable()`, `hand()`, …).
- [x] Player responses: `send_uuid/bool/int/string/mana_type`, `send_action` (F-key passes, autopay toggles…), `concede_game`, `quit_match`, `join_game`, `chat_find_by_game`, `watch_game`. The module docs map each prompt to the answer the Java client sends.
- Protocol notes learned the hard way:
  - In card dialogs (library search, discard) the legal picks are in option `possibleTargets`, not `targets`.
  - Declaring an attacker can open a Target "Select a player, planeswalker, or battle to attack".
  - Game log lines arrive as chat messages of type `GAME` on the game's chat (`chat_find_by_game`).
- [x] Game UI v1 (`crates/xmage-gpui/src/game/`): battlefield, hand, stack, phase bar, prompt bar for every prompt kind, click-to-act, F-key passes, concede, result banner, game log/chat, card art from `xmage-cards` with a text fallback and a hover preview. Game settings tab (stops, mana autopay, auto-order). Verified 2026-12-03: the release exe's `--headless-test 127.0.0.1 17271 <user>` plays a game against COMPUTER_MAD, concedes on turn 6, and quits the match; `cargo test --workspace` passes. **Not yet clicked through by hand.**
- [x] Polish round (2026-12-06), all client-side, no wire changes:
  - **Watching:** `Event::WatchGame`, `GameState::watching(game_id)` / `set_perspective` / `turn_label`; lobby Watch button on running tables that allow spectators; read-only game screen with a perspective picker and Stop watching. `examples/watch.rs` and `xmage-gpui --headless-test HOST PORT USER --watch` both verified vs 17271. Turn label names the active player ("Turn 1 · game starting" before the first turn, when the server sends no active player).
  - **Themes:** Dark, Light, Midnight, Forest, High contrast, Arena, Parchment (`theme.rs`), plus a custom themed title bar (`titlebar.rs`).
  - **Game screen:** collapsible log/chat panel with an unread-chat pill (player chat only); pass buttons in bottom bar / right strip / floating cluster; "Auto-skip when I can't act" (plain non-required priority stops only, unit-tested); opt-in Arena fan hand (`game/hand.rs`, spec in `design/arena-hand.md`); table layouts Classic (default) and Arena (`game/layout.rs`, mockups in `design/table-layouts/`) with library/graveyard/exile piles. All in Settings → Game → Table.
  - Screenshots: `crates/xmage-gpui/screenshot-{theme-*,classic-*,arena-*,pass-*,watcher,log-pill}.png`; script `target/gpui-shot/shots.py`.
  - **Not clicked through by hand:** fan hover/drag-to-play, pile clicks, pill, ⟩ button, title bar buttons and snapping, auto-skip in a live game.
  - Known issue: on reconnect the Java server re-sends every unfinished game the user is in, and the client jumps to whichever arrives last. Should offer a choice instead.
- [ ] Game UI v2: combat arrows and blocker assignment polish, multiplayer layouts, sideboarding between games, sounds, card sizes.
- [ ] Add the deck editor, then draft and sealed, then tournaments.
- [ ] Add replays. Optional.

### 5. Games on the Rust server (the hard part)
The Java rules engine plus roughly 30k card implementations cannot realistically be hand-ported. Choose one of:
- **a.** Embed the JVM in the Rust server (via JNI) and drive `Mage.Server`'s game engine. The lobby, tables and transport stay in Rust. This is the fastest route to "the Rust server plays games".
- **b.** Run the stock Java server as a backend, with the Rust server proxying or federating game traffic.
- **c.** A real Rust rules engine. This is a multi-year effort; card scripts could be generated or written as WASM plugins.

This decision needs the user.

### 6. Rest of the server feature set
- [ ] User accounts, registration, auth and password reset.
- [ ] Admin console methods, bans and mutes.
- [ ] User stats and ratings.
- [ ] AI players. These come with option 5a.
- [ ] Persistence. Java uses H2 (`db/`).

### 7. Updater and plugins, grown up
- [ ] `xmage-sync` supervisor: auto-restart the server, and regenerate and rebuild when upstream changes.
- [ ] Add CI for the schema diff, so wire breaks are flagged.
- [ ] Grow the plugin API beyond chat commands: lobby and game events, UI panels in the client, and server-side table rules.
