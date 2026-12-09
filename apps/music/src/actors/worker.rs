//! A worker processes one track at a time; N workers give N parallel yt-dlp runs.

use std::sync::Arc;

use ractor::{Actor, ActorProcessingErr, ActorRef};

use super::coordinator::CoordinatorMsg;
use crate::pipeline::Pipeline;
use crate::track::Track;

pub struct Worker;

pub enum WorkerMsg {
    Process(Track),
}

pub struct WorkerState {
    pub pipeline: Arc<Pipeline>,
    pub coordinator: ActorRef<CoordinatorMsg>,
}

impl Actor for Worker {
    type Msg = WorkerMsg;
    type State = WorkerState;
    type Arguments = WorkerState;

    async fn pre_start(
        &self,
        _myself: ActorRef<Self::Msg>,
        state: Self::Arguments,
    ) -> Result<Self::State, ActorProcessingErr> {
        Ok(state)
    }

    async fn handle(
        &self,
        myself: ActorRef<Self::Msg>,
        message: Self::Msg,
        state: &mut Self::State,
    ) -> Result<(), ActorProcessingErr> {
        match message {
            WorkerMsg::Process(track) => {
                let outcome = state.pipeline.run(&track).await;
                state.coordinator.cast(CoordinatorMsg::Finished {
                    worker: myself,
                    outcome,
                })?;
            }
        }
        Ok(())
    }
}
