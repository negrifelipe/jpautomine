#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod components;
mod fonts;
mod preview_media;
mod state;
mod views;

use anyhow::Result;
use eframe::egui;
use jpautomine_core::config::Config;

use crate::app::JpAutoMineApp;
use crate::state::AppState;

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let config = Config::load_default()?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 740.0])
            .with_min_inner_size([860.0, 580.0]),
        ..Default::default()
    };

    eframe::run_native(
        "jpautomine",
        options,
        Box::new(move |cc| {
            fonts::configure_fonts_and_style(&cc.egui_ctx);
            Ok(Box::new(JpAutoMineApp::new(AppState::new(config))))
        }),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {e}"))?;

    Ok(())
}
