//! The coordinator owns the queue and supervises a fixed pool of workers.
//!
//! Each idle worker is handed the next track; when the queue is empty, workers are
//! stopped as they finish. A crashed worker's track is recorded as failed and a
//! replacement is spawned. Once every worker has exited, the report is sent back
//! through `done` and the coordinator stops.
//!
//! The coordinator is also the single writer of the track list: every outcome is
//! recorded there and the list is saved periodically, on interrupt and at the end.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use ractor::{Actor, ActorId, ActorProcessingErr, ActorRef, SupervisionEvent};
use tokio::sync::oneshot;
use tracing::{info, warn};

use super::worker::{Worker, WorkerMsg, WorkerState};
use crate::manifest::Manifest;
use crate::pipeline::{Outcome, Pipeline};
use crate::report::{Report, megabytes};
use crate::track::Track;

pub struct Coordinator;

pub struct CoordinatorArgs {
    pub tracks: Vec<Track>,
    pub workers: usize,
    pub pipeline: Arc<Pipeline>,
    pub manifest: Manifest,
    pub done: oneshot::Sender<Report>,
}

pub enum CoordinatorMsg {
    Finished {
        worker: ActorRef<WorkerMsg>,
        outcome: Outcome,
    },
    /// Stop handing out work; in-flight tracks still report back.
    Shutdown,
}

pub struct CoordinatorState {
    queue: VecDeque<Track>,
    in_flight: HashMap<ActorId, Track>,
    workers: usize,
    workers_alive: usize,
    total: usize,
    pipeline: Arc<Pipeline>,
    manifest: Manifest,
    report: Report,
    done: Option<oneshot::Sender<Report>>,
}

impl Actor for Coordinator {
    type Msg = CoordinatorMsg;
    type State = CoordinatorState;
    type Arguments = CoordinatorArgs;

    async fn pre_start(
        &self,
        _myself: ActorRef<Self::Msg>,
        args: Self::Arguments,
    ) -> Result<Self::State, ActorProcessingErr> {
        Ok(CoordinatorState {
            total: args.tracks.len(),
            queue: args.tracks.into(),
            in_flight: HashMap::new(),
            workers: args.workers.max(1),
            workers_alive: 0,
            pipeline: args.pipeline,
            manifest: args.manifest,
            report: Report::default(),
            done: Some(args.done),
        })
    }

    async fn post_start(
        &self,
        myself: ActorRef<Self::Msg>,
        state: &mut Self::State,
    ) -> Result<(), ActorProcessingErr> {
        let pool = state.workers.min(state.queue.len());
        for _ in 0..pool {
            spawn_worker(&myself, state).await?;
        }
        finish_if_idle(&myself, state);
        Ok(())
    }

    async fn handle(
        &self,
        myself: ActorRef<Self::Msg>,
        message: Self::Msg,
        state: &mut Self::State,
    ) -> Result<(), ActorProcessingErr> {
        match message {
            CoordinatorMsg::Finished { worker, outcome } => {
                if let Some(track) = state.in_flight.remove(&worker.get_id()) {
                    record(state, track, outcome);
                }
                dispatch(&worker, state);
            }
            CoordinatorMsg::Shutdown => {
                let dropped = state.queue.len();
                state.queue.clear();
                state.report.cancelled += dropped;
                warn!(
                    "interrupted: dropped {dropped} queued tracks, waiting for {} in flight",
                    state.in_flight.len()
                );
                save(state);
                finish_if_idle(&myself, state);
            }
        }
        Ok(())
    }

    async fn handle_supervisor_evt(
        &self,
        myself: ActorRef<Self::Msg>,
        event: SupervisionEvent,
        state: &mut Self::State,
    ) -> Result<(), ActorProcessingErr> {
        match event {
            SupervisionEvent::ActorTerminated(worker, _, _) => {
                state.workers_alive -= 1;
                if let Some(track) = state.in_flight.remove(&worker.get_id()) {
                    record(state, track, Outcome::Failed("worker stopped".into()));
                }
            }
            SupervisionEvent::ActorFailed(worker, err) => {
                state.workers_alive -= 1;
                if let Some(track) = state.in_flight.remove(&worker.get_id()) {
                    record(
                        state,
                        track,
                        Outcome::Failed(format!("worker crashed: {err}")),
                    );
                }
                if !state.queue.is_empty() {
                    warn!("worker crashed, starting a replacement");
                    spawn_worker(&myself, state).await?;
                }
            }
            _ => {}
        }
        finish_if_idle(&myself, state);
        Ok(())
    }
}

async fn spawn_worker(
    myself: &ActorRef<CoordinatorMsg>,
    state: &mut CoordinatorState,
) -> Result<(), ActorProcessingErr> {
    let args = WorkerState {
        pipeline: Arc::clone(&state.pipeline),
        coordinator: myself.clone(),
    };
    let (worker, _) = Actor::spawn_linked(None, Worker, args, myself.get_cell()).await?;
    state.workers_alive += 1;
    dispatch(&worker, state);
    Ok(())
}

/// Gives `worker` the next track, or stops it when there is nothing left.
fn dispatch(worker: &ActorRef<WorkerMsg>, state: &mut CoordinatorState) {
    let Some(track) = state.queue.pop_front() else {
        worker.stop(None);
        return;
    };
    state.in_flight.insert(worker.get_id(), track.clone());
    if worker.cast(WorkerMsg::Process(track)).is_err() {
        // The worker is already gone; its supervision event will follow. Requeue.
        if let Some(track) = state.in_flight.remove(&worker.get_id()) {
            state.queue.push_front(track);
        }
    }
}

fn record(state: &mut CoordinatorState, track: Track, outcome: Outcome) {
    let n = state.report.processed() + 1;
    let width = state.total.to_string().len();
    let progress = format!("[{n:>width$}/{}]", state.total);
    match &outcome {
        Outcome::Uploaded {
            key, bytes, reused, ..
        } => {
            let how = if *reused { ", local copy" } else { "" };
            info!(
                "{progress} saved      {track} → {key} ({}{how})",
                megabytes(*bytes)
            );
        }
        Outcome::AlreadyStored => info!("{progress} exists     {track}"),
        Outcome::NotFound => warn!("{progress} not found  {track}"),
        Outcome::Failed(reason) => warn!("{progress} failed     {track}: {reason}"),
    }
    state.report.record(&outcome);
    state.manifest.record(track.id, &outcome);
    if let Err(e) = state.manifest.save_if_due() {
        warn!("could not save the track list: {e:#}");
    }
}

fn save(state: &mut CoordinatorState) {
    if let Err(e) = state.manifest.save() {
        warn!("could not save the track list: {e:#}");
    }
}

fn finish_if_idle(myself: &ActorRef<CoordinatorMsg>, state: &mut CoordinatorState) {
    if state.workers_alive > 0 {
        return;
    }
    if let Some(done) = state.done.take() {
        save(state);
        let _ = done.send(std::mem::take(&mut state.report));
    }
    myself.stop(None);
}
