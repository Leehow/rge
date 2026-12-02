use anyhow::{Context, Result};
use serde_json::Value;

pub(crate) fn frame<'a>(
    image: &'a Value,
    state: &Value,
    time_ms: f64,
) -> Result<(Option<&'a Value>, f64)> {
    let Some(frames) = image["frames"].as_array() else {
        return Ok((None, f64::INFINITY));
    };
    let Some(alias) = state["clip"].as_str() else {
        return Ok((frames.first(), f64::INFINITY));
    };
    let ids = image["clips"][alias]["frame_ids"]
        .as_array()
        .context("unknown sprite clip")?;
    let mut sequence = Vec::with_capacity(ids.len());
    let mut total = 0.;
    for id in ids {
        let f = frames
            .iter()
            .find(|f| f["id"] == *id)
            .context("unknown sprite frame")?;
        total += f["duration_ms"].as_u64().unwrap() as f64;
        sequence.push((total, f));
    }
    let speed = state["speed"].as_f64().unwrap_or(1.);
    let absolute = time_ms * speed;
    if state["loop"] == false && absolute >= total {
        return Ok((sequence.last().map(|(_, f)| *f), f64::INFINITY));
    }
    let within = absolute % total;
    let (end, f) = sequence
        .into_iter()
        .find(|(end, _)| within < *end)
        .context("empty sprite clip")?;
    Ok((Some(f), time_ms + (end - within) / speed))
}
