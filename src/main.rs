#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analytics;
mod backend;
mod demo;
mod desktop;
mod hub;
mod model;
mod storage;
mod ui;
mod updates;

use anyhow::{Context, Result};
use eframe::egui;
use std::path::{Path, PathBuf};

fn main() {
    if let Err(error) = run() {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let [flag, path] = args.as_slice()
        && flag == "--create-shortcut"
    {
        return desktop::create_shortcut(Path::new(path));
    }
    let demo = args.iter().any(|arg| arg == "--demo");
    let demo_page = args
        .windows(2)
        .find(|pair| pair[0] == "--demo-page")
        .and_then(|pair| pair[1].to_str())
        .unwrap_or("")
        .to_owned();
    let screenshot = demo
        .then(|| {
            args.windows(2)
                .find(|pair| pair[0] == "--screenshot")
                .map(|pair| PathBuf::from(&pair[1]))
        })
        .flatten();
    let destination = args
        .first()
        .and_then(|argument| desktop::Destination::parse(argument));
    let _instance = if demo {
        None
    } else {
        let Some(instance) = desktop::single_instance(destination)? else {
            return Ok(());
        };
        Some(instance)
    };
    let store = if demo {
        None
    } else {
        Some(storage::Store::windows()?)
    };
    let logo = image::load_from_memory(include_bytes!("../build/app-icon-v2.png"))?;
    let image = logo.thumbnail(96, 96).to_rgba8();
    let icon = egui::IconData {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    };
    let preview = egui::ColorImage::from_rgba_unmultiplied(
        [icon.width as usize, icon.height as usize],
        &icon.rgba,
    );
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1330.0, 840.0])
            .with_min_inner_size([980.0, 650.0])
            .with_icon(icon),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        desktop::NAME,
        options,
        Box::new(move |cc| {
            Ok(Box::new(ui::Desk::new(
                cc,
                store,
                preview,
                &demo_page,
                screenshot,
                destination,
            )?))
        }),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
    .context("Could not open HF Access Desk")
}
