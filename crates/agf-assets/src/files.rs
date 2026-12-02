use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
};

pub(crate) fn relative(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && !name.contains(['\\', ':', '\0', '\n', '\r'])
            && name
                .split('/')
                .all(|p| !p.is_empty() && p != "." && p != "..")
            && Path::new(name)
                .components()
                .all(|p| matches!(p, Component::Normal(_))),
        "invalid relative path {name}"
    );
    Ok(())
}

/// Content keys use slash-separated UTF-8 on every operating system.
pub(crate) fn child(owner: &str, dep: &str) -> Result<String> {
    relative(dep)?;
    if owner.is_empty() {
        return Ok(dep.into());
    }
    relative(owner)?;
    Ok(owner
        .rsplit_once('/')
        .map_or_else(|| dep.to_owned(), |(dir, _)| format!("{dir}/{dep}")))
}
pub(crate) fn destination(root: &Path, name: &str) -> Result<PathBuf> {
    relative(name)?;
    let path = Path::new(name);
    let mut dir = root.to_owned();
    for part in path.parent().context("missing parent")?.components() {
        dir.push(part.as_os_str());
        if !dir.exists() {
            fs::create_dir(&dir)?;
        }
        dir = dir.canonicalize()?;
        ensure!(
            dir.starts_with(root) && dir.is_dir(),
            "destination outside project"
        );
    }
    let dest = dir.join(path.file_name().context("missing filename")?);
    ensure!(!dest.is_symlink(), "destination must not be a symlink");
    Ok(dest)
}
pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("missing output parent")?)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
pub(crate) fn lock(root: &Path) -> Result<fs::File> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(destination(root, ".agf/write.lock")?)?;
    file.lock()?;
    Ok(file)
}
pub(crate) fn json(value: &serde_json::Value) -> Result<Vec<u8>> {
    let mut data = serde_json::to_vec_pretty(value)?;
    data.push(b'\n');
    Ok(data)
}
