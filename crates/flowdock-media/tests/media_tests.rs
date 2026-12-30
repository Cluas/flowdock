use async_trait::async_trait;
use flowdock_domain::ORIGINALS_DIR;
use flowdock_media::concat::concat_videos;
use flowdock_media::frame::{extract_last_frame, FrameFormat};
use flowdock_media::logo::{ExternalOrModelLogoEngine, LogoEngine, LogoProcessor};
use flowdock_media::probe::{find_ffmpeg, probe_image, probe_video};
use flowdock_media::{MediaError, Result};
use image::{ImageBuffer, Rgb};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::process::Command;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("flowdock-media-test-{name}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn gen_synthetic_mp4(path: &Path, width: u32, height: u32, duration_sec: f32, color: &str) {
    let ffmpeg = find_ffmpeg().expect("ffmpeg required");
    let out = Command::new(ffmpeg)
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={color}:s={width}x{height}:r=24:d={duration_sec}"),
            "-f",
            "lavfi",
            "-i",
            &format!("anullsrc=channel_layout=stereo:sample_rate=44100:d={duration_sec}"),
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(path)
        .output()
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "ffmpeg failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn test_probe_image() {
    let dir = temp_dir("img");
    let img_path = dir.join("sample.png");
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_pixel(320, 180, Rgb([10, 20, 30]));
    img.save(&img_path).unwrap();

    let meta = probe_image(&img_path).unwrap();
    assert_eq!(meta.width, 320);
    assert_eq!(meta.height, 180);
    assert_eq!(meta.format, "png");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_probe_concat_and_last_frame_real_ffmpeg() {
    if find_ffmpeg().is_err() {
        eprintln!("Skipping ffmpeg test: ffmpeg not found");
        return;
    }

    let dir = temp_dir("ffmpeg");
    let seg1 = dir.join("seg1.mp4");
    let seg2 = dir.join("seg2.mp4");
    let merged = dir.join("merged.mp4");

    gen_synthetic_mp4(&seg1, 160, 120, 1.0, "red").await;
    gen_synthetic_mp4(&seg2, 160, 120, 1.0, "blue").await;

    let m1 = probe_video(&seg1).await.unwrap();
    assert_eq!(m1.width, 160);
    assert_eq!(m1.height, 120);
    assert_eq!(m1.codec, "h264");
    assert!(m1.duration_ms >= 900 && m1.duration_ms <= 1150);

    concat_videos(&[&seg1, &seg2], &merged).await.unwrap();
    assert!(seg1.exists());
    assert!(seg2.exists());
    assert!(merged.exists());

    let mm = probe_video(&merged).await.unwrap();
    assert!(mm.duration_ms >= 1800 && mm.duration_ms <= 2200);

    let jpg_frame = dir.join("last.jpg");
    extract_last_frame(&merged, &jpg_frame, FrameFormat::Jpeg)
        .await
        .unwrap();
    let jpg_meta = probe_image(&jpg_frame).unwrap();
    assert_eq!((jpg_meta.width, jpg_meta.height), (160, 120));
    assert_eq!(jpg_meta.format, "jpeg");

    let png_frame = dir.join("last.png");
    extract_last_frame(&merged, &png_frame, FrameFormat::Png)
        .await
        .unwrap();
    let png_meta = probe_image(&png_frame).unwrap();
    assert_eq!((png_meta.width, png_meta.height), (160, 120));
    assert_eq!(png_meta.format, "png");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_concat_rejects_mismatched_streams_and_cleans_temp() {
    if find_ffmpeg().is_err() {
        return;
    }

    let dir = temp_dir("mismatch");
    let seg1 = dir.join("seg1.mp4");
    let seg2 = dir.join("seg2.mp4");
    let dest = dir.join("out.mp4");

    gen_synthetic_mp4(&seg1, 160, 120, 0.5, "red").await;
    gen_synthetic_mp4(&seg2, 320, 240, 0.5, "blue").await;

    let err = concat_videos(&[&seg1, &seg2], &dest).await.unwrap_err();
    assert!(matches!(err, MediaError::IncompatibleStreams(_)));
    assert!(!dest.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

struct MockLogoEngine {
    clean_bytes: Vec<u8>,
}

#[async_trait]
impl LogoEngine for MockLogoEngine {
    fn is_available(&self) -> bool {
        true
    }

    async fn clean_image(&self, _input_path: &Path, _mime: &str) -> Result<Vec<u8>> {
        Ok(self.clean_bytes.clone())
    }

    async fn clean_video(&self, _input_path: &Path, _bitrate_mbps: f64) -> Result<Vec<u8>> {
        Ok(self.clean_bytes.clone())
    }
}

#[tokio::test]
async fn test_logo_processor_and_stub_engine() {
    let stub = ExternalOrModelLogoEngine::default();
    assert!(!stub.is_available());
    assert!(matches!(
        stub.clean_image(Path::new("nonexistent.png"), "image/png").await,
        Err(MediaError::LogoEngineUnavailable(_))
    ));

    let dir = temp_dir("logo");
    let orig_path = dir.join("image.png");
    let orig_img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_pixel(64, 64, Rgb([0, 0, 0]));
    orig_img.save(&orig_path).unwrap();
    let orig_bytes = std::fs::read(&orig_path).unwrap();

    // Bad dimensions -> rejected, original untouched
    let bad_img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_pixel(32, 32, Rgb([255, 0, 0]));
    let mut bad_buf = std::io::Cursor::new(Vec::new());
    bad_img.write_to(&mut bad_buf, image::ImageFormat::Png).unwrap();
    let proc_bad = LogoProcessor::new(Arc::new(MockLogoEngine {
        clean_bytes: bad_buf.into_inner(),
    }));
    let err = proc_bad.process_image(&orig_path, "image/png").await.unwrap_err();
    assert!(matches!(err, MediaError::LogoVerificationFailed(_)));
    assert_eq!(std::fs::read(&orig_path).unwrap(), orig_bytes);
    assert!(!dir.join(ORIGINALS_DIR).exists());

    // Good dimensions -> swapped, original moved to Originals With Logo
    let good_img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_pixel(64, 64, Rgb([255, 255, 255]));
    let mut good_buf = std::io::Cursor::new(Vec::new());
    good_img.write_to(&mut good_buf, image::ImageFormat::Png).unwrap();
    let good_bytes = good_buf.into_inner();
    let proc_good = LogoProcessor::new(Arc::new(MockLogoEngine {
        clean_bytes: good_bytes.clone(),
    }));
    let res = proc_good.process_image(&orig_path, "image/png").await.unwrap();
    assert!(res.original_backup.starts_with(dir.join(ORIGINALS_DIR)));
    assert_eq!(std::fs::read(&res.original_backup).unwrap(), orig_bytes);
    assert_eq!(std::fs::read(&orig_path).unwrap(), good_bytes);

    let _ = std::fs::remove_dir_all(&dir);
}
