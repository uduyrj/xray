//! xray — local size X-Ray for Docker images and compiled binaries.

mod app;
mod binary_analyzer;
mod demo;
mod detail;
mod docker;
mod fmt;
mod image_analyzer;
mod model;
mod ui;
mod worker;

use std::path::PathBuf;
use std::time::Duration;

use clap::{Parser, Subcommand};
use ratatui::crossterm::event::{self, Event, KeyEventKind};

use crate::app::{App, StartMode};

#[derive(Parser)]
#[command(
    name = "xray",
    version,
    about = "Local X-Ray for Docker images and compiled binaries"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Browse local Docker images (default when no subcommand is given)
    Images,
    /// Analyze a Docker image by name/id (via the Docker daemon) or a saved tar archive
    Image {
        /// Image name/id, or path to a `docker save` / OCI tar file
        target: String,
    },
    /// Analyze an ELF, PE or Mach-O binary
    Binary {
        /// Path to the binary
        path: PathBuf,
    },
    /// Show built-in demo data (no Docker needed)
    Demo,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let mode = match cli.command {
        None | Some(Command::Images) => StartMode::Images,
        Some(Command::Image { target }) => StartMode::Image(target),
        Some(Command::Binary { path }) => StartMode::Binary(path),
        Some(Command::Demo) => StartMode::Demo,
    };

    let mut app = App::new(mode);
    let mut terminal = ratatui::init();
    let result = run(&mut terminal, &mut app);
    ratatui::restore();
    result
}

fn run(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> anyhow::Result<()> {
    loop {
        app.poll();
        terminal.draw(|frame| ui::render(frame, app))?;
        if app.should_quit {
            return Ok(());
        }
        if event::poll(Duration::from_millis(80))? {
            if let Event::Key(key) = event::read()? {
                // On Windows both Press and Release arrive; act on Press only.
                if key.kind == KeyEventKind::Press {
                    app.on_key(key);
                }
            }
        }
    }
}
