use crate::commands::files::{
    inspect_attached_file, inspect_file, AttachedFileKind, INLINE_TEXT_MAX_BYTES,
    PREVIEW_TEXT_MAX_BYTES,
};

#[tokio::test]
async fn inspect_attached_file_inlines_small_utf8_text_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("schema.sql");
    std::fs::write(&path, "CREATE TABLE users (id INT);\n").unwrap();

    let info = inspect_attached_file(path.to_string_lossy().into())
        .await
        .unwrap()
        .expect("regular text file should return Some");

    assert_eq!(info.name, "schema.sql");
    assert_eq!(info.kind, AttachedFileKind::Text);
    assert_eq!(info.mime_type, "application/sql");
    assert_eq!(info.size_bytes, 29);
    assert!(!info.truncated);
    assert_eq!(
        info.text_content.as_deref(),
        Some("CREATE TABLE users (id INT);\n")
    );
}

#[tokio::test]
async fn inspect_attached_file_truncates_large_utf8_text_files_to_bounded_preview() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let line = "2026-12-29 INFO request handled ok\n";
    let repeated = line.repeat((INLINE_TEXT_MAX_BYTES / line.len()) + 50);
    std::fs::write(&path, &repeated).unwrap();

    let info = inspect_attached_file(path.to_string_lossy().into())
        .await
        .unwrap()
        .expect("large text file should return Some");

    assert_eq!(info.kind, AttachedFileKind::Text);
    assert_eq!(info.size_bytes, repeated.len() as u64);
    assert!(info.truncated);
    let preview = info.text_content.expect("preview should be present");
    assert!(!preview.is_empty());
    assert!(preview.len() <= PREVIEW_TEXT_MAX_BYTES);
    assert!(preview.starts_with("2026-12-29 INFO"));
}

#[tokio::test]
async fn inspect_attached_file_handles_multibyte_utf8_across_truncation_cap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unicode.txt");
    // 3-byte UTF-8 character repeated well past INLINE_TEXT_MAX_BYTES so the
    // 32 KiB slice boundary lands mid-character.
    let content = "é".repeat(INLINE_TEXT_MAX_BYTES);
    std::fs::write(&path, &content).unwrap();

    let info = inspect_file(&path).unwrap().unwrap();
    assert_eq!(info.kind, AttachedFileKind::Text);
    assert!(info.truncated);
    let preview = info.text_content.expect("preview should be valid UTF-8");
    assert!(preview.len() <= PREVIEW_TEXT_MAX_BYTES);
    assert!(preview.chars().all(|c| c == 'é'));
}

#[tokio::test]
async fn inspect_attached_file_classifies_pdf_and_nul_bytes_as_binary() {
    let dir = tempfile::tempdir().unwrap();

    let pdf_path = dir.path().join("report.pdf");
    std::fs::write(&pdf_path, b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n").unwrap();
    let pdf = inspect_file(&pdf_path).unwrap().unwrap();
    assert_eq!(pdf.kind, AttachedFileKind::Binary);
    assert_eq!(pdf.mime_type, "application/pdf");
    assert!(pdf.text_content.is_none());
    assert!(!pdf.truncated);

    let bin_path = dir.path().join("blob.dat");
    std::fs::write(&bin_path, b"hello\x00world").unwrap();
    let bin = inspect_file(&bin_path).unwrap().unwrap();
    assert_eq!(bin.kind, AttachedFileKind::Binary);
    assert!(bin.text_content.is_none());
}

#[tokio::test]
async fn inspect_attached_file_classifies_supported_images_and_svgs_distinctly() {
    let dir = tempfile::tempdir().unwrap();

    let png_path = dir.path().join("shot.png");
    std::fs::write(&png_path, [0x89, 0x50, 0x4e, 0x47, 1, 2, 3]).unwrap();
    let png = inspect_file(&png_path).unwrap().unwrap();
    assert_eq!(png.kind, AttachedFileKind::Image);
    assert_eq!(png.mime_type, "image/png");
    assert!(png.text_content.is_none());

    let svg_path = dir.path().join("icon.svg");
    std::fs::write(&svg_path, "<svg><circle r=\"4\"/></svg>").unwrap();
    let svg = inspect_file(&svg_path).unwrap().unwrap();
    assert_eq!(svg.kind, AttachedFileKind::Text);
    assert_eq!(svg.mime_type, "image/svg+xml");
    assert_eq!(
        svg.text_content.as_deref(),
        Some("<svg><circle r=\"4\"/></svg>")
    );
}

#[tokio::test]
async fn inspect_attached_file_returns_none_for_directory_and_errors_on_missing() {
    let dir = tempfile::tempdir().unwrap();
    assert!(inspect_file(dir.path()).unwrap().is_none());

    let missing = dir.path().join("does-not-exist.txt");
    assert!(inspect_file(&missing).is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn inspect_attached_file_does_not_block_on_fifo() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("pipe.txt");
    let c_path = std::ffi::CString::new(fifo.to_string_lossy().as_bytes()).unwrap();
    let rc = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
    assert_eq!(rc, 0);

    let res = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        inspect_attached_file(fifo.to_string_lossy().into()),
    )
    .await
    .expect("must not block on FIFO")
    .unwrap();
    assert!(res.is_none());
}
