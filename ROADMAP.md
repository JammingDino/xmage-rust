# XMage in Rust — roadmap

Status, plan and working notes. Last updated 2026-12-06.

## The goal

A Rust rewrite of XMage that stays **wire-compatible** with stock Java XMage:

- a **GPUI desktop client** that can log into a stock Java XMage server;
- a **Rust server** that the stock Java (Swing) client can use;
- an **updater** (`xmage-sync`) that follows upstream GitHub and regenerates the wire types;
- **WASM plugins** on both client and server.

The end state is full play: tables, decks, games and tournaments.

**Focus now: the GPUI client against stock Java servers.** All Rust server work is **parked** (see the Parked section); the user will raise it when wanted. Test client changes against the Java test server, not the Rust one.

## Where it stands

| Area | State |
|---|---|
| Wire protocol (`javaser`, `jboss-remoting`, `xmage-proto`) | Done. Byte-identical with the JDK; schema pinned to stock 1.4.63 |
| Client: connect, lobby, chat, tables | Done against the Java server |
| Client: playing and watching games | Game UI v1 done; joining and watching tried by hand, a whole game not yet played through by hand |
| Client: settings, themes, self-update | Done; self-update install/swap not exercised end to end |
| Client: deck editor, draft, sealed, tournaments | Not started |
| Rust server | **Parked.** Lobby, chat and server state work; tables and games not started |
| Card data (`xmage-cards`) | Index and images done; no image downloader |
| Plugins | Chat commands only |

## Now

Short-term work, roughly in order.

- [ ] Play a whole game through by hand (joining and watching are done): fan hover/drag-to-play, pile clicks, unread pill, ⟩ button, auto-skip in a live game, title bar buttons and snapping. Register/Forgot password against a server with mail enabled.
- [x] Reconnect (2026-12-06): every started game stays live in the background (the Java server sends `GAME_INIT` once per reconnect, so a dropped screen can't be rebuilt). The first game shows; a "Your games" strip switches between the lobby and each game, named by table, with ● on games waiting on you. Verified against 17271 by reconnecting into two games.
- [x] Scrollbars (2026-12-06): every scrolling list uses `widgets::scroll_area` (thin thumb, indicator only): settings, flag and ignore lists, lobby tables and users, chat, saved servers, seats, release notes, game log, board halves, stack, zone popup. Not the short select menus.
- [ ] Exercise self-update install/swap end to end with a real release.

## Milestones

### M1. Polish what exists — mostly done
- [x] Release exe run by hand against the launcher's server on 17171 (user, before 2026-12-03); passes `--headless-test` against 17171 and the Rust server.
- [x] `Config::load` also checks the exe's directory and its parents; `plugins` resolves relative to the config file.
- [x] `GPUI_FXC_PATH` is in `rust/.cargo/config.toml` `[env]`.
- [x] Rust server `getServerState` returns the stock gameTypes, tournamentTypes, deck types and player types.
- [x] Connection manager and settings screen, compared against the Java ConnectDialog/PreferencesDialog: per-server user/password, server list, presets, auto-connect, flag/avatar in `UserData`, proxy, Register/Forgot password, Check status.
- [x] Schema-extract scripts portable (`run.cmd`/`run.sh`, `MVN`/`JAVA_HOME`, script-relative paths). `check.cmd` has no `.sh` twin yet.
- [x] `javaser`: subclass fallback in `list_elements` and `map_entries`; `hash_map_object` is public.
- [x] Plugin fuel limit test: `fuel_limit_traps_instead_of_running` in `xmage-plugin-api/tests`.
- [x] `xmage-sync run java --port P` and `run rust --port P` both start servers that pass `--headless-test`.
- [x] Lobby polish (2026-12-03): Players list has Ping and Online columns parsed from Java's `User.getPingInfo()` shape (`model::split_ping`). The client sends Java-style ping info (`"12ms (avg: 15ms)"`, at 1 s and 2 s after login, then every 20 s); the Rust server formats `infoPing` like Java (`… (online: h:mm; seen: N sec ago)`). XMage logo in the header and as the exe/window icon (`assets/icon-mage.ico`, resource 1, via `build.rs` + `embed-resource`).
- [x] Settings pane (2026-12-06): Appearance/Network/Game tabs scroll inside the pane with a visible thumb instead of overflowing the footer.
- Remaining items are under **Now**.

### M2. Tables and matches
- [x] Client: table list with real data.
- [x] Client: create table (incl. computer seats), join (`.dck` parsing), leave, start, remove.
- [x] Client: table callbacks (`JOINED_TABLE`, `START_GAME`; others arrive as `TableMessage`).
- [ ] Client: sideboarding/construct between games.

### M3. Card data
- [x] Card database in Rust (`xmage-cards`, from XMage's own `cards.h2.mv.db`).
- [x] Images from the Java client's per-set zips.
- [ ] Image download for missing sets (Scryfall etc., as the Java client's downloader does).
- [ ] Regenerate `cards.idx` automatically when the server's db changes (e.g. from the `xmage-sync` supervisor).

### M4. Playing games in the client (against the Java server)
- [x] Client-core `game.rs`: every `GAME_*` callback plus `END_GAME_INFO` and `USER_REQUEST_DIALOG` decode into `Event::Game(GameEvent)` / `Event::UserRequest`. One `Prompt { kind: PromptKind, … }` covers ask/select/target/mana/X/amount/multi-amount/pile/choice/ability. `GameState` tracks the view and the open prompt (`clickable()`, `playable()`, `hand()`, …).
- [x] Player responses: `send_uuid/bool/int/string/mana_type`, `send_action` (F-key passes, autopay toggles…), `concede_game`, `quit_match`, `join_game`, `chat_find_by_game`, `watch_game`. The module docs map each prompt to the answer the Java client sends.
- [x] Game UI v1 (`crates/xmage-gpui/src/game/`): battlefield, hand, stack, phase bar, prompt bar for every prompt kind, click-to-act, F-key passes, concede, result banner, game log/chat, card art with a text fallback and hover preview. Game settings tab (stops, mana autopay, auto-order). Verified 2026-12-03: the release exe's `--headless-test 127.0.0.1 17271 <user>` plays against COMPUTER_MAD, concedes on turn 6 and quits the match.
- [x] Polish round (2026-12-06), client-side only:
  - **Watching:** `Event::WatchGame`, `GameState::watching(game_id)` / `set_perspective` / `turn_label`; lobby Watch button on running tables that allow spectators; read-only game screen with a perspective picker and Stop watching. `examples/watch.rs` and `--headless-test HOST PORT USER --watch` verified vs 17271.
  - **Themes:** Dark, Light, Midnight, Forest, High contrast, Arena, Parchment (`theme.rs`), plus a custom title bar (`titlebar.rs`).
  - **Game screen:** collapsible log/chat with an unread-chat pill; pass buttons in bottom bar / right strip / floating cluster; "Auto-skip when I can't act" (plain non-required priority stops only, unit-tested); opt-in Arena fan hand (`game/hand.rs`, spec `design/arena-hand.md`); table layouts Classic and Arena (`game/layout.rs`, mockups `design/table-layouts/`) with library/graveyard/exile piles. All under Settings → Game → Table.
  - Screenshots: `crates/xmage-gpui/screenshot-*.png`; script `target/gpui-shot/shots.py`.
- [x] Game UI v2:
  - [x] Card sizes (2026-12-06): `[table] card_scale` (battlefield) and `hand_scale`, 80–160%, in Settings → Game → Table. Arena creatures got their own size (they used the hand size, which also hid their current P/T over the art). Lands no longer show a "0/0" chip.
  - [x] Combat arrows (2026-12-06, `game/combat.rs`): red arrow from each attacker to the player, planeswalker or battle it attacks; blue arrow from each blocker to its attacker; ATTACKING / BLOCKING chips on the cards. Built from `GameView.combat`, so they update live while attackers and blockers are picked. Attack arrows seen in a live game vs COMPUTER_MAD; block arrows covered by a unit test only (the AI never attacked into a blocker in the test runs). Screenshot hook: `GPUI_AUTOPLAY_UNTIL_COMBAT=attack|block` (with `GPUI_AUTOPLAY_UNTIL_TURN`).
  - [x] Multiplayer layouts (2026-12-06): Classic names each opponent's board (name, life, ACTIVE) and the player column scrolls; the opponents' half scrolls to the top again (it was bottom-aligned with `justify_end`, which pushed the first boards out of reach). Arena gets a strip of opponent chips (life, TURN, PRIORITY) that picks whose board is shown, following the active opponent until one is picked; unshown opponents still anchor combat arrows. Arena's face-down opponent hand no longer slides under the avatar. Checked in a 4-player Free For All vs COMPUTER_MAD.
  - [x] Sounds (2026-12-06, `sound.rs`): the Java client's `sounds/*.wav` (found next to the configured card images) through Windows' `PlaySoundW`, no audio dependency. Game start, summon, creature died, artifact / other permanent, attack, block, new stack object, pass buttons and F-keys, won / lost; picked by diffing a small board snapshot per game event (unit-tested). `[table] sounds`, checkbox in Settings → Game → Table. Not listened to yet: the test runs were on a hidden desktop with sounds off.
  - [x] Commander (2026-12-06): command zone (commanders, emblems…) drawn next to each player's piles in both layouts, decoded from `PlayerView.command_list`; a castable commander is clickable. Seen reaching the server's cast and pay-mana flow.
  - [x] Per-computer decks (2026-12-06): each computer seat in New table can take its own deck file (falls back to the shared computer deck). Saved as `[new_table] seat_decks`. Checked live in a free-for-all.
  - [x] Trigger order (2026-12-06): a PICK_ABILITY target prompt opens one panel listing every trigger (source card, rule, ▲▼), with "Remember this order". Saved orders (`[table] trigger_orders`, cleared in Settings → Game) answer the prompts on their own. Checked live with Ivory Tower + Phyrexian Arena. Hook: `GPUI_AUTOPLAY_STOP_AT_TRIGGERS=1|confirm`.
  - [x] Arena hand motion (2026-12-06): cards ease to their fan pose, lift and grow on hover, push neighbours aside, spawn in from the right and float away when played; shading and shadow give depth. Unit-tested and seen in stills only; GPUI can't rotate images, so no tilt. Hook: `GPUI_FAN_HOVER=N`.
  - [x] Window scaling (2026-12-06): everything grows with the window above 1240×800 (cards by up to 2.5×, text and panels by half as much), menus included. Checked at 1600×1000, 1920×1080, 2560×1440, 3440×1440. Hook: `GPUI_WINDOW_SIZE=WxH`; demo-game overrides `GPUI_DEMO_GAME_TYPE`, `GPUI_DEMO_DECK_TYPE`, `GPUI_DEMO_DECK`, `GPUI_DEMO_COMPUTERS`.
- [ ] Deferred game preferences: hotkeys (`control*`), GUI font sizes (`gui*FontSize`), lobby/table sounds (player joined, whispers), background/battlefield images, remembered new-table/new-tournament defaults. (`GamePrefs` in `Profile.game` already carries every game `UserData` field, with the Java client's defaults.)
- [ ] Deck editor, then draft and sealed, then tournaments.
- [ ] Replays (optional).

### M5. Updater and plugins, grown up
- [ ] CI for the schema diff, so wire breaks are flagged.
- [ ] Client plugin API beyond chat commands: lobby and game events, UI panels.

## Decisions

- **D2 (2026-12-03):** the live schema tracks stock 1.4.63, the version the user's servers run. Regenerate with `xmage-sync schema --lib D:\xmage\xmage\mage-server\lib`.

## Parked: the Rust server (2026-12-06)

Not on the development list. The user will ask when they want it, and everything below gets gone through then. What exists (`xmage-server` lobby, chat, server state) stays as it is.

- **D1: how the Rust server runs games.** The Java rules engine plus ~30k card implementations cannot realistically be hand-ported.
  - **a.** Embed the JVM (JNI) and drive `Mage.Server`'s game engine; lobby, tables and transport stay in Rust. Fastest route.
  - **b.** Run the stock Java server as a backend; the Rust server proxies or federates game traffic.
  - **c.** A real Rust rules engine. Multi-year; card scripts could be generated or written as WASM plugins.
- Table and match bookkeeping (create, join, seats, start), which gets the Swing client as far as "game starting".
- Testing the Rust server with the real Swing client.
- User accounts, registration, auth, password reset; admin console, bans, mutes; stats and ratings; AI players (come with D1 a); persistence (Java uses H2).
- `xmage-sync` supervisor (auto-restart the server, regenerate and rebuild on upstream changes); server-side plugin hooks (table rules).

---

## Working notes

### Hard rules
- **Use the real wire protocol.** JBoss Remoting 2 "bisocket" carrying Java serialization. No JSON bridge, no sidecar.
- **Generate the wire types.** From a schema extracted from the built jars, then `xmage-proto-gen` codegen. Never hand-translate Java classes.
- **Never take over the user's screen.** Run GUI tests headless, offscreen or on a hidden desktop.
- **Don't touch `D:\xmage\mage-src`.** It is the user's `feat/modern-gui` branch. The updater uses its own clone at `rust/vendor/mage`.
- **Git:** private GitHub repo `JammingDino/xmage-rust`, branch `main`. Commit each finished unit of work on `main` as you go, without waiting to be asked; push only when asked. Conventional Commits with the `type(scope):` prefix padded to column 21.
- **Releases:** push a `vX.Y.Z` tag; `.github/workflows/release.yml` builds on windows-latest and publishes `xmage-gpui.exe`, its `.sha256` and an install zip. The repo is public, so the in-app updater needs no token. See README.md.
- **Stop sub-agents explicitly** with a stop message before collecting them.

### Environment
- **Shell is PowerShell.** Run `$env:PATH="$env:USERPROFILE\.cargo\bin;$env:PATH"` first.
- **Toolchain:** Rust 1.95 MSVC with the `wasm32-wasip2` target. wasmtime pinned to **48** (newer needs a newer rustc).
- **GPUI release build:** `cargo build --release -p xmage-gpui` → `rust\target\release\xmage-gpui.exe`. Needs `GPUI_FXC_PATH` (set in `.cargo/config.toml`; otherwise `C:\Program Files (x86)\Windows Kits\10\bin\10.0.22621.0\x64\fxc.exe`).
- **JDK 25:** `C:\Program Files\Eclipse Adoptium\jdk-25.0.5.8-hotspot`.
- **Maven:** `D:\xmage\tools\apache-maven-3.9.11\bin\mvn.cmd`.
- **Stock XMage install:** `D:\xmage\xmage\mage-server`, version 1.4.63, port 17171.
- **Java test server copy:** `rust/.ref/java-server`, ports 17271 and 17272. Run from that directory (Java 17+ needs `--add-opens`):
  `java -Xmx1024m "-Dfile.encoding=UTF-8" "--add-opens=java.base/java.io=ALL-UNNAMED" -jar ./lib/mage-server-1.4.63.jar`
- **Java probe client:** from `rust/tools/java-probe`:
  `java "--add-opens=java.base/java.io=ALL-UNNAMED" -cp "out;D:\xmage\xmage\mage-server\lib\*" JavaProbe host port user say "text" listen N`
- **Config:** `rust/config.toml` sets server host/port, client username, the `[mage]` checkout and maven paths, and the `[plugins]` dir. `Config::load()` searches the current directory, then its parents.

### Workspace layout (`D:\xmage\rust`)

| Crate | What it is | Status |
|---|---|---|
| `javaser` | Java serialization reader/writer, plus JDK helpers (HashMap, ArrayList, UUID, Date, zipped objects) | Golden tests byte-identical with the JDK |
| `jboss-remoting` | Bisocket client (`RemotingClient`) and server (`RemotingServer` + `Handler`), incl. lease, validator ping, secondary-port callbacks | Verified against Java; `tests/loopback.rs` passes |
| `xmage-proto` | Generated wire types (`schema/generated.rs`) and the `xmage-proto-gen` codegen | Pinned to stock 1.4.63 (identical to `schema/backup/generated.stock-1.4.63.rs`) |
| `xmage-cards` | Card index + images: `CardDb::load(cfg.cards_index())` (`by_name`, `find`, `by_set_number` → `CardInfo`), `ImageStore::new(cfg.card_images_dir())` (`image_bytes`, `token_image_bytes`, `card_back`) reading `plugins/images/<SET>.zip` | Index `rust/data/cards.idx` (gzipped TSV, 94,932 printings) is written by `xmage-sync cards` from a copy of `cards.h2.mv.db` (via `tools/cards-export` + stock `h2-1.4.197.jar`; needs a JDK). Live tests skip if data is missing |
| `xmage-client-core` | `MageClient`: connect (`Profile` flag/avatar as `UserData`, optional SOCKS5/HTTP proxy), server state, rooms, users, chat, tables (`tables.rs`), `.dck` decks (`deck.rs`), account actions (`account.rs`), games (`game.rs`), event stream; Java-style keep-alive ping info | Verified against the Java server |
| `xmage-gpui` | GPUI client: connection manager, tabbed settings, lobby, chat with `/ignore` and plugins, tables, game screen, watching, themes, title bar, update banner. Shared widgets in `widgets.rs` (incl. `scroll_area`) | Headless test passes against Rust and Java servers. Settings in `%APPDATA%\xmage-rust\client.toml` (`XMAGE_CLIENT_TOML` overrides). Not in `default-members` |
| `xmage-update` | Self-update from GitHub releases: `check()`, `install()` (asset API download, SHA-256 check, renames the running exe to `*.exe.old`), `restart()`, `cleanup_old()`. No token (public repo); version from `XMAGE_VERSION`. Off in debug builds unless `XMAGE_UPDATE_FORCE=1`; `XMAGE_NO_UPDATE` turns it off | Unit tests; `examples/check.rs` verified against the real API |
| `xmage-server` | Lobby server: connectUser, connectSetUserData, getServerState (`src/server_state.rs`), rooms, chat, `/help` `/users`, plugin hooks, Java-format `infoPing`. Everything else returns MageException "not implemented" | Verified with the Java probe and Rust clients, incl. idle over 60 s |
| `xmage-sync` | `update`, `build`, `schema`, `run`, `status`, `cards` against `rust/vendor/mage` | `update`, `run java`/`run rust`, `cards` verified |
| `xmage-plugin-api` | wasmtime 48 host, WIT `xmage:plugin@0.1.0`. `plugins/hello.wasm` handles `/hello` and `/roll N` | Tests pass |

### References
- `rust/.ref/wire-protocol.md`: framing, session handshake, callbacks over the secondary socket, exceptions.
- `rust/.ref/jboss-src`: JBoss Remoting sources.
- `captures/`: real Java↔Java traffic.

### Protocol notes learned the hard way
- In card dialogs (library search, discard) the legal picks are in option `possibleTargets`, not `targets`.
- Declaring an attacker can open a Target "Select a player, planeswalker, or battle to attack".
- Game log lines arrive as chat messages of type `GAME` on the game's chat (`chat_find_by_game`).
- The server sends no active player before the first turn (turn label reads "Turn 1 · game starting").

### Debugging tools
- `jboss-remoting` examples: `capture` (a proxy), `dump`, `descs`, `probe`, `xclient`.
- `xmage-client-core` examples: `lobby`, `tables` (`tables.exe HOST PORT [deck.dck]`), `watch`, `play` (`play.exe HOST PORT [deck.dck] [max_turns]`: plays a whole game against COMPUTER_MAD with a simple bot; default deck is the Boros sample deck from `mage-client/sample-decks`; has won games against the Java AI).
- `xmage-server` examples: `server_state` (dump/compare `getServerState`; `--rust` prints Rust source), `profile_flag`.
- `xmage-gpui`: `--headless-test HOST PORT USER [--watch]`, `--no-auto-connect`, `--settings TAB`; `crates/xmage-gpui/tools/hidden-shot.ps1` screenshots on a hidden desktop (Windows PowerShell 5.1, pass `-ExeArgs` by name).
