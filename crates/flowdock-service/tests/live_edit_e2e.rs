use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use flowdock_chrome::{
    build_chrome_args, locate_chrome, ChromeLaunchSpec, ChromeSession, ChromeSessionOptions,
    TabControl,
};
use flowdock_domain::{
    FlowKind, FlowRefs, JobMode, JobSpec, JobStage, UpscaleSource,
};
use flowdock_flow::{
    download_signed, DownloadOptions, DownloadResult, DriverAsset, DriverHooks, DriverJob,
    FlowDriver, FlowError, GateResult, ProjectPlan,
};

struct LiveTestHooks {
    out_dir: PathBuf,
    prefix: String,
    refs: Mutex<Option<FlowRefs>>,
    downloads: Mutex<Vec<(u32, String, PathBuf, u64)>>,
}

#[async_trait]
impl DriverHooks for LiveTestHooks {
    fn stage(&self, stage: JobStage, note: Option<&str>) {
        eprintln!("[live-e2e] stage={stage:?} note={note:?}");
    }
    fn project_ready(&self, id: &str, is_store: bool, created: bool, title: Option<&str>) {
        eprintln!("[live-e2e] project_ready id={id} store={is_store} created={created} title={title:?}");
    }
    fn project_broken(&self, id: &str) {
        eprintln!("[live-e2e] project_broken id={id}");
    }
    fn character_created(&self, _: &str, _: &str, _: &str) {}
    fn character_built(&self, _: &str, _: &str, _: &str) {}
    fn character_failed(&self, _: &str, _: &str) {}
    fn credits(&self, n: i64) {
        eprintln!("[live-e2e] credits={n}");
    }
    fn pressing(&self, price: i64) {
        eprintln!("[live-e2e] pressing price={price}");
    }
    fn submitted(&self, refs: &FlowRefs, credits_after: Option<i64>) {
        eprintln!("[live-e2e] submitted refs={refs:?} credits_after={credits_after:?}");
        *self.refs.lock().unwrap() = Some(refs.clone());
    }
    fn output(&self, index: u32, media_id: &str, result: &DownloadResult) {
        eprintln!(
            "[live-e2e] output idx={index} media_id={media_id} file={} bytes={}",
            result.file.display(),
            result.bytes
        );
        self.downloads.lock().unwrap().push((
            index,
            media_id.to_string(),
            result.file.clone(),
            result.bytes,
        ));
    }
    fn check_price(
        &self,
        live: Option<i64>,
        estimate: i64,
        fixed: Option<(i64, &str)>,
    ) -> GateResult {
        let price = live.or_else(|| fixed.map(|(p, _)| p)).unwrap_or(estimate);
        eprintln!("[live-e2e] check_price live={live:?} est={estimate} fixed={fixed:?} -> {price}");
        if price > 60 {
            return GateResult::Denied {
                code: "over_cap",
                message: format!("Price {price} exceeds test safety cap 60"),
            };
        }
        GateResult::Ok { price }
    }
    fn asset(&self, _token: &str) -> Option<DriverAsset> {
        None
    }
    fn dest_base(&self, index: u32) -> PathBuf {
        self.out_dir.join(format!("{}-{index}", self.prefix))
    }
    async fn download(&self, url: &str, dest_base: &PathBuf) -> Result<DownloadResult, FlowError> {
        download_signed(
            url,
            dest_base,
            DownloadOptions {
                proxy_port: None,
                timeout_ms: 120_000,
                max_bytes: 512 * 1024 * 1024,
            },
        )
        .await
        .map_err(FlowError::from)
    }
}

async fn run_live_spec(prefix: &str, spec: JobSpec) -> (FlowRefs, Vec<(u32, String, PathBuf, u64)>) {
    let home = std::env::var("HOME").expect("HOME");
    let profile_dir = PathBuf::from(&home)
        .join("Library/Application Support/FlowDock/profiles/5308d316-d0ae-4f6b-a7d0-0f1430bdd185");
    assert!(profile_dir.exists(), "TestWorker profile dir missing");

    let out_dir = PathBuf::from(
        std::env::var("FLOWDOCK_E2E_OUT")
            .unwrap_or_else(|_| "/tmp/flowdock-edit-e2e".to_string()),
    );
    std::fs::create_dir_all(&out_dir).unwrap();

    let chrome = locate_chrome(None).path.expect("Chrome not found");
    let args = build_chrome_args(&ChromeLaunchSpec {
        user_data_dir: profile_dir,
        proxy_server: None,
        start_url: "about:blank".into(),
        window_size: Some((1440, 960)),
        lang: None,
        window_position: None,
        control: true,
        headless: true,
        window_name: Some("FlowDockLiveE2E".into()),
    })
    .unwrap();

    let mut session = ChromeSession::new(ChromeSessionOptions {
        chrome_path: chrome.into(),
        args,
        start_timeout_ms: 25_000,
        emulation: None,
        initial_url: Some("https://flow.google.com/".into()),
        env: None,
    });
    session.start().await.expect("start Chrome");

    let tab_ch = session
        .work_tab(|u| u.starts_with("https://flow.google.com"), "https://flow.google.com/")
        .await
        .expect("work tab");
    let tab = Arc::new(TabControl::new(tab_ch));

    let hooks = Arc::new(LiveTestHooks {
        out_dir: out_dir.clone(),
        prefix: prefix.to_string(),
        refs: Mutex::new(None),
        downloads: Mutex::new(Vec::new()),
    });

    let project_plan = match &spec.source {
        Some(s) => ProjectPlan::Source {
            project_id: s.project_id.clone(),
        },
        None => ProjectPlan::Work {
            use_id: Some("bbb306a9-cbc5-458e-b461-478b3e513f7f".into()),
            title: "FlowDock E2E".into(),
        },
    };

    let driver = FlowDriver::new(
        tab,
        DriverJob {
            id: format!("e2e-{prefix}"),
            spec,
            flow: None,
            saved: HashSet::new(),
        },
        project_plan,
        None,
        "FlowDock Characters".into(),
        vec![],
        out_dir.join("uploads"),
        true,
        hooks.clone(),
    );

    let res = driver.run().await;
    let _ = session.stop(5000).await;
    res.expect("driver.run failed");

    let refs = hooks.refs.lock().unwrap().clone().expect("refs missing");
    let downloads = hooks.downloads.lock().unwrap().clone();
    assert!(!downloads.is_empty(), "No outputs downloaded");
    for (_, _, p, bytes) in &downloads {
        assert!(p.is_file() && *bytes > 1024, "Downloaded file invalid: {p:?} ({bytes}B)");
    }
    (refs, downloads)
}

#[tokio::test]
#[ignore]
async fn live_e2e_image_edit() {
    let spec = JobSpec {
        mode: JobMode::ImageEdit,
        prompt: "Add warm golden sunset glow behind the snowy mountains and soft pink clouds".into(),
        model: "nano-banana-2.1".into(),
        aspect: "16:9".into(),
        count: 1,
        resolution: None,
        duration_sec: None,
        start_image: None,
        end_image: None,
        ref_images: None,
        characters: None,
        source: Some(UpscaleSource {
            job_id: "68de2a71-7640-4346-a1fa-133195367ebf".into(),
            index: 0,
            media_id: "cf53a9c6-9f04-49f8-8741-beff4ba38ad9".into(),
            item_id: "64c8b272-7f11-487f-899e-4975a7dee305".into(),
            project_id: "bbb306a9-cbc5-458e-b461-478b3e513f7f".into(),
            scene_id: None,
        }),
        upscale_to: None,
        edit_video: None,
        thinking_level: None,
        image_upscale_to: None,
        transparent_bg: None,
        segment_edit: None,
    };
    let (refs, downloads) = run_live_spec("img-edit", spec).await;
    eprintln!("IMAGE EDIT PASSED: refs={refs:?} downloads={downloads:?}");
    assert_eq!(flowdock_domain::kind_of(JobMode::ImageEdit), FlowKind::Image);
}

#[tokio::test]
#[ignore]
async fn live_e2e_video_edit() {
    let spec = JobSpec {
        mode: JobMode::VideoEdit,
        prompt: "Transform the forest into a snowy winter morning with gentle falling snow".into(),
        model: "omni-1.2-flash".into(),
        aspect: "16:9".into(),
        count: 1,
        resolution: Some("720p".into()),
        duration_sec: Some(8),
        start_image: None,
        end_image: None,
        ref_images: None,
        characters: None,
        source: Some(UpscaleSource {
            job_id: "64e25021-c367-452b-9a08-1bc6030f7651".into(),
            index: 0,
            media_id: "c050d69f-03a6-4ebc-9bd3-0af1c1be67f0".into(),
            item_id: "4fe82a10-55a7-4462-a139-eb9b97c1d4d4".into(),
            project_id: "bbb306a9-cbc5-458e-b461-478b3e513f7f".into(),
            scene_id: None,
        }),
        upscale_to: None,
        edit_video: None,
        thinking_level: None,
        image_upscale_to: None,
        transparent_bg: None,
        segment_edit: None,
    };
    let (refs, downloads) = run_live_spec("vid-edit", spec).await;
    eprintln!("VIDEO EDIT PASSED: refs={refs:?} downloads={downloads:?}");
}

#[tokio::test]
#[ignore]
async fn live_e2e_video_extend() {
    let spec = JobSpec {
        mode: JobMode::VideoExtend,
        prompt: "The camera rises smoothly above the sunlit mist revealing distant snow-capped peaks".into(),
        model: "omni-1.2-flash".into(),
        aspect: "16:9".into(),
        count: 1,
        resolution: Some("720p".into()),
        duration_sec: Some(4),
        start_image: None,
        end_image: None,
        ref_images: None,
        characters: None,
        source: Some(UpscaleSource {
            job_id: "64e25021-c367-452b-9a08-1bc6030f7651".into(),
            index: 0,
            media_id: "c050d69f-03a6-4ebc-9bd3-0af1c1be67f0".into(),
            item_id: "4fe82a10-55a7-4462-a139-eb9b97c1d4d4".into(),
            project_id: "bbb306a9-cbc5-458e-b461-478b3e513f7f".into(),
            scene_id: None,
        }),
        upscale_to: None,
        edit_video: None,
        thinking_level: None,
        image_upscale_to: None,
        transparent_bg: None,
        segment_edit: None,
    };
    let (refs, downloads) = run_live_spec("vid-extend", spec).await;
    eprintln!("VIDEO EXTEND PASSED: refs={refs:?} downloads={downloads:?}");
}
