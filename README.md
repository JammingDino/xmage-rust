# XMage in Rust

A Rust desktop client for [XMage](https://github.com/magefree/mage) that plays on **stock Java XMage servers** (tested against 1.4.63). It speaks XMage's real wire protocol — JBoss Remoting 2 "bisocket" carrying Java serialization — so no server changes or bridges are needed.

The client is built with [GPUI](https://www.gpui.rs/) (Zed's UI framework).

## What works

- **Connecting:** saved servers with presets, remembered passwords (Windows Credential Manager), auto-connect, register / reset password, SOCKS5 and HTTP proxies.
- **Lobby:** users, chat with ignore list, tables.
- **Tables:** create (with AI seats), join with a `.dck` deck, leave, start, watch running games.
- **Games:** battlefield, hand, stack, phases, every prompt type (targets, choices, mana payment, attackers/blockers, numbers, piles), pass-priority buttons and F-keys, concede, game log and chat. Card art comes from the Java client's image zips.
- **Watching:** read-only view of someone else's game, switchable perspective.
- **Look and feel:** seven themes with a matching title bar, Classic or Arena-style table layout, flat or fanned (Arena-style) hand, movable pass buttons, auto-skip when you can't act, collapsible log with an unread-chat pill.
- **Self-update** from this repo's GitHub releases.

Not there yet: deck editor, drafts/sealed/tournaments, replays. See [ROADMAP.md](ROADMAP.md) for the full status and roadmap.

## Install (Windows)

1. Download `xmage-rust-<version>-windows-x64.zip` from the [latest release](../../releases/latest) and unzip it anywhere.
2. Card pictures come from an existing XMage Java client install. Edit `config.toml` next to the exe and point `[cards] images` at its `mage-client/plugins/images` folder (absolute paths are fine), e.g.
   ```toml
   [cards]
   index = "data/cards.idx"
   images = 'C:\XMage\xmage\mage-client\plugins\images'
   ```
   Without images, cards are drawn as text. Game sounds come from the same install's `mage-client/sounds` folder (turn them off in Settings → Game).
3. Run `xmage-gpui.exe`, pick or add a server, and connect.

Your settings live in `%APPDATA%\xmage-rust\client.toml`; passwords in Windows Credential Manager.

### Updates

At startup the client checks this repo's latest release. When a newer one exists, a banner offers **Install & restart**: it downloads `xmage-gpui.exe`, checks its SHA-256, swaps it in place and relaunches. **Settings** shows the current version and has a *Check for updates* button. Set `XMAGE_NO_UPDATE=1` to turn checking off.

## Building from source

Requirements: Rust 1.95 (MSVC), the Windows 10/11 SDK (for `fxc.exe`), and Git.

```powershell
cargo build --release -p xmage-gpui      # the client -> target\release\xmage-gpui.exe
cargo test --workspace                   # all tests
```

`.cargo/config.toml` points `GPUI_FXC_PATH` at SDK 10.0.22621.0; set the variable yourself if your SDK lives elsewhere.

Other tools (optional):

| Command | What it does |
|---|---|
| `cargo run -p xmage-sync -- cards` | Rebuild `data/cards.idx` from an XMage `cards.h2.mv.db` (needs a JDK) |
| `cargo run -p xmage-sync -- schema --lib <mage-server/lib>` | Regenerate the wire types from XMage jars |
| `cargo run -p xmage-client-core --example play -- HOST PORT` | Headless bot that plays a game against the server AI |
| `xmage-gpui.exe --headless-test HOST PORT USER` | Drive the client's models against a server without a window |

## Repository layout

| Path | Contents |
|---|---|
| `crates/javaser` | Java serialization reader/writer |
| `crates/jboss-remoting` | JBoss Remoting 2 bisocket client/server, proxies |
| `crates/xmage-proto` | Wire types generated from the XMage jars |
| `crates/xmage-client-core` | Typed client: lobby, tables, game protocol |
| `crates/xmage-cards` | Card index and image lookup |
| `crates/xmage-gpui` | The desktop client |
| `crates/xmage-update` | Self-update from GitHub releases |
| `crates/xmage-server` | Experimental Rust lobby server (parked) |
| `crates/xmage-sync` | Upstream sync, schema and card-index tools |
| `crates/xmage-plugin-api`, `plugins/` | WASM plugin API and an example plugin |
| `tools/` | Java helpers: schema extractor, card exporter, protocol probe |
| `design/` | Table-layout HTML demos and UI research |

## Releases and updates (maintainers)

Releases are built by [`.github/workflows/release.yml`](.github/workflows/release.yml) on a Windows runner whenever a version tag is pushed:

```powershell
git tag v0.2.0
git push origin v0.2.0
```

The workflow runs the tests, builds the client with the version taken from the tag, and publishes a release with `xmage-gpui.exe`, `xmage-gpui.exe.sha256` and the install zip. Tags with a suffix (`v0.3.0-beta.1`) become pre-releases, which the updater ignores. **Actions → release → Run workflow** builds without publishing and attaches the files as a workflow artifact.

### The update token

The repo is private, so the client needs a token to read its releases. The workflow bakes the `UPDATE_TOKEN` secret into the exe (lightly masked; **anyone who has the exe can extract it** and read this repo). Keep that token as weak as possible:

1. GitHub → Settings → Developer settings → **Fine-grained tokens** → Generate new token.
2. Repository access: **Only select repositories** → `xmage-rust`.
3. Permissions: **Contents: Read-only** (Metadata: read-only is added automatically). Nothing else.
4. Pick an expiry, generate, then store it:
   ```powershell
   gh secret set UPDATE_TOKEN --repo JammingDino/xmage-rust
   ```

When the token expires or is revoked, existing installs can no longer update; set a new secret and ask users to download the next release by hand. A tag build fails if the secret is missing, so a release can't ship without working updates.

## Legal

XMage is © its contributors (MIT). Magic: The Gathering card names, text and art are © Wizards of the Coast; the demo images under `design/table-layouts/img` are for private reference only.
