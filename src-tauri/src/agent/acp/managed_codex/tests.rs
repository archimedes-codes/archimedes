use super::*;

#[test]
fn all_desktop_architectures_have_verified_assets() {
    for os in ["linux", "macos", "windows"] {
        for arch in ["x86_64", "aarch64"] {
            let release = release(os, arch).unwrap();
            assert_eq!(release.assets.len(), 3);
            assert!(release
                .assets
                .iter()
                .all(|asset| asset.url.starts_with("https://")));
            for asset in release.assets {
                assert!(asset.verify(&b"corrupt"[..]).is_err());
            }
        }
    }
    assert!(release("linux", "x86").is_err());
}

#[test]
fn incomplete_runtime_is_never_ready() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(temp.path());
    assert!(!runtime.ready());
    std::fs::write(&runtime.node, "node").unwrap();
    std::fs::write(&runtime.adapter, "adapter").unwrap();
    assert!(!runtime.ready());
}

#[tokio::test]
#[ignore = "downloads the pinned desktop runtime and needs an existing Codex login"]
async fn managed_codex_real_download_and_discovery() {
    let temp = tempfile::tempdir().unwrap();
    let mut events = Vec::new();
    let runtime = install(temp.path(), |event| events.push(event))
        .await
        .unwrap();
    assert!(runtime.ready());
    assert!(!events.is_empty());
    install(temp.path(), |_| panic!("cache hit must not download"))
        .await
        .unwrap();
    assert!(runtime.logged_in().await.unwrap());
    let mut harness = runtime.config().unwrap();
    harness
        .env
        .insert("PATH".into(), temp.path().to_string_lossy().into_owned());
    let models = super::super::discovery::probe_acp_harness(&harness)
        .await
        .unwrap();
    assert!(!models.is_empty());
    let usage = super::super::usage::fetch_acp_usage(&harness)
        .await
        .unwrap();
    assert!(!usage.groups.is_empty());
}
