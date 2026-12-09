mod actors;
mod cli;
mod downloader;
mod format;
mod library;
mod manifest;
mod mirror;
mod naming;
mod pipeline;
mod report;
mod storage;
mod tagger;
mod track;

use std::collections::HashSet;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;
use ractor::Actor;
use tokio::sync::oneshot;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use crate::actors::{Coordinator, CoordinatorArgs, CoordinatorMsg};
use crate::cli::{Cli, Command, Destination, MirrorArgs, StatusArgs, StorageArgs, UploadArgs};
use crate::downloader::YtDlp;
use crate::library::Library;
use crate::manifest::{Layout, Manifest, Status};
use crate::naming::Naming;
use crate::pipeline::Pipeline;
use crate::storage::{R2Config, Storage};
use crate::track::Track;

/// The repository root's `.env`, found from any working directory.
const ENV_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.env");

#[tokio::main]
async fn main() -> ExitCode {
    // Before parsing, so `.env` values can fill `env = ...` CLI defaults.
    let env_file = dotenvy::from_path(ENV_FILE);
    let cli = Cli::parse();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                // lofty warns about "junk" before ID3 tags even at offset 0.
                .unwrap_or_else(|_| EnvFilter::new("musicsync=info,lofty=error,warn")),
        )
        .with_target(false)
        .with_timer(tracing_subscriber::fmt::time::uptime())
        .init();

    // A missing file is fine: the variables may come from the environment.
    if let Err(e) = env_file
        && !e.not_found()
    {
        warn!("{ENV_FILE}: {e}");
    }

    match run(cli).await {
        Ok(code) => code,
        Err(e) => {
            error!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<ExitCode> {
    // Neither needs the library.
    match &cli.command {
        Command::Status(args) => return show_status(&cli.state, args),
        Command::Sync(args) => return sync(args).await,
        _ => {}
    }

    let naming = Naming::load(&cli.transliterations)?;
    let library = Library::load(&cli.library, &naming)?;

    match &cli.command {
        Command::Playlists => {
            for playlist in library.playlists() {
                println!("{:>6}  {}", playlist.track_ids.len(), playlist.name);
            }
        }
        Command::List(selection) => {
            let tracks = library.select(selection.playlist.as_deref(), selection.limit)?;
            for track in &tracks {
                let secs = track.duration.map_or(0, |d| d.as_secs());
                println!(
                    "{}\t{}:{:02}\t{}",
                    track.id,
                    secs / 60,
                    secs % 60,
                    track.path_stem
                );
            }
            eprintln!("{} tracks", tracks.len());
        }
        Command::Scan(storage) => {
            let (_, manifest) = prepare(&cli, &library, storage).await?;
            info!("{}", manifest.summary());
            info!("track list: {}", manifest.path().display());
        }
        Command::Upload(args) => return upload(&cli, &library, args).await,
        Command::Sync(_) | Command::Status(_) => unreachable!("handled above"),
    }
    Ok(ExitCode::SUCCESS)
}

/// Makes the music folder match the bucket.
async fn sync(args: &MirrorArgs) -> Result<ExitCode> {
    let storage = Storage::r2(R2Config::from_env()?, &args.prefix)?;
    info!("{storage} → {}", args.out_dir.display());
    let stop = async {
        let _ = tokio::signal::ctrl_c().await;
        warn!("Ctrl-C: stopping");
    };
    let report = mirror::run(&storage, &args.out_dir, args.jobs.get(), args.dry_run, stop).await?;
    let label = if args.dry_run { "dry run" } else { "done" };
    info!("{label}: {report}");
    Ok(if report.cancelled {
        ExitCode::from(130)
    } else if report.failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Opens the destination and brings the track list up to date with the library,
/// the bucket and the local folder.
async fn prepare(cli: &Cli, library: &Library, args: &StorageArgs) -> Result<(Storage, Manifest)> {
    let storage = match args.dest {
        Destination::R2 => Storage::r2(R2Config::from_env()?, &args.prefix)?,
        Destination::Local => Storage::local(&args.out_dir)?,
    };
    storage.check().await?;
    let remote_keys = if storage.is_remote() {
        storage.list_keys().await?
    } else {
        HashSet::new()
    };

    let mut manifest = Manifest::load(&cli.state)?;
    manifest.set_library(
        &cli.library,
        &library.select(None, None)?,
        args.format.ext(),
    );
    let layout = Layout {
        local_dir: args.out_dir.clone(),
        remote_prefix: storage.is_remote().then(|| storage.prefix().to_owned()),
    };
    manifest.reconcile(layout, &remote_keys, &storage.to_string());
    manifest.save()?;
    Ok((storage, manifest))
}

async fn upload(cli: &Cli, library: &Library, args: &UploadArgs) -> Result<ExitCode> {
    let (storage, manifest) = prepare(cli, library, &args.storage).await?;
    info!("track list: {}", manifest.summary());

    let tracks: Vec<Track> = library
        .select(args.selection.playlist.as_deref(), None)?
        .into_iter()
        .filter(|t| manifest.needs_work(t.id, args.retry_not_found, args.retry_removed))
        .take(args.selection.limit.unwrap_or(usize::MAX))
        .collect();
    if tracks.is_empty() {
        info!("nothing to do");
        return Ok(ExitCode::SUCCESS);
    }

    let local_dir = storage.is_remote().then(|| args.storage.out_dir.clone());
    if let Some(dir) = &local_dir {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let downloader = YtDlp::locate(
        &args.tools,
        args.storage.format,
        Duration::from_secs(args.duration_tolerance),
        args.yt_dlp_args.clone(),
    )
    .await?;
    let version = downloader.check().await?;
    info!(
        "{} tracks → {storage} with {} workers (yt-dlp {version})",
        tracks.len(),
        args.jobs
    );

    let (done_tx, mut done_rx) = oneshot::channel();
    let coordinator_args = CoordinatorArgs {
        tracks,
        workers: args.jobs.get(),
        pipeline: Arc::new(Pipeline::new(
            downloader,
            storage,
            args.storage.format,
            local_dir,
        )),
        manifest,
        done: done_tx,
    };
    let (coordinator, handle) =
        Actor::spawn(Some("coordinator".into()), Coordinator, coordinator_args)
            .await
            .context("starting coordinator")?;

    let report = tokio::select! {
        report = &mut done_rx => report,
        _ = tokio::signal::ctrl_c() => {
            warn!("Ctrl-C: stopping after in-flight tracks (Ctrl-C again to abort)");
            let _ = coordinator.cast(CoordinatorMsg::Shutdown);
            tokio::select! {
                report = done_rx => report,
                _ = tokio::signal::ctrl_c() => {
                    // Returning drops the runtime, which kills yt-dlp (kill_on_drop).
                    // The track list was saved on the first Ctrl-C; the next run
                    // re-checks the bucket and the local folder anyway.
                    warn!("aborted");
                    return Ok(ExitCode::from(130));
                }
            }
        }
    }
    .context("coordinator stopped without a report")?;
    handle.await.context("coordinator task")?;

    info!("done: {}", report.summary());
    info!(
        "track list: {} (`musicsync status --show failed` for details)",
        cli.state.display()
    );

    Ok(if report.cancelled > 0 {
        ExitCode::from(130)
    } else if report.failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn show_status(state: &Path, args: &StatusArgs) -> Result<ExitCode> {
    let manifest = Manifest::load(state)?;
    if manifest.entries().is_empty() {
        println!(
            "No track list at {} yet: run `musicsync scan` or `musicsync upload`.",
            state.display()
        );
        return Ok(ExitCode::SUCCESS);
    }

    if let Some(status) = args.show {
        for e in manifest.entries().iter().filter(|e| e.status == status) {
            let detail = e.error.as_deref().or(e.source.as_deref()).unwrap_or("");
            println!(
                "{}\t{} — {}\t{}\t{}",
                e.id, e.artist, e.title, e.path, detail
            );
        }
        return Ok(ExitCode::SUCCESS);
    }

    let summary = manifest.summary();
    println!(
        "{} — updated {}{}",
        state.display(),
        manifest.updated_at(),
        manifest
            .destination()
            .map(|d| format!(", destination {d}"))
            .unwrap_or_default()
    );
    for status in Status::ALL {
        let n = summary.count(status);
        let pct = 100.0 * n as f64 / summary.total.max(1) as f64;
        println!("  {:<11} {n:>6}  {pct:>5.1}%", status.label());
    }
    println!("  {:<11} {:>6}", "total", summary.total);
    Ok(ExitCode::SUCCESS)
}
