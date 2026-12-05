//! wasmtime-based plugin host.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use crate::{ChatEvent, LobbyEvent, Side};

mod bindings {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "xmage-plugin",
    });
}

use bindings::xmage::plugin::{host as wit_host, types as wit};
use bindings::XmagePlugin;

/// Resource limits applied to every plugin call.
#[derive(Debug, Clone, Copy)]
pub struct PluginLimits {
    /// Fuel (roughly: wasm instructions) granted per exported call. A plugin
    /// that runs out traps and is skipped, so an infinite loop cannot hang the host.
    pub fuel_per_call: u64,
    /// Maximum linear memory per plugin instance, in bytes.
    pub max_memory_bytes: usize,
}

impl Default for PluginLimits {
    fn default() -> Self {
        Self {
            fuel_per_call: 50_000_000,
            max_memory_bytes: 64 * 1024 * 1024,
        }
    }
}

/// Per-store state: WASI context plus host bookkeeping.
struct State {
    plugin: String,
    wasi: WasiCtx,
    table: ResourceTable,
    limits: StoreLimits,
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl wit::Host for State {}

impl wit_host::Host for State {
    fn log(&mut self, level: wit_host::LogLevel, msg: String) {
        use wit_host::LogLevel as L;
        let p = self.plugin.as_str();
        match level {
            L::Trace => tracing::trace!(plugin = p, "{msg}"),
            L::Debug => tracing::debug!(plugin = p, "{msg}"),
            L::Info => tracing::info!(plugin = p, "{msg}"),
            L::Warn => tracing::warn!(plugin = p, "{msg}"),
            L::Error => tracing::error!(plugin = p, "{msg}"),
        }
    }

    fn now_millis(&mut self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// Shared engine + linker.
struct Runtime {
    engine: Engine,
    linker: Linker<State>,
    limits: PluginLimits,
}

impl Runtime {
    fn new(limits: PluginLimits) -> Result<Self> {
        let mut config = Config::new();
        config.consume_fuel(true);
        let engine = Engine::new(&config)?;
        let mut linker = Linker::<State>::new(&engine);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker)?;
        XmagePlugin::add_to_linker::<State, HasSelf<State>>(&mut linker, |s| s)?;
        Ok(Self {
            engine,
            linker,
            limits,
        })
    }

    fn instantiate(&self, plugin: &str, component: &Component) -> Result<Instance> {
        let state = State {
            plugin: plugin.to_string(),
            // No preopens, env, args, network or stdio: plugins are sandboxed.
            wasi: WasiCtx::builder().build(),
            table: ResourceTable::new(),
            limits: StoreLimitsBuilder::new()
                .memory_size(self.limits.max_memory_bytes)
                .instances(16)
                .build(),
        };
        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| &mut s.limits);
        store.set_fuel(self.limits.fuel_per_call)?;
        let bindings = XmagePlugin::instantiate(&mut store, component, &self.linker)?;
        Ok(Instance { store, bindings })
    }
}

struct Instance {
    store: Store<State>,
    bindings: XmagePlugin,
}

struct Plugin {
    name: String,
    path: PathBuf,
    component: Component,
    /// `None` after a trap; re-instantiated lazily on the next call.
    instance: Mutex<Option<Instance>>,
}

impl Plugin {
    /// Run `f` against a live instance with a fresh fuel budget. On error the
    /// instance is discarded (a trapped component cannot be re-entered) and
    /// `None` is returned.
    fn call<R>(
        &self,
        rt: &Runtime,
        what: &str,
        f: impl FnOnce(&XmagePlugin, &mut Store<State>) -> wasmtime::Result<R>,
    ) -> Option<R> {
        let mut guard = lock(&self.instance);
        if guard.is_none() {
            match rt.instantiate(&self.name, &self.component) {
                Ok(i) => *guard = Some(i),
                Err(e) => {
                    tracing::warn!(plugin = %self.name, "re-instantiation failed: {e:#}");
                    return None;
                }
            }
        }
        let inst = guard.as_mut().expect("instance present");
        if let Err(e) = inst.store.set_fuel(rt.limits.fuel_per_call) {
            tracing::warn!(plugin = %self.name, "set_fuel failed: {e:#}");
            return None;
        }
        match f(&inst.bindings, &mut inst.store) {
            Ok(r) => Some(r),
            Err(e) => {
                tracing::warn!(
                    plugin = %self.name,
                    path = %self.path.display(),
                    "plugin call `{what}` failed, skipping: {e:#}"
                );
                *guard = None;
                None
            }
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Loads WASM component plugins and dispatches events to them.
///
/// `Send + Sync`: each plugin's store sits behind its own mutex, so calls into
/// different plugins never block each other but calls into the same plugin are
/// serialised.
pub struct PluginHost {
    side: Side,
    runtime: Option<Arc<Runtime>>,
    plugins: Vec<Plugin>,
}

impl std::fmt::Debug for PluginHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginHost")
            .field("side", &self.side)
            .field("plugins", &self.names())
            .finish()
    }
}

impl PluginHost {
    /// A host with no plugins (and no wasmtime engine).
    pub fn empty(side: Side) -> PluginHost {
        PluginHost {
            side,
            runtime: None,
            plugins: Vec::new(),
        }
    }

    /// Load every `*.wasm` in `dir` with default [`PluginLimits`]. A missing
    /// directory yields an empty host; plugins that fail to load are logged and skipped.
    pub fn load_dir(dir: &Path, side: Side) -> Result<PluginHost> {
        Self::load_dir_with_limits(dir, side, PluginLimits::default())
    }

    /// Like [`PluginHost::load_dir`] with explicit limits.
    pub fn load_dir_with_limits(dir: &Path, side: Side, limits: PluginLimits) -> Result<PluginHost> {
        if !dir.is_dir() {
            tracing::debug!(dir = %dir.display(), "plugin directory missing; no plugins loaded");
            return Ok(Self::empty(side));
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .with_context(|| format!("reading plugin dir {}", dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wasm")))
            .collect();
        files.sort();
        if files.is_empty() {
            return Ok(Self::empty(side));
        }

        let runtime = Arc::new(Runtime::new(limits)?);
        let mut plugins = Vec::new();
        for path in files {
            match load_plugin(&runtime, &path) {
                Ok(p) => {
                    tracing::info!(plugin = %p.name, path = %path.display(), ?side, "loaded plugin");
                    plugins.push(p);
                }
                Err(e) => tracing::warn!(path = %path.display(), "skipping bad plugin: {e:#}"),
            }
        }
        Ok(PluginHost {
            side,
            runtime: Some(runtime),
            plugins,
        })
    }

    pub fn side(&self) -> Side {
        self.side
    }

    pub fn len(&self) -> usize {
        self.plugins.len()
    }

    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }

    /// Names reported by the loaded plugins, in load (file name) order.
    pub fn names(&self) -> Vec<String> {
        self.plugins.iter().map(|p| p.name.clone()).collect()
    }

    /// Deliver a chat message to every plugin; returns all replies in plugin order.
    pub fn on_chat(&self, ev: &ChatEvent) -> Vec<String> {
        let Some(rt) = &self.runtime else { return Vec::new() };
        let wev = wit::ChatEvent {
            side: side_to_wit(self.side),
            chat_id: ev.chat_id.clone(),
            user: ev.user.clone(),
            text: ev.text.clone(),
        };
        let mut out = Vec::new();
        for p in &self.plugins {
            if let Some(replies) = p.call(rt, "on-chat", |b, s| b.call_on_chat(s, &wev)) {
                out.extend(replies);
            }
        }
        out
    }

    /// Deliver a lobby event to every plugin.
    pub fn on_lobby_event(&self, ev: &LobbyEvent) {
        let Some(rt) = &self.runtime else { return };
        let wev = match ev {
            LobbyEvent::UserJoined(s) => wit::LobbyEvent::UserJoined(s.clone()),
            LobbyEvent::UserLeft(s) => wit::LobbyEvent::UserLeft(s.clone()),
            LobbyEvent::TableCreated(s) => wit::LobbyEvent::TableCreated(s.clone()),
            LobbyEvent::TableRemoved(s) => wit::LobbyEvent::TableRemoved(s.clone()),
        };
        for p in &self.plugins {
            p.call(rt, "on-lobby-event", |b, s| b.call_on_lobby_event(s, &wev));
        }
    }

    /// `(name, help)` for every command of every plugin.
    pub fn commands(&self) -> Vec<(String, String)> {
        let Some(rt) = &self.runtime else { return Vec::new() };
        let mut out = Vec::new();
        for p in &self.plugins {
            if let Some(cmds) = p.call(rt, "commands", |b, s| b.call_commands(s)) {
                out.extend(cmds.into_iter().map(|c| (c.name, c.help)));
            }
        }
        out
    }
}

fn side_to_wit(side: Side) -> wit::Side {
    match side {
        Side::Server => wit::Side::Server,
        Side::Client => wit::Side::Client,
    }
}

fn load_plugin(rt: &Runtime, path: &Path) -> Result<Plugin> {
    let component = Component::from_file(&rt.engine, path)
        .map_err(anyhow::Error::from)
        .context("compiling component")?;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "plugin".into());
    let mut inst = rt.instantiate(&stem, &component).context("instantiating")?;
    let name = inst
        .bindings
        .call_name(&mut inst.store)
        .map_err(anyhow::Error::from)
        .context("calling name()")?;
    inst.store.data_mut().plugin = name.clone();
    Ok(Plugin {
        name,
        path: path.to_path_buf(),
        component,
        instance: Mutex::new(Some(inst)),
    })
}

#[allow(dead_code)]
fn assert_send_sync() {
    fn is<T: Send + Sync>() {}
    is::<PluginHost>();
}
