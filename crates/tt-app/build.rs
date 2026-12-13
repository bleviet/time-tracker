//! Embeds the Windows manifest, compiles the `.slint` files, and draws the tray icon variants
//! as raw RGBA so the app decodes no image before its tray icon shows.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    // Common Controls v6 is required: without it the exe fails at load with
    // "TaskDialogIndirect not found" once the tray crates are linked.
    if env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest::embed_manifest(embed_manifest::new_manifest("TimeTracker"))
            .expect("embed the Windows manifest");
        windows_resources();
    }
    println!("cargo:rerun-if-changed=build.rs");

    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("compile the .slint files");

    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set"));
    for size in [32, 64] {
        let source = format!("assets/icon-{size}.png");
        println!("cargo:rerun-if-changed={source}");
        let (rgba, width) = decode(Path::new(&source));
        assert_eq!(width, size, "{source} is {width} px wide");
        for (variant, pixels) in [
            ("running", rgba.clone()),
            ("idle", grey(&rgba)),
            ("paused", badge(&grey(&rgba), size)),
        ] {
            fs::write(out.join(format!("tray-{variant}-{size}.rgba")), pixels)
                .expect("write a tray icon");
        }
    }
}

/// The exe icon (Explorer, Start menu shortcut, Apps settings) and the version info in its
/// Properties dialog. Only the `tt-app` binary gets them.
fn windows_resources() {
    let icon = "../../packaging/icons/icon.ico";
    println!("cargo:rerun-if-changed={icon}");
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon)
        .set("ProductName", "Time Tracker")
        .set("FileDescription", "Time Tracker")
        .set("InternalName", "tt-app")
        .set("OriginalFilename", "tt-app.exe")
        .set("LegalCopyright", "Copyright (c) 2026 bleviet, MIT License");
    res.compile_for("tt-app")
        .expect("compile the Windows resources (icon, version info)");
}

/// RGBA, 8 bits per channel, and the width of the square image.
fn decode(path: &Path) -> (Vec<u8>, u32) {
    let file = fs::File::open(path).expect("open the icon");
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().expect("read the icon header");
    let mut buf = vec![0; reader.output_buffer_size().expect("icon fits in memory")];
    let info = reader.next_frame(&mut buf).expect("decode the icon");
    assert_eq!(info.color_type, png::ColorType::Rgba, "{path:?} has alpha");
    buf.truncate(info.buffer_size());
    (buf, info.width)
}

/// The icon without color: not tracking.
fn grey(rgba: &[u8]) -> Vec<u8> {
    rgba.chunks_exact(4)
        .flat_map(|p| {
            let luma =
                (0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])) as u8;
            // Lift the dark gradient so the grey icon reads on dark taskbars too.
            let lifted = 96 + luma / 2;
            [lifted, lifted, lifted, p[3]]
        })
        .collect()
}

/// An amber dot with a white ring in the lower right corner: paused while the screen is locked.
fn badge(rgba: &[u8], size: u32) -> Vec<u8> {
    let mut out = rgba.to_vec();
    let s = size as f32;
    let (cx, cy, r) = (s * 0.72, s * 0.72, s * 0.22);
    let ring = s / 16.0;
    for y in 0..size {
        for x in 0..size {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let i = ((y * size + x) * 4) as usize;
            blend(
                &mut out[i..i + 4],
                [255, 255, 255],
                (r + ring + 0.5 - d).clamp(0.0, 1.0),
            );
            blend(
                &mut out[i..i + 4],
                [245, 158, 11],
                (r + 0.5 - d).clamp(0.0, 1.0),
            );
        }
    }
    out
}

fn blend(pixel: &mut [u8], color: [u8; 3], coverage: f32) {
    if coverage <= 0.0 {
        return;
    }
    let alpha = f32::from(pixel[3]) / 255.0;
    let out_alpha = coverage + alpha * (1.0 - coverage);
    for c in 0..3 {
        let under = f32::from(pixel[c]) * alpha * (1.0 - coverage);
        pixel[c] = ((f32::from(color[c]) * coverage + under) / out_alpha).round() as u8;
    }
    pixel[3] = (out_alpha * 255.0).round() as u8;
}
