//! The solo leaderboards (TIME-TRIAL-RELIC-LEADERBOARDS.md): runs come in over `score::proto` as
//! `race::solo::Run` bytes, are re-simmed on the server's own copy of the level, and ranked by what
//! that replay times. Reads are open; submits are signed by a player key.

use std::sync::Arc;
use std::time::Duration;

use iroh::endpoint::Connection;
use race::solo::{Outcome, Run, board_seed};
use score::{Action, BoardId, MAX_REQUEST, MAX_TOP, MAX_VERSION, Rejected, Request, Response, Submit, Submitted};
use sha2::{Digest, Sha256};
use tracing::{debug, error, info, warn};

use crate::db::NewRun;
use crate::{App, READ_TIMEOUT, suspect, tracks, unix_now};

/// How long a submit waits for a free verifier before it gets [`Response::Busy`].
const VERIFY_QUEUE: Duration = Duration::from_secs(10);

/// A database error: logged, and the client is told no more.
fn failed(e: impl std::fmt::Display) -> Response {
    error!("{e}");
    Response::Failed
}

/// What makes two runs "the same inputs": the pad changes, not the character.
fn pads_hash(run: &Run) -> [u8; 32] {
    let mut hash = Sha256::new();
    for c in &run.demo.changes {
        hash.update(c.tick.to_le_bytes());
        hash.update(c.buttons_held.to_le_bytes());
        hash.update([c.stick_lx, c.stick_ly, c.stick_ry]);
    }
    hash.finalize().into()
}

struct Verified {
    run: Run,
    board: BoardId,
    outcome: Outcome,
    pads_hash: [u8; 32],
}

enum Refusal {
    Rejected(Rejected),
    Busy,
    Internal(String),
}

impl From<Rejected> for Refusal {
    fn from(r: Rejected) -> Refusal {
        Refusal::Rejected(r)
    }
}

fn bad(why: &str) -> Refusal {
    Refusal::Rejected(Rejected::BadFormat { why: why.into() })
}

/// The run of `bytes`, checked against its board and re-simmed. Cheap checks first: the replay
/// is a whole race.
async fn verify(app: &Arc<App>, bytes: &[u8], claimed_ms: i32) -> Result<Verified, Refusal> {
    let run = Run::from_bytes(bytes).map_err(|why| Rejected::BadFormat { why })?;
    if run.sim_version != race::SIM_VERSION {
        return Err(Rejected::WrongSimVersion { ours: race::SIM_VERSION }.into());
    }
    if !(1..=race::MAX_LAPS).contains(&run.laps) {
        return Err(bad("laps"));
    }
    let frames = *race::track::ANIM_NUM_FRAMES
        .get(run.demo.character)
        .ok_or_else(|| bad("character"))?;
    if run.seed != board_seed(run.kind, run.map_hash, run.laps) {
        return Err(Rejected::WrongSeed.into());
    }
    let track = app.tracks.get(run.map_hash).ok_or(Rejected::UnknownMap)?;
    let board = BoardId {
        kind: run.kind,
        map_hash: run.map_hash,
        sim_version: run.sim_version,
        laps: run.laps,
    };
    let pads_hash = pads_hash(&run);
    let same = app.db.lock().unwrap().same_pads(board, &pads_hash);
    match same {
        Ok(Some(of_run)) => return Err(Rejected::Duplicate { of_run }.into()),
        Ok(None) => {}
        Err(e) => return Err(Refusal::Internal(e.to_string())),
    }

    let permit = tokio::time::timeout(VERIFY_QUEUE, app.verifiers.acquire())
        .await
        .map_err(|_| Refusal::Busy)?
        .map_err(|e| Refusal::Internal(e.to_string()))?;
    let (run, outcome) = tokio::task::spawn_blocking(move || {
        let outcome = tracks::replay(&track, &run, frames);
        (run, outcome)
    })
    .await
    .map_err(|e| Refusal::Internal(e.to_string()))?;
    drop(permit);

    let outcome = outcome.ok_or(Rejected::NoFinish)?;
    // `Run::of_finished` cuts the pads right after the finish.
    if outcome.finish_tick + 1 != run.demo.length {
        return Err(bad("pads past the finish"));
    }
    if outcome.final_ms != claimed_ms {
        return Err(Rejected::Mismatch { ours_ms: outcome.final_ms }.into());
    }
    Ok(Verified { run, board, outcome, pads_hash })
}

/// The earlier run of another player's that `v` is much like, if any.
fn suspect_of(app: &App, key: &score::PublicKey, v: &Verified) -> Option<i64> {
    let near = app.db.lock().unwrap().near(
        v.board,
        key,
        v.outcome.final_ms,
        suspect::WITHIN,
        suspect::CANDIDATES,
    );
    let near = near.map_err(|e| error!("{e}")).ok()?;
    near.into_iter()
        .find(|n| Run::from_bytes(&n.run).is_ok_and(|run| suspect::alike(&run, &v.run)))
        .map(|n| n.id)
}

async fn submit(app: &Arc<App>, s: Submit) -> Response {
    // `now` is the signing clock, `Auth::ts`'s; `at` what is stored and shown.
    let now = unix_now();
    let at = now as i64;
    let key = match app.seen.check(&s.auth, Action::Submit, &s.run, now) {
        Ok(key) => key,
        Err(e) => return Response::Unauthorized { why: e.to_string(), now },
    };
    let who = score::fingerprint(&key);
    let nick = score::clean_nick(&s.nick);
    let version: String = s.version.chars().filter(|c| !c.is_control()).take(MAX_VERSION).collect();
    if let Err(e) = app.db.lock().unwrap().seen(&key, &nick, &version, at) {
        return failed(e);
    }
    let reject = |rejected: Rejected| {
        info!("{who} rejected: {rejected}");
        if let Err(e) = app.db.lock().unwrap().rejected(&key, rejected.code(), &version, at) {
            error!("{e}");
        }
        Response::Rejected(rejected)
    };
    let banned = app.db.lock().unwrap().banned(&key);
    match banned {
        Ok(false) => {}
        Ok(true) => return reject(Rejected::Banned),
        Err(e) => return failed(e),
    }
    let Some(_slot) = app.limits.start(&key, now) else {
        return Response::TooMany;
    };
    let v = match verify(app, &s.run, s.claimed_ms).await {
        Ok(v) => v,
        Err(Refusal::Rejected(r)) => return reject(r),
        Err(Refusal::Busy) => return Response::Busy,
        Err(Refusal::Internal(e)) => return failed(e),
    };
    let suspect_of = suspect_of(app, &key, &v);

    let db = app.db.lock().unwrap();
    let inserted = db.insert(&NewRun {
        player: &key,
        board: v.board,
        character: v.run.demo.character as u8,
        final_ms: v.outcome.final_ms,
        perfect: v.outcome.perfect,
        at,
        pads_hash: &v.pads_hash,
        run: &s.run,
        signed_ts: s.auth.ts,
        signature: &s.auth.sig,
        suspect_of,
    });
    let run_id = match inserted {
        Ok(Ok(id)) => id,
        Ok(Err(of_run)) => {
            drop(db);
            return reject(Rejected::Duplicate { of_run });
        }
        Err(e) => return failed(e),
    };
    let (best, top) = match (db.player_best(v.board, &key), db.top(v.board, 1)) {
        (Ok(Some(best)), Ok(top)) => (best, top),
        (Err(e), _) | (_, Err(e)) => return failed(e),
        (Ok(None), _) => return failed("a run just inserted isn't on its board"),
    };
    info!(
        "{who} {:?} {:016x} {} laps: {} ms, run {run_id}, rank {}{}",
        v.board.kind,
        v.board.map_hash,
        v.board.laps,
        v.outcome.final_ms,
        best.rank,
        suspect_of.map_or(String::new(), |of| format!(", suspect: much like run {of}"))
    );
    Response::Submitted(Submitted {
        run_id,
        rank: best.rank,
        pb_ms: best.final_ms,
        top_ms: top.first().map_or(best.final_ms, |t| t.final_ms),
    })
}

fn forget(app: &App, auth: score::Auth) -> Response {
    let now = unix_now();
    let key = match app.seen.check(&auth, Action::Forget, &[], now) {
        Ok(key) => key,
        Err(e) => return Response::Unauthorized { why: e.to_string(), now },
    };
    let forgotten = app.db.lock().unwrap().forget(&key);
    match forgotten {
        Ok(runs) => {
            info!("{} forgotten, with {runs} runs", score::fingerprint(&key));
            Response::Forgotten { runs }
        }
        Err(e) => failed(e),
    }
}

async fn handle(app: &Arc<App>, request: Request) -> Response {
    match request {
        Request::Submit(s) => submit(app, s).await,
        Request::Forget { auth } => forget(app, auth),
        Request::Boards { sim_version } => {
            app.db.lock().unwrap().boards(sim_version).map_or_else(failed, Response::Boards)
        }
        Request::Top { board, n } => {
            app.db.lock().unwrap().top(board, n.min(MAX_TOP)).map_or_else(failed, Response::Top)
        }
        Request::Player { board, key } => {
            let Ok(key) = score::PublicKey::from_bytes(&key) else {
                return Response::Player(None);
            };
            app.db.lock().unwrap().player_best(board, &key).map_or_else(failed, Response::Player)
        }
        Request::Run { id } => app.db.lock().unwrap().run_bytes(id).map_or_else(failed, Response::Run),
    }
}

/// Answers the requests of a connection, until it ends.
pub async fn serve(app: Arc<App>, connection: Connection) {
    let peer = connection.remote_id().fmt_short();
    debug!(%peer, "connected");
    while let Ok((mut send, mut recv)) = connection.accept_bi().await {
        let request = tokio::time::timeout(READ_TIMEOUT, recv.read_to_end(MAX_REQUEST)).await;
        let request = match request {
            Ok(Ok(bytes)) => Request::from_bytes(&bytes),
            _ => {
                warn!(%peer, "opened a stream and sent no request");
                connection.close(1u32.into(), b"no request");
                break;
            }
        };
        let Ok(request) = request else {
            warn!(%peer, "sent a request that does not parse");
            connection.close(1u32.into(), b"bad request");
            break;
        };
        let response = handle(&app, request).await;
        if send.write_all(&response.to_bytes()).await.is_err() || send.finish().is_err() {
            break;
        }
    }
    debug!(%peer, "disconnected");
}
