//! The realm server: every online service on one iroh endpoint, told apart by ALPN.
//! - `realm-proto`: the directory of the public lobbies, for the clients to browse (`realm.rs`).
//! - `score::proto`: the solo leaderboards (`scores.rs`).
//! - `score::matching`: the quick-play matchmaker (MATCHMAKING.md, `matching.rs`, `matchmaker.rs`).
//!
//! The endpoint has no IP transports: it is reached through the relay only, so it never learns a
//! player's address. Its key is kept in a file, so that its id stays the same; clients have that
//! id built in (`net::DEFAULT_REALM`), and old ones only know the realm by it.
//!
//! `realm-server --maps <dir of .ctrmap> [--db <file>] [--key <key file>] [--port <udp port>]`,
//! or `realm-server [--db <file>] <operator command>` (`operator.rs`) beside a running one.

mod auth;
mod db;
mod matching;
mod matchmaker;
mod migrate;
mod operator;
mod realm;
mod scores;
mod suspect;
mod tg;
mod tracks;

use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use iroh::endpoint::presets;
use iroh::{Endpoint, SecretKey};
use tokio::sync::Semaphore;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use crate::auth::{Limits, Seen};
use crate::db::Db;
use crate::realm::Realm;
use crate::tracks::Tracks;

const DEFAULT_PORT: u16 = 4747;
const DEFAULT_KEY: &str = "realm.key";
const DEFAULT_DB: &str = "scores.db";

/// The most connections at once, of all the protocols.
const MAX_CONNECTIONS: usize = 4096;

/// How long a score or match request may take to arrive, once its stream is open.
const READ_TIMEOUT: Duration = Duration::from_secs(10);

type Error = Box<dyn std::error::Error + Send + Sync>;

struct Args {
    port: u16,
    key: PathBuf,
    db: PathBuf,
    maps: Option<PathBuf>,
    /// An operator command and its arguments; empty to serve.
    command: Vec<String>,
}

const USAGE: &str = "usage: realm-server --maps <dir> [--db <file>] [--key <file>] [--port <udp port>], \
    or realm-server [--db <file>] [--maps <dir>] <stats | suspects | ban <key> | unban <key> | delete <run id> | migrate [apply]>";

/// The flags may come anywhere, so that an operator command can follow the image's entrypoint
/// flags (`docker compose run realm stats`).
fn args() -> Result<Args, String> {
    let (mut port, mut key, mut db, mut maps) =
        (DEFAULT_PORT, PathBuf::from(DEFAULT_KEY), PathBuf::from(DEFAULT_DB), None);
    let mut command = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--port" => port = value()?.parse().map_err(|e| format!("bad port: {e}"))?,
            "--key" => key = value()?.into(),
            "--db" => db = value()?.into(),
            "--maps" => maps = Some(value()?.into()),
            flag if flag.starts_with("--") => return Err(format!("unknown argument '{flag}'")),
            _ => command.push(arg),
        }
    }
    Ok(Args { port, key, db, maps, command })
}

/// The key in `path`, or a new one, which is then kept there.
fn secret_key(path: &Path) -> io::Result<SecretKey> {
    match fs::read(path) {
        Ok(bytes) => {
            let bytes: [u8; 32] = bytes.try_into().map_err(|_| {
                io::Error::other(format!("{} is not a 32 byte key", path.display()))
            })?;
            Ok(SecretKey::from_bytes(&bytes))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let key = SecretKey::generate();
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(path)?.write_all(&key.to_bytes())?;
            Ok(key)
        }
        Err(e) => Err(e),
    }
}

async fn bind(key: SecretKey, port: u16) -> Result<Endpoint, Error> {
    let alpns: Vec<Vec<u8>> = [
        realm_proto::ALPN,
        score::ALPN,
        score::matching::MATCH_ALPN,
        score::matching::MATCH_ALPN_2,
    ]
        .into_iter()
        .chain(realm_proto::LEGACY_ALPNS.iter().copied())
        .map(<[u8]>::to_vec)
        .collect();
    let builder = || {
        Endpoint::builder(presets::N0)
            .secret_key(key.clone())
            .alpns(alpns.clone())
            .clear_ip_transports()
    };
    // Both families when the host has them, and IPv4 alone when it does not.
    let both = builder()
        .bind_addr(format!("0.0.0.0:{port}"))?
        .bind_addr(format!("[::]:{port}"))?;
    match both.bind().await {
        Ok(endpoint) => Ok(endpoint),
        Err(e) => {
            warn!("no IPv6 ({e}), IPv4 only");
            Ok(builder().bind_addr(format!("0.0.0.0:{port}"))?.bind().await?)
        }
    }
}

struct App {
    realm: Realm,
    db: Mutex<Db>,
    tracks: Tracks,
    verifiers: Semaphore,
    seen: Seen,
    limits: Limits,
    matchmaker: Mutex<matchmaker::Matchmaker>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Ctrl-C, or SIGTERM: `docker stop`'s, which PID 1 would otherwise ignore until killed.
async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let Ok(mut term) = signal(SignalKind::terminate()) else {
            let _ = tokio::signal::ctrl_c().await;
            return;
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

async fn run() -> Result<(), Error> {
    let args = args().map_err(|e| format!("{e} ({USAGE})"))?;
    if !args.command.is_empty() {
        let db = Db::open(&args.db).map_err(|e| format!("{}: {e}", args.db.display()))?;
        let at = unix_now() as i64;
        return operator::run(&db, &args.command, at, args.maps.as_deref()).map_err(|e| format!("{e} ({USAGE})").into());
    }
    let maps = args.maps.ok_or_else(|| format!("--maps is needed ({USAGE})"))?;
    let tracks = Tracks::load(&maps)?;
    let db = Db::open(&args.db).map_err(|e| format!("{}: {e}", args.db.display()))?;
    let endpoint = bind(secret_key(&args.key)?, args.port).await?;
    info!("realm id: {} (sim version {})", endpoint.id(), race::SIM_VERSION);
    info!("latest release: {}", realm::RELEASE.unwrap_or("unknown (built without CTR_RELEASE)"));
    info!("listening on {:?}", endpoint.bound_sockets());

    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let app = Arc::new(App {
        realm: Realm::new(tg::from_env()),
        db: Mutex::new(db),
        tracks,
        verifiers: Semaphore::new(cores.saturating_sub(1).max(1)),
        seen: Seen::default(),
        limits: Limits::default(),
        matchmaker: Mutex::default(),
    });
    {
        let app = app.clone();
        tokio::spawn(async move {
            let mut every = tokio::time::interval(Duration::from_secs(1));
            loop {
                every.tick().await;
                app.matchmaker.lock().unwrap().tick(unix_now());
            }
        });
    }
    let me = *endpoint.id().as_bytes();
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let shutdown = shutdown();
    tokio::pin!(shutdown);
    loop {
        let incoming = tokio::select! {
            incoming = endpoint.accept() => incoming,
            _ = &mut shutdown => break,
        };
        let Some(incoming) = incoming else { break };
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            warn!("refused a connection: {MAX_CONNECTIONS} are open");
            incoming.refuse();
            continue;
        };
        let Ok(accepting) = incoming.accept() else {
            continue;
        };
        let app = app.clone();
        tokio::spawn(async move {
            if let Ok(connection) = accepting.await {
                match connection.alpn() {
                    alpn if alpn == score::ALPN => scores::serve(app, connection).await,
                    alpn if alpn == score::matching::MATCH_ALPN => {
                        matching::serve(app, connection, true).await
                    }
                    alpn if alpn == score::matching::MATCH_ALPN_2 => {
                        matching::serve(app, connection, false).await
                    }
                    alpn if realm_proto::LEGACY_ALPNS.contains(&alpn) => {
                        realm::tell_to_update(&connection, me).await
                    }
                    _ => realm::serve(&app.realm, connection).await,
                }
            }
            drop(slot);
        });
    }
    info!("shutting down");
    endpoint.close().await;
    Ok(())
}

#[tokio::main]
async fn main() {
    // `RUST_LOG` sets what is shown, like `realm_server=debug` for every connection and list.
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn,realm_server=info".into()),
        )
        .with_ansi(std::io::stdout().is_terminal())
        .init();
    // A bad CTR_QUICK_PLAY_LAPS panics here rather than at the first match.
    matchmaker::quick_laps();
    if let Err(e) = run().await {
        error!("{e}");
        std::process::exit(1);
    }
}
