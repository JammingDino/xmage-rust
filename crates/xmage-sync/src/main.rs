//! `xmage-sync` — keeps an updater-owned clone of upstream XMage, builds its server,
//! regenerates the wire schema + Rust bindings, and launches Java / Rust servers.
//!
//! All paths resolve relative to the directory holding `config.toml` (see `xmage-config`):
//!   [mage].checkout   upstream clone            (default vendor/mage)
//!   <checkout>/../mage-server                   unpacked runnable Java server
//!   schema/xmage-wire.json                      wire schema (codegen input)
//!   tools/schema-extract                        Java extractor (Maven project)
//!   crates/xmage-proto/src/generated.rs         codegen output
//!
//! External tools: `git` on PATH; Maven from [mage].maven or `mvn` on PATH; Java from
//! [mage].java_home or PATH; `cargo` from $CARGO (set by `cargo run`) or PATH.

mod diff;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};
use xmage_config::Config;

/// Marker written into `.git/` of clones this tool created. `update` refuses to
/// fetch/fast-forward a checkout without it (protects developer checkouts).
const MARKER: &str = "xmage-sync-owned";

#[derive(Parser)]
#[command(name = "xmage-sync", about = "Fetch, build and track upstream XMage for the Rust port")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Clone (shallow) or fast-forward the upstream checkout, then build, then schema.
    Update(UpdateArgs),
    /// Build the server with Maven (skip tests) and unpack it into the server dir.
    Build(BuildArgs),
    /// Re-extract the wire schema from the built jars, diff it, regenerate xmage-proto.
    Schema(SchemaArgs),
    /// Launch a server.
    Run {
        #[command(subcommand)]
        which: RunCmd,
    },
    /// Export XMage's H2 card database into the compact card index read by xmage-cards.
    Cards(CardsArgs),
    /// Show checkout commit, upstream ahead/behind, server build and schema age.
    Status {
        /// Don't contact the remote.
        #[arg(long)]
        offline: bool,
    },
}

#[derive(Args)]
struct UpdateArgs {
    /// Clone/fetch depth for a fresh clone.
    #[arg(long, default_value_t = 1)]
    depth: u32,
    /// Deepen an existing shallow clone by N commits before fast-forwarding.
    #[arg(long)]
    deepen: Option<u32>,
    /// Convert a shallow clone into a full one.
    #[arg(long)]
    unshallow: bool,
    /// Operate on a checkout this tool did not create.
    #[arg(long)]
    force: bool,
    /// Only fetch; skip build and schema.
    #[arg(long)]
    fetch_only: bool,
    #[command(flatten)]
    build: BuildArgs,
    #[command(flatten)]
    schema: SchemaArgs,
}

#[derive(Args, Clone)]
struct BuildArgs {
    /// Extra argument passed to every Maven call (repeatable), e.g. -Djava.release=21.
    #[arg(long = "maven-arg", allow_hyphen_values = true)]
    maven_args: Vec<String>,
    /// Maven parallelism (-T).
    #[arg(long, default_value = "1C")]
    threads: String,
}

#[derive(Args, Clone)]
struct SchemaArgs {
    /// Output schema file (relative to the config root).
    #[arg(long, default_value = "schema/xmage-wire.json")]
    out: String,
    /// Directory with the server jars (default: <server dir>/lib).
    #[arg(long)]
    lib: Option<PathBuf>,
    /// Only extract + diff; don't run xmage-proto-gen / cargo check.
    #[arg(long)]
    no_codegen: bool,
}

#[derive(Args)]
struct CardsArgs {
    /// XMage card database `cards.h2.mv.db` (default: <server dir>/db/cards.h2.mv.db).
    /// It is copied to a temp dir before opening, so the original is never locked.
    #[arg(long)]
    db: Option<PathBuf>,
    /// Output index (relative to the config root).
    #[arg(long, default_value = "data/cards.idx")]
    out: String,
    /// H2 driver jar (default: h2-*.jar from <db>/../lib, then <server dir>/lib).
    #[arg(long)]
    h2: Option<PathBuf>,
    /// Print the database's tables/columns and a sample row instead of exporting.
    #[arg(long)]
    inspect: bool,
}

#[derive(Subcommand)]
enum RunCmd {
    /// The built upstream Java server.
    Java {
        #[arg(long)]
        port: Option<u16>,
        /// Extra JVM/program args after `--`.
        #[arg(last = true)]
        extra: Vec<String>,
    },
    /// The Rust server (`cargo run -p xmage-server --release`).
    Rust {
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        port: Option<u16>,
    },
}

struct Ctx {
    cfg: Config,
}

impl Ctx {
    fn root(&self) -> &Path {
        &self.cfg.root
    }
    fn checkout(&self) -> PathBuf {
        self.cfg.checkout_dir()
    }
    fn server_dir(&self) -> PathBuf {
        let c = self.checkout();
        c.parent().map(|p| p.join("mage-server")).unwrap_or_else(|| self.root().join("vendor/mage-server"))
    }
    fn schema_path(&self) -> PathBuf {
        self.root().join("schema/xmage-wire.json")
    }
    fn backup_dir(&self) -> PathBuf {
        self.root().join("schema/backup")
    }
    fn generated_rs(&self) -> PathBuf {
        self.root().join("crates/xmage-proto/src/generated.rs")
    }
    fn extractor_dir(&self) -> PathBuf {
        self.root().join("tools/schema-extract")
    }
    fn java_bin(&self, tool: &str) -> PathBuf {
        if self.cfg.mage.java_home.is_empty() {
            PathBuf::from(tool)
        } else {
            self.cfg.path(&self.cfg.mage.java_home).join("bin").join(tool)
        }
    }
    fn mvn(&self) -> Command {
        let exe = if self.cfg.mage.maven.is_empty() {
            PathBuf::from(if cfg!(windows) { "mvn.cmd" } else { "mvn" })
        } else {
            self.cfg.path(&self.cfg.mage.maven)
        };
        let mut c = Command::new(exe);
        if !self.cfg.mage.java_home.is_empty() {
            c.env("JAVA_HOME", self.cfg.path(&self.cfg.mage.java_home));
        }
        c
    }
    fn cargo(&self) -> Command {
        let mut c = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        c.current_dir(self.root());
        c
    }
}

fn main() {
    let cli = Cli::parse();
    let ctx = Ctx { cfg: Config::load() };
    let r = match cli.cmd {
        Cmd::Update(a) => update(&ctx, &a),
        Cmd::Build(a) => build(&ctx, &a),
        Cmd::Schema(a) => schema(&ctx, &a),
        Cmd::Run { which } => run(&ctx, which),
        Cmd::Cards(a) => cards(&ctx, &a),
        Cmd::Status { offline } => status(&ctx, offline),
    };
    if let Err(e) = r {
        eprintln!("xmage-sync: error: {e:#}");
        std::process::exit(1);
    }
}

// ---------------------------------------------------------------- helpers

fn show(c: &Command) -> String {
    let mut s = c.get_program().to_string_lossy().into_owned();
    for a in c.get_args() {
        s.push(' ');
        s.push_str(&a.to_string_lossy());
    }
    if let Some(d) = c.get_current_dir() {
        s = format!("[{}] {s}", d.display());
    }
    s
}

/// Run with inherited stdio; error on non-zero exit.
fn sh(c: &mut Command) -> Result<()> {
    eprintln!("$ {}", show(c));
    let st = c.status().with_context(|| format!("spawning {}", c.get_program().to_string_lossy()))?;
    if !st.success() {
        bail!("command failed ({st}): {}", show(c));
    }
    Ok(())
}

/// Run and capture stdout (trimmed).
fn capture(c: &mut Command) -> Result<String> {
    let o = c.output().with_context(|| format!("spawning {}", c.get_program().to_string_lossy()))?;
    if !o.status.success() {
        bail!("command failed ({}): {}\n{}", o.status, show(c), String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir);
    c
}

fn fmt_dur(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}h{:02}m", s / 3600, s / 60 % 60)
    } else if s >= 60 {
        format!("{}m{:02}s", s / 60, s % 60)
    } else {
        format!("{:.1}s", d.as_secs_f64())
    }
}

fn is_empty_dir(p: &Path) -> bool {
    match std::fs::read_dir(p) {
        Ok(mut it) => it.next().is_none(),
        Err(_) => true,
    }
}

/// Version from the checkout's root pom (first <version> after <artifactId>mage-root).
fn pom_version(checkout: &Path) -> Option<String> {
    let pom = std::fs::read_to_string(checkout.join("pom.xml")).ok()?;
    let after = &pom[pom.find("<artifactId>mage-root</artifactId>")?..];
    let v = &after[after.find("<version>")? + 9..];
    Some(v[..v.find('<')?].trim().to_string())
}

fn server_jar(server: &Path) -> Result<PathBuf> {
    let lib = server.join("lib");
    for e in std::fs::read_dir(&lib).with_context(|| format!("no server at {} (run `xmage-sync build`)", lib.display()))? {
        let p = e?.path();
        let n = p.file_name().unwrap_or_default().to_string_lossy();
        if n.starts_with("mage-server-") && n.ends_with(".jar") {
            return Ok(p);
        }
    }
    bail!("no mage-server-*.jar in {}", lib.display())
}

// ---------------------------------------------------------------- update

fn update(ctx: &Ctx, a: &UpdateArgs) -> Result<()> {
    let t0 = Instant::now();
    let dir = ctx.checkout();
    let branch = &ctx.cfg.mage.branch;
    if is_empty_dir(&dir) {
        std::fs::create_dir_all(&dir)?;
        let mut c = Command::new("git");
        c.args(["clone", "--single-branch", "--branch", branch]);
        if !a.unshallow {
            c.arg(format!("--depth={}", a.depth));
        }
        c.arg(&ctx.cfg.mage.repo).arg(&dir);
        sh(&mut c)?;
        let gitdir = dir.join(".git");
        std::fs::write(gitdir.join(MARKER), "created by xmage-sync; safe to fetch/fast-forward\n")?;
    } else {
        if !dir.join(".git").exists() {
            bail!("{} is not empty and not a git checkout", dir.display());
        }
        if !dir.join(".git").join(MARKER).exists() && !a.force {
            bail!(
                "{} was not created by xmage-sync (no .git/{MARKER}); refusing to touch it (use --force)",
                dir.display()
            );
        }
        let dirty = capture(git(&dir).args(["status", "--porcelain", "--untracked-files=no"]))?;
        if !dirty.is_empty() {
            bail!("{} has local modifications:\n{dirty}", dir.display());
        }
        let mut c = git(&dir);
        c.args(["fetch", "origin", branch]);
        if a.unshallow {
            c.arg("--unshallow");
        } else if let Some(n) = a.deepen {
            c.arg(format!("--deepen={n}"));
        }
        sh(&mut c)?;
        let before = capture(git(&dir).args(["rev-parse", "--short", "HEAD"]))?;
        sh(git(&dir).args(["merge", "--ff-only", "FETCH_HEAD"]))?;
        let after = capture(git(&dir).args(["rev-parse", "--short", "HEAD"]))?;
        eprintln!("checkout: {before} -> {after}");
    }
    let head = capture(git(&dir).args(["log", "-1", "--format=%h %cd %s", "--date=short"]))?;
    eprintln!(
        "== fetch done in {}: {} (version {})",
        fmt_dur(t0.elapsed()),
        head,
        pom_version(&dir).unwrap_or_else(|| "?".into())
    );
    if a.fetch_only {
        return Ok(());
    }
    build(ctx, &a.build)?;
    schema(ctx, &a.schema)?;
    eprintln!("== update finished in {}", fmt_dur(t0.elapsed()));
    Ok(())
}

// ---------------------------------------------------------------- build

fn build(ctx: &Ctx, a: &BuildArgs) -> Result<()> {
    let t0 = Instant::now();
    let dir = ctx.checkout();
    if !dir.join("pom.xml").exists() {
        bail!("no checkout at {} (run `xmage-sync update`)", dir.display());
    }
    // 1. install Mage.Server and everything it depends on (mage, mage-common,
    //    mage-sets, server plugins) into the local repo.
    let mut c = ctx.mvn();
    c.current_dir(&dir)
        .args(["-B", "-DskipTests", "-Dmaven.javadoc.skip=true", "-T", &a.threads])
        .args(["install", "-pl", "Mage.Server", "-am"])
        .args(&a.maven_args);
    sh(&mut c)?;
    eprintln!("== maven install done in {}", fmt_dur(t0.elapsed()));
    // 2. assemble the distribution zip (package first so the module jar is attached).
    let t1 = Instant::now();
    let mut c = ctx.mvn();
    c.current_dir(dir.join("Mage.Server"))
        .args(["-B", "-DskipTests", "-Dmaven.javadoc.skip=true", "package", "assembly:single"])
        .args(&a.maven_args);
    sh(&mut c)?;
    let zip = dir.join("Mage.Server/target/mage-server.zip");
    if !zip.exists() {
        bail!("assembly did not produce {}", zip.display());
    }
    eprintln!("== assembly done in {}", fmt_dur(t1.elapsed()));
    // 3. unpack into <server dir>, keeping runtime state (db, saved games) of a previous build.
    let server = ctx.server_dir();
    let stage = server.with_file_name("mage-server.new");
    if stage.exists() {
        std::fs::remove_dir_all(&stage)?;
    }
    std::fs::create_dir_all(&stage)?;
    sh(Command::new(ctx.java_bin("jar")).current_dir(&stage).arg("xf").arg(&zip))?;
    if server.exists() {
        for keep in ["db", "saved", "gamesHistory", "extensions"] {
            let from = server.join(keep);
            if from.exists() && !stage.join(keep).exists() {
                std::fs::rename(&from, stage.join(keep))?;
            }
        }
        std::fs::remove_dir_all(&server)
            .with_context(|| format!("removing old {} (is a server running from it?)", server.display()))?;
    }
    std::fs::rename(&stage, &server)?;
    let jar = server_jar(&server)?;
    let plugins = std::fs::read_dir(server.join("plugins")).map(|r| r.count()).unwrap_or(0);
    eprintln!(
        "== build done in {}: {} ({} libs, {} plugins)",
        fmt_dur(t0.elapsed()),
        jar.display(),
        std::fs::read_dir(server.join("lib"))?.count(),
        plugins
    );
    Ok(())
}

// ---------------------------------------------------------------- schema

fn schema(ctx: &Ctx, a: &SchemaArgs) -> Result<()> {
    let t0 = Instant::now();
    let lib = a.lib.clone().unwrap_or_else(|| ctx.server_dir().join("lib"));
    if !lib.is_dir() {
        bail!("jar dir {} missing (run `xmage-sync build` or pass --lib)", lib.display());
    }
    let out = ctx.cfg.path(&a.out);
    let canonical = out == ctx.schema_path();
    let ex = ctx.extractor_dir();
    sh(ctx.mvn().args(["-q", "-B", "-f"]).arg(ex.join("pom.xml")).arg("package"))?;
    let tmp = out.with_extension("json.new");
    if let Some(p) = tmp.parent() {
        std::fs::create_dir_all(p)?;
    }
    sh(Command::new(ctx.java_bin("java")).arg("-jar").arg(ex.join("target/schema-extract.jar")).arg(&lib).arg(&tmp))?;

    // Diff against the previous contents of --out (or the canonical schema for a new file).
    let base = if out.exists() { out.clone() } else { ctx.schema_path() };
    let new_json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&tmp)?)?;
    let errors = new_json["errors"].as_array().map(|e| e.len()).unwrap_or(0);
    if errors > 0 {
        eprintln!("warning: extractor reported {errors} errors: {}", new_json["errors"]);
    }
    match std::fs::read_to_string(&base) {
        Ok(old) => {
            let old: serde_json::Value = serde_json::from_str(&old)?;
            println!("--- schema diff vs {}", base.display());
            let (text, changed) = diff::diff(&old, &new_json);
            print!("{text}");
            if !changed {
                println!("(no wire-relevant changes)");
            }
        }
        Err(_) => println!("(no previous schema to diff against)"),
    }

    if !canonical || a.no_codegen {
        std::fs::rename(&tmp, &out)?;
        println!("wrote {} (codegen skipped{})", out.display(), if canonical { "" } else { ": not the canonical schema path" });
        return Ok(());
    }

    // Keep the previous schema + bindings so a failed regeneration can be undone.
    let bdir = ctx.backup_dir();
    std::fs::create_dir_all(&bdir)?;
    let prev_schema = bdir.join("xmage-wire.prev.json");
    let prev_rs = bdir.join("generated.prev.rs");
    let gen = ctx.generated_rs();
    if out.exists() {
        std::fs::copy(&out, &prev_schema)?;
    }
    std::fs::copy(&gen, &prev_rs)?;
    // Build the generator while the old generated.rs is still in place.
    sh(ctx.cargo().args(["build", "-q", "-p", "xmage-proto", "--bin", "xmage-proto-gen"]))?;
    std::fs::rename(&tmp, &out)?;
    let ok = sh(ctx.cargo().args(["run", "-q", "-p", "xmage-proto", "--bin", "xmage-proto-gen", "--"]).arg(&out).arg(&gen))
        .and_then(|_| sh(ctx.cargo().args(["check", "-p", "xmage-proto"])));
    match ok {
        Ok(()) => {
            println!("wrote {} and {} (cargo check -p xmage-proto OK) in {}", out.display(), gen.display(), fmt_dur(t0.elapsed()));
            println!(
                "stock 1.4.63 copies: {}",
                bdir.join("xmage-wire.stock-1.4.63.json").display()
            );
            Ok(())
        }
        Err(e) => {
            let failed = bdir.join("xmage-wire.failed.json");
            std::fs::copy(&out, &failed)?;
            if prev_schema.exists() {
                std::fs::copy(&prev_schema, &out)?;
            }
            std::fs::copy(&prev_rs, &gen)?;
            bail!(
                "regenerated bindings do not compile ({e}); restored previous schema + generated.rs, \
                 new schema kept at {}",
                failed.display()
            )
        }
    }
}

// ---------------------------------------------------------------- cards

fn find_h2(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| {
        let n = p.file_name().unwrap_or_default().to_string_lossy();
        n.starts_with("h2-") && n.ends_with(".jar")
    })
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

fn cards(ctx: &Ctx, a: &CardsArgs) -> Result<()> {
    let t0 = Instant::now();
    let db = a.db.clone().unwrap_or_else(|| ctx.server_dir().join("db/cards.h2.mv.db"));
    if !db.is_file() {
        bail!("card database {} not found (pass --db <path to cards.h2.mv.db>)", db.display());
    }
    let h2 = match &a.h2 {
        Some(p) => p.clone(),
        None => db
            .parent()
            .and_then(|d| d.parent())
            .and_then(|d| find_h2(&d.join("lib")))
            .or_else(|| find_h2(&ctx.server_dir().join("lib")))
            .context("no h2-*.jar found next to the database or in the server lib dir (pass --h2)")?,
    };

    // Compile the exporter when its class file is missing or older than the source.
    let tool = ctx.root().join("tools/cards-export");
    let src = tool.join("CardsExport.java");
    let classes = tool.join("target/classes");
    let class = classes.join("CardsExport.class");
    if mtime(&class).zip(mtime(&src)).map_or(true, |(c, s)| c < s) {
        std::fs::create_dir_all(&classes)?;
        sh(Command::new(ctx.java_bin("javac")).arg("-d").arg(&classes).arg("-cp").arg(&h2).arg(&src))?;
    }

    let out = ctx.cfg.path(&a.out);
    let sep = if cfg!(windows) { ";" } else { ":" };
    let cp = format!("{}{sep}{}", h2.display(), classes.display());
    let mut c = Command::new(ctx.java_bin("java"));
    c.arg("-cp").arg(cp).arg("CardsExport").arg(&db).arg(&out);
    if a.inspect {
        c.arg("--inspect");
    }
    sh(&mut c)?;
    if !a.inspect {
        let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        println!("card index {} ({:.1} MB) in {}", out.display(), size as f64 / 1e6, fmt_dur(t0.elapsed()));
    }
    Ok(())
}

// ---------------------------------------------------------------- run

fn run(ctx: &Ctx, which: RunCmd) -> Result<()> {
    match which {
        RunCmd::Java { port, extra } => {
            let server = ctx.server_dir();
            let jar = server_jar(&server)?;
            let mut c = Command::new(ctx.java_bin("java"));
            c.current_dir(&server).args([
                "-Xmx1024m",
                "-Dfile.encoding=UTF-8",
                "-Dsun.jnu.encoding=UTF-8",
                "--add-opens=java.base/java.io=ALL-UNNAMED",
            ]);
            if let Some(p) = port {
                // The server only reads its port from config.xml; write a copy and point at it.
                let base = std::fs::read_to_string(server.join("config/config.xml"))?;
                let cfg = set_xml_attr(&base, "port", &p.to_string()).context("no port= attribute in config.xml")?;
                let path = server.join(format!("config/config.port-{p}.xml"));
                std::fs::write(&path, cfg)?;
                c.arg(format!("-Dxmage.config.path={}", path.display()));
            }
            c.args(&extra).arg("-jar").arg(&jar);
            sh(&mut c)
        }
        RunCmd::Rust { host, port } => {
            let host = host.unwrap_or_else(|| ctx.cfg.server.host.clone());
            let port = port.unwrap_or(ctx.cfg.server.port);
            sh(ctx
                .cargo()
                .args(["run", "-p", "xmage-server", "--release", "--", "--host", &host, "--port", &port.to_string()]))
        }
    }
}

/// Replace the value of the first ` name="..."` attribute (exact name, not e.g. mailSmtpPort).
fn set_xml_attr(xml: &str, name: &str, value: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = xml[from..].find(&format!("{name}=\"")) {
        let i = from + i;
        let prev = xml[..i].chars().last();
        let in_comment = xml[..i].rfind("<!--").map_or(false, |c| xml[..i].rfind("-->").map_or(true, |e| e < c));
        if prev.map_or(false, |ch| ch.is_whitespace()) && !in_comment {
            let vs = i + name.len() + 2;
            let ve = vs + xml[vs..].find('"')?;
            return Some(format!("{}{}{}", &xml[..vs], value, &xml[ve..]));
        }
        from = i + 1;
    }
    None
}

// ---------------------------------------------------------------- status

fn age(p: &Path) -> String {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .map(|d| format!("{} ago", fmt_dur(d)))
        .unwrap_or_else(|| "missing".into())
}

fn status(ctx: &Ctx, offline: bool) -> Result<()> {
    let dir = ctx.checkout();
    println!("config root : {}", ctx.root().display());
    println!("checkout    : {}", dir.display());
    if dir.join(".git").exists() {
        let head = capture(git(&dir).args(["log", "-1", "--format=%H %cd %s", "--date=iso"]))?;
        let shallow = capture(git(&dir).args(["rev-parse", "--is-shallow-repository"])).unwrap_or_default();
        println!("  commit    : {head}");
        println!(
            "  version   : {}   shallow: {shallow}   owned: {}",
            pom_version(&dir).unwrap_or_else(|| "?".into()),
            dir.join(".git").join(MARKER).exists()
        );
        if !offline {
            let branch = &ctx.cfg.mage.branch;
            let remote = capture(git(&dir).args(["ls-remote", "origin", &format!("refs/heads/{branch}")]))?;
            let remote = remote.split_whitespace().next().unwrap_or("").to_string();
            let local = capture(git(&dir).args(["rev-parse", "HEAD"]))?;
            if remote == local {
                println!("  upstream  : up to date with origin/{branch}");
            } else {
                capture(git(&dir).args(["fetch", "-q", "origin", branch]))?;
                let counts = capture(git(&dir).args(["rev-list", "--left-right", "--count", "HEAD...FETCH_HEAD"]))?;
                let mut it = counts.split_whitespace();
                println!(
                    "  upstream  : {} ahead, {} behind origin/{branch} ({})",
                    it.next().unwrap_or("?"),
                    it.next().unwrap_or("?"),
                    &remote[..remote.len().min(10)]
                );
            }
        }
    } else {
        println!("  (not cloned; run `xmage-sync update`)");
    }
    let server = ctx.server_dir();
    match server_jar(&server) {
        Ok(j) => println!("server      : {} (built {})", j.display(), age(&j)),
        Err(_) => println!("server      : not built ({})", server.display()),
    }
    let sp = ctx.schema_path();
    print!("schema      : {} (written {})", sp.display(), age(&sp));
    if let Ok(t) = std::fs::read_to_string(&sp) {
        let v: serde_json::Value = serde_json::from_str(&t)?;
        print!(", mageVersion {}, {} classes", v["mageVersion"], v["classCount"]);
        let stock = std::fs::read_to_string(ctx.backup_dir().join("xmage-wire.stock-1.4.63.json")).ok();
        if stock.as_deref() == Some(t.as_str()) {
            print!(" [= stock 1.4.63 backup]");
        }
    }
    println!();
    println!("bindings    : {} (written {})", ctx.generated_rs().display(), age(&ctx.generated_rs()));
    Ok(())
}
