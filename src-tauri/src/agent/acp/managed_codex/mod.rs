//! On-demand Codex installation. Only explicit setup downloads files.
//! Normal discovery, quota reads and sessions use the same saved absolute paths.
mod release;
use crate::{agent::childproc, config::ExternalHarnessConfig};
use release::{release, Asset, Payload};
use std::{
    fs::{self, File},
    path::{Component, Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::AsyncWriteExt;

struct Runtime {
    node: PathBuf,
    adapter: PathBuf,
    cli: PathBuf,
}

impl Runtime {
    fn new(dir: &Path) -> Self {
        let exe = std::env::consts::EXE_SUFFIX;
        Self {
            node: dir.join(format!("node{exe}")),
            adapter: dir.join("codex-acp.mjs"),
            cli: dir.join("bin").join(format!("codex{exe}")),
        }
    }

    fn ready(&self) -> bool {
        [&self.node, &self.adapter, &self.cli]
            .iter()
            .all(|p| p.is_file())
    }

    fn config(&self) -> Result<ExternalHarnessConfig, String> {
        let path = |p: &Path| {
            p.to_str()
                .map(str::to_owned)
                .ok_or_else(|| "Codex installation path is not UTF-8".to_owned())
        };
        Ok(ExternalHarnessConfig {
            id: "codex-acp".into(),
            name: "Codex".into(),
            command: path(&self.node)?,
            args: vec![path(&self.adapter)?],
            env: [("CODEX_PATH".into(), path(&self.cli)?)].into(),
            enabled: true,
            auto_approve: false,
            models: Vec::new(),
        })
    }

    async fn run_login(&self, args: &[&str], seconds: u64) -> Result<bool, String> {
        let mut cmd = childproc::command(&self.cli);
        cmd.args(args)
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        tokio::time::timeout(Duration::from_secs(seconds), cmd.status())
            .await
            .map_err(|_| "Codex sign-in timed out. Retry setup.".to_owned())?
            .map(|s| s.success())
            .map_err(|e| format!("Could not start Codex: {e}"))
    }

    async fn logged_in(&self) -> Result<bool, String> {
        self.run_login(&["login", "status"], 15).await
    }
}

fn unpack(asset: Asset, archive: &Path, root: &Path) -> Result<(), String> {
    let open = || File::open(archive).map_err(|e| e.to_string());
    asset.verify(open()?)?;
    let runtime = Runtime::new(root);
    if matches!(asset.payload, Payload::NodeExe) {
        return fs::rename(archive, runtime.node).map_err(|e| e.to_string());
    }
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(open()?));
    for item in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = item.map_err(|e| e.to_string())?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path().map_err(|e| e.to_string())?;
        if !path.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err("Invalid path in Codex runtime archive".into());
        }
        let dest = match asset.payload {
            Payload::NodeTar if path.ends_with("bin/node") => runtime.node.clone(),
            Payload::Adapter if path.as_ref() == Path::new("package/dist/index.js") => {
                runtime.adapter.clone()
            }
            Payload::Codex => {
                // Preserve all executable siblings and resources relative to bin/codex.
                let Ok(vendor) = path.strip_prefix("package/vendor") else {
                    continue;
                };
                let mut parts = vendor.components();
                parts.next();
                let relative = parts.as_path();
                if relative.as_os_str().is_empty() {
                    continue;
                }
                root.join(relative)
            }
            _ => continue,
        };
        fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
        entry.unpack(&dest).map_err(|e| e.to_string())?;
        if !matches!(asset.payload, Payload::Codex) {
            break;
        }
    }
    fs::remove_file(archive).map_err(|e| e.to_string())
}

async fn download(client: &reqwest::Client, asset: &Asset, dest: &Path) -> Result<(), String> {
    let mut response = client
        .get(&asset.url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let mut file = tokio::fs::File::create(dest)
        .await
        .map_err(|e| e.to_string())?;
    let mut remaining = 300 * 1024 * 1024_usize;
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        remaining = remaining
            .checked_sub(chunk.len())
            .ok_or("Download exceeds 300 MiB")?;
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
    }
    file.flush().await.map_err(|e| e.to_string())
}

async fn install(root: &Path, mut progress: impl FnMut(&'static str)) -> Result<Runtime, String> {
    let release = release(std::env::consts::OS, std::env::consts::ARCH)?;
    let dir = root.join(&release.version);
    let runtime = Runtime::new(&dir);
    if runtime.ready() {
        return Ok(runtime);
    }
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let staging = tempfile::tempdir_in(root).map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| e.to_string())?;
    for asset in release.assets {
        let label = asset.label;
        progress(label);
        let archive = staging.path().join("download");
        download(&client, &asset, &archive)
            .await
            .map_err(|e| format!("Could not download {label}: {e}"))?;
        let dest = staging.path().to_owned();
        tokio::task::spawn_blocking(move || unpack(asset, &archive, &dest))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("Could not install {label}: {e}"))?;
    }
    if !Runtime::new(staging.path()).ready() {
        return Err("The downloaded Codex runtime is incomplete".into());
    }
    if dir.exists() && !runtime.ready() {
        // Move an incomplete copy aside before publishing the verified replacement.
        let old = tempfile::tempdir_in(root).map_err(|e| e.to_string())?;
        fs::rename(&dir, old.path().join("incomplete")).map_err(|e| e.to_string())?;
    }
    if let Err(e) = fs::rename(staging.path(), &dir) {
        if !runtime.ready() {
            return Err(e.to_string());
        }
    }
    Ok(runtime)
}

pub(crate) async fn prepare(
    mut progress: impl FnMut(&'static str),
) -> Result<ExternalHarnessConfig, String> {
    static SETUP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = SETUP.lock().await;
    let root = dirs::data_local_dir()
        .ok_or("Cannot locate local app data")?
        .join("archimedes/codex-acp");
    let runtime = install(&root, &mut progress).await?;
    if !runtime.logged_in().await? {
        progress("login");
        if !runtime.run_login(&["login"], 300).await? {
            return Err("Codex sign-in failed. Retry setup to open the browser again.".into());
        }
    }
    runtime.config()
}

#[cfg(test)]
mod tests;
