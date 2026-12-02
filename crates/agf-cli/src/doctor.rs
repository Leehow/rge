use anyhow::Result;
use serde_json::{Value, json};
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};
fn version(program: &str) -> Option<String> {
    // Capability discovery must never provision an absent toolchain.
    let mut child = Command::new(program)
        .arg("--version")
        .env("RUSTUP_AUTO_INSTALL", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let o = child.wait_with_output().ok()?;
    if !o.status.success() {
        return None;
    }
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .next()
        .map(str::to_owned)
}
pub fn report() -> Result<Value> {
    let p = agf_assets::Project::demo()?;
    #[cfg(feature = "graphics")]
    let gpu = match agf_client::capture::probe() {
        Ok(info) => info,
        Err(e) => json!({"available":false,"reason":format!("{e:#}")}),
    };
    #[cfg(not(feature = "graphics"))]
    let gpu = json!({"available":false,"reason":"CPU-only tool build"});
    let fonts: Value = serde_json::from_str(include_str!("../../../assets/fonts/manifest.json"))?;
    Ok(
        json!({"platform":format!("{}-{}",std::env::consts::OS,std::env::consts::ARCH),"rustc":version("rustc"),"cargo":version("cargo"),"blender":version("blender"),
        "bundled_font":fonts,"cpu_core":p.config["kind"]=="project","gpu":gpu,"window":"not_probed","os_ime":"manual"}),
    )
}
