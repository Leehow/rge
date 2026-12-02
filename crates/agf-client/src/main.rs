use agf_assets::Project;
use agf_client::{live_hall, snapshot::SnapshotPlayer};
use agf_core::Mode;
use anyhow::{Context, Result, bail};
use std::path::PathBuf;
fn main() -> Result<()> {
    agf_assets::use_source_checkout(env!("CARGO_MANIFEST_DIR"));
    if std::env::args().skip(1).eq(["--build-info"]) {
        println!(
            "{}",
            serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"target":format!("{}-{}",std::env::consts::OS,std::env::consts::ARCH),"wire":agf_protocol::WIRE})
        );
        return Ok(());
    }
    let mut watch = false;
    let mut tick = None;
    let mut samples = 4;
    let mut reference = false;
    let mut args = std::env::args().skip(1);
    let (mut mode, mut probe, mut url, mut file, mut snapshot) = (None, None, None, None, None);
    let (mut ui_doc, mut ui_theme, mut ui_backdrop) = (None, None, None);
    let (mut world_preset, mut time_of_day) = (None, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--watch" => watch = true,
            "--world" => {
                world_preset = Some(args.next().context("--world needs village or dungeon")?)
            }
            "--time" => {
                time_of_day = Some(args.next().context("--time needs day, golden, night, or dawn")?)
            }
            "--ui" => {
                ui_doc = Some(PathBuf::from(
                    args.next().context("--ui needs a .ui.json file")?,
                ))
            }
            "--theme" => {
                ui_theme = Some(PathBuf::from(
                    args.next().context("--theme needs a .theme.json file")?,
                ))
            }
            "--backdrop" => {
                ui_backdrop = Some(PathBuf::from(
                    args.next().context("--backdrop needs a PNG/JPEG file")?,
                ))
            }
            "--render-profile" => {
                samples = match args.next().as_deref() {
                    Some("reference_v1") => 1,
                    Some("standard_v1") => 4,
                    _ => bail!("unknown render profile"),
                }
            }
            "--execution-path" => {
                reference = match args.next().as_deref() {
                    Some("reference") => true,
                    Some("optimized") => false,
                    _ => bail!("unknown execution path"),
                }
            }
            "--tick" => tick = Some(args.next().context("missing tick")?.parse::<u64>()?),
            "--3d" => mode = Some(Mode::Diorama),
            "--profile" => {
                mode = Some(match args.next().as_deref() {
                    Some("2d") => Mode::Map,
                    Some("3d") => Mode::Diorama,
                    _ => bail!("expected 2d or 3d"),
                })
            }
            "--project" => {
                file = Some(PathBuf::from(
                    args.next().context("--project needs a file")?,
                ))
            }
            "--snapshot" => {
                snapshot = Some(PathBuf::from(
                    args.next().context("--snapshot needs a file")?,
                ))
            }
            "--connect" => url = Some(args.next().context("--connect needs a backend URL")?),
            "--window-probe" => {
                probe = Some(PathBuf::from(
                    args.next().context("--window-probe needs a PNG path")?,
                ))
            }
            _ => bail!(
                "usage: agf-client [--project FILE] [--profile 2d|3d] [--connect URL | --snapshot FILE] [--window-probe PNG]"
            ),
        }
    }
    if let Some(ui_path) = ui_doc {
        if let Some(base) = url {
            let data = match &file {
                Some(path) => Project::load(path)?,
                None => Project::demo()?,
            };
            let profile = mode.unwrap_or(if data.config["default_profile"] == "3d" {
                Mode::Diorama
            } else {
                Mode::Map
            });
            let name = data.config["backend"]["token_env"]
                .as_str()
                .unwrap_or("AGF_BACKEND_TOKEN");
            let token =
                std::env::var(name).with_context(|| format!("set {name} for the backend"))?;
            return agf_client::live_ui::run_live_ui_window(
                ui_path, ui_theme, data, profile, &base, &token,
            );
        }
        let profile = mode.unwrap_or(Mode::Diorama);
        return agf_client::ui_host::run_window_with_world(
            ui_path,
            ui_theme,
            ui_backdrop,
            file,
            snapshot,
            profile,
            probe,
            world_preset,
            time_of_day,
        );
    }
    anyhow::ensure!(
        url.is_none() || snapshot.is_none(),
        "choose live backend or snapshot"
    );
    if file.is_none()
        && let Some(dir) = std::env::current_exe()?.parent()
    {
        let included = dir.join("content/project.agf.json");
        if dir.join("package.json").is_file() && included.is_file() {
            file = Some(included);
            let initial = dir.join("content/initial-view.json");
            if url.is_none() && snapshot.is_none() && initial.is_file() {
                snapshot = Some(initial)
            }
        }
    }
    let data = match &file {
        Some(path) => Project::load(path)?,
        None => Project::demo()?,
    };
    let mode = mode.unwrap_or(if data.config["default_profile"] == "3d" {
        Mode::Diorama
    } else {
        Mode::Map
    });
    if file.is_some() && url.is_none() && snapshot.is_none() {
        url = Some(
            data.config["backend"]["url"]
                .as_str()
                .context("missing backend URL")?
                .to_owned(),
        );
    }
    let watcher = if watch {
        Some(agf_client::watch::Watch::start(
            file.as_deref().context("--watch requires --project")?,
            &data,
        )?)
    } else {
        None
    };
    let title = data.config["title"].as_str().unwrap().to_owned();
    if let Some(base) = url {
        let name = data.config["backend"]["token_env"]
            .as_str()
            .unwrap_or("AGF_BACKEND_TOKEN");
        let token = std::env::var(name).with_context(|| format!("set {name} for the backend"))?;
        let mut player = live_hall::LiveHall::with_project(data, mode, &base, &token)?;
        player.watch = watcher;
        agf_client::run_configured(&title, player, mode, probe, tick, samples, reference)
    } else {
        let mut player = SnapshotPlayer::load(data, mode, snapshot.as_deref())?;
        player.watch = watcher;
        agf_client::run_configured(&title, player, mode, probe, tick, samples, reference)
    }
}
