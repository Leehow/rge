//! `rge-ui-preview` — render a `.ui.json` on the CPU and score it with the kit design lint.
//!
//! ```text
//! rge-ui-preview screen.ui.json --out shot.png [--sizes 1280x720,1920x1080] [--scale 1]
//!                [--theme file.theme.json] [--viewport-image map.png] [--review review.json]
//!                [--compare reference.png]   # reference left, render right: list differences, then fix
//! ```
//! Extra fonts: set `RGE_UI_FONT_DIRS=/path/to/fonts`.

use anyhow::{Context, Result, bail};
use rge_ui_raster::{Pixmap, RasterOptions, contact_sheet, render, side_by_side};
use std::path::PathBuf;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut ui: Option<PathBuf> = None;
    let mut out = PathBuf::from("ui-preview.png");
    let mut sizes = vec![[1280.0_f32, 720.0_f32]];
    let mut scale = 1.0_f32;
    let mut theme: Option<PathBuf> = None;
    let mut review: Option<PathBuf> = None;
    let mut compare: Option<PathBuf> = None;
    let mut opts = RasterOptions::default();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => out = args.next().context("--out needs a path")?.into(),
            "--scale" => scale = args.next().context("--scale")?.parse()?,
            "--theme" => theme = Some(args.next().context("--theme")?.into()),
            "--review" => review = Some(args.next().context("--review")?.into()),
            "--compare" => compare = Some(args.next().context("--compare")?.into()),
            "--viewport-image" => opts.viewport_image = Some(args.next().context("--viewport-image")?.into()),
            "--sizes" => {
                sizes = args
                    .next()
                    .context("--sizes")?
                    .split(',')
                    .map(|s| {
                        let (w, h) = s.split_once('x').context("size must be WxH")?;
                        Ok([w.trim().parse()?, h.trim().parse()?])
                    })
                    .collect::<Result<Vec<_>>>()?;
            }
            "-h" | "--help" => {
                println!("rge-ui-preview <ui.json> [--out png] [--sizes WxH,..] [--scale f] [--theme path] [--viewport-image png] [--review json] [--compare ref.png]");
                return Ok(());
            }
            other if ui.is_none() && !other.starts_with("--") => ui = Some(other.into()),
            other => bail!("unknown argument {other}"),
        }
    }
    let ui = ui.context("missing UI document path")?;
    let mut engine = rge_ui::UiEngine::load_files(&ui, theme.as_deref())?;
    let mut shots = Vec::new();
    let mut reports = Vec::new();
    for s in &sizes {
        shots.push(render(&mut engine, *s, scale, &opts)?);
        let (diags, score) = engine.review(*s, scale);
        reports.push(serde_json::json!({ "size": s, "score": score, "diagnostics": diags }));
    }
    let img = if shots.len() == 1 {
        shots.pop().unwrap()
    } else {
        contact_sheet(&shots, 16, rge_ui::Color::rgba(0.15, 0.15, 0.15, 1.)).context("contact sheet")?
    };
    let img = match &compare {
        Some(r) => {
            let reference = Pixmap::load_png(r).with_context(|| format!("read {}", r.display()))?;
            side_by_side(&reference, &img, 16, rge_ui::Color::rgba(0.15, 0.15, 0.15, 1.)).context("compare sheet")?
        }
        None => img,
    };
    img.save_png(&out).with_context(|| format!("write {}", out.display()))?;
    // Concrete fixes for the first size, so an agent can act without opening the JSON.
    if let Some(fixes) = reports.first().and_then(|r| r["score"]["fixes"].as_array()) {
        for f in fixes {
            eprintln!("fix: {}", f.as_str().unwrap_or_default());
        }
    }
    let summary: Vec<_> = reports
        .iter()
        .map(|r| serde_json::json!({ "size": r["size"], "score": r["score"]["score"], "pass": r["score"]["pass"],
            "errors": r["score"]["errors"], "warnings": r["score"]["warnings"] }))
        .collect();
    println!("{}", serde_json::to_string(&summary)?);
    if let Some(p) = review {
        std::fs::write(&p, serde_json::to_string_pretty(&reports)?)?;
    }
    Ok(())
}
