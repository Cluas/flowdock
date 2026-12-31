mod ipc;
#[cfg(target_os = "macos")]
mod mac;

use base64::Engine as _;
use cef::{args::Args, *};
use image::codecs::jpeg::JpegEncoder;
use ipc::{CefBrowserMode, CefControlMode, HostCommand, HostEvent};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static EVENT_SINK: OnceLock<Mutex<Option<UnixStream>>> = OnceLock::new();

fn emit_event(ev: HostEvent) {
    let Ok(line) = serde_json::to_string(&ev) else {
        return;
    };
    if let Some(lock) = EVENT_SINK.get()
        && let Ok(mut guard) = lock.lock()
        && let Some(stream) = guard.as_mut()
    {
        let _ = stream.write_all(line.as_bytes());
        let _ = stream.write_all(b"\n");
        let _ = stream.flush();
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone)]
struct SharedFrameState {
    width: Arc<Mutex<u32>>,
    height: Arc<Mutex<u32>>,
    latest_bgra: Arc<Mutex<Option<(u32, u32, Vec<u8>)>>>,
    last_push: Arc<Mutex<Instant>>,
}

impl SharedFrameState {
    fn new(width: u32, height: u32) -> Self {
        Self {
            width: Arc::new(Mutex::new(width.max(320))),
            height: Arc::new(Mutex::new(height.max(240))),
            latest_bgra: Arc::new(Mutex::new(None)),
            last_push: Arc::new(Mutex::new(Instant::now() - std::time::Duration::from_secs(10))),
        }
    }

    fn encode_jpeg_base64(&self, quality: u8) -> Option<(u32, u32, String)> {
        let guard = self.latest_bgra.lock().ok()?;
        let (w, h, bgra) = guard.as_ref()?;
        if *w == 0 || *h == 0 || bgra.len() < (*w as usize) * (*h as usize) * 4 {
            return None;
        }
        let mut rgb = Vec::with_capacity((*w as usize) * (*h as usize) * 3);
        for px in bgra.chunks_exact(4) {
            rgb.push(px[2]); // R
            rgb.push(px[1]); // G
            rgb.push(px[0]); // B
        }
        let mut out = Vec::new();
        let mut enc = JpegEncoder::new_with_quality(&mut out, quality.clamp(30, 95));
        enc.encode(&rgb, *w, *h, image::ExtendedColorType::Rgb8)
            .ok()?;
        Some((*w, *h, base64::engine::general_purpose::STANDARD.encode(out)))
    }
}

struct ManagedBrowser {
    browser: Browser,
    _mode: CefBrowserMode,
    control_mode: CefControlMode,
    frame: SharedFrameState,
    _devtools_reg: Option<Registration>,
    last_url: String,
    last_title: String,
}

#[derive(Default)]
struct HostState {
    browsers: HashMap<String, ManagedBrowser>,
    shutting_down: bool,
    standalone_url: Option<String>,
}

thread_local! {
    static HOST_STATE: RefCell<HostState> = RefCell::new(HostState::default());
}

pub fn request_shutdown_from_mac() {
    post_ui_command(HostCommand::Shutdown);
}

wrap_task! {
    struct UiCommandTask {
        cmd: Arc<Mutex<Option<HostCommand>>>,
    }

    impl Task {
        fn execute(&self) {
            if let Ok(mut guard) = self.cmd.lock()
                && let Some(cmd) = guard.take()
            {
                handle_ui_command(cmd);
            }
        }
    }
}

fn post_ui_command(cmd: HostCommand) {
    let mut task = UiCommandTask::new(Arc::new(Mutex::new(Some(cmd))));
    let _ = cef::post_task(ThreadId::UI, Some(&mut task));
}

wrap_dev_tools_message_observer! {
    struct FlowDevToolsObserver {
        profile_id: String,
    }

    impl DevToolsMessageObserver {
        fn on_dev_tools_message(
            &self,
            _browser: Option<&mut Browser>,
            message: Option<&[u8]>,
        ) -> ::std::os::raw::c_int {
            if let Some(bytes) = message
                && let Ok(text) = std::str::from_utf8(bytes)
            {
                emit_event(HostEvent::CdpMessage {
                    profile_id: self.profile_id.clone(),
                    payload: text.to_string(),
                });
            }
            1
        }
    }
}

wrap_render_handler! {
    struct FlowRenderHandler {
        profile_id: String,
        frame: SharedFrameState,
    }

    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut Browser>, rect: Option<&mut Rect>) {
            if let Some(rect) = rect {
                let w = *self.frame.width.lock().unwrap();
                let h = *self.frame.height.lock().unwrap();
                rect.x = 0;
                rect.y = 0;
                rect.width = w as i32;
                rect.height = h as i32;
            }
        }

        fn screen_info(
            &self,
            _browser: Option<&mut Browser>,
            screen_info: Option<&mut ScreenInfo>,
        ) -> ::std::os::raw::c_int {
            if let Some(info) = screen_info {
                info.device_scale_factor = 1.0;
                return 1;
            }
            0
        }

        fn on_paint(
            &self,
            _browser: Option<&mut Browser>,
            type_: PaintElementType,
            _dirty_rects: Option<&[Rect]>,
            buffer: *const u8,
            width: ::std::os::raw::c_int,
            height: ::std::os::raw::c_int,
        ) {
            if type_ != PaintElementType::VIEW || buffer.is_null() || width <= 0 || height <= 0 {
                return;
            }
            let len = (width as usize) * (height as usize) * 4;
            // SAFETY: CEF guarantees `buffer` holds `width * height * 4` BGRA bytes for the callback duration.
            let slice = unsafe { std::slice::from_raw_parts(buffer, len) };
            {
                if let Ok(mut guard) = self.frame.latest_bgra.lock() {
                    *guard = Some((width as u32, height as u32, slice.to_vec()));
                }
            }
            // Push throttled live preview frames (~6 fps) so FlowDock Browsers view stays live.
            let should_push = {
                if let Ok(mut last) = self.frame.last_push.lock() {
                    if last.elapsed().as_millis() >= 160 {
                        *last = Instant::now();
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if should_push
                && let Some((w, h, jpeg_base64)) = self.frame.encode_jpeg_base64(70)
            {
                emit_event(HostEvent::Frame {
                    profile_id: self.profile_id.clone(),
                    width: w,
                    height: h,
                    jpeg_base64,
                    at: now_ms(),
                });
            }
        }
    }
}

wrap_life_span_handler! {
    struct FlowLifeSpanHandler {
        profile_id: String,
        mode: CefBrowserMode,
        frame: SharedFrameState,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else { return };
            let browser_id = browser.identifier();
            let reg = browser.host().and_then(|host| {
                let mut obs = FlowDevToolsObserver::new(self.profile_id.clone());
                host.add_dev_tools_message_observer(Some(&mut obs))
            });
            let entry = ManagedBrowser {
                browser: browser.clone(),
                _mode: self.mode,
                control_mode: CefControlMode::AgentManaged,
                frame: self.frame.clone(),
                _devtools_reg: reg,
                last_url: String::new(),
                last_title: String::new(),
            };
            HOST_STATE.with(|s| {
                s.borrow_mut()
                    .browsers
                    .insert(self.profile_id.clone(), entry);
            });
            emit_event(HostEvent::BrowserCreated {
                profile_id: self.profile_id.clone(),
                browser_id,
                mode: self.mode,
            });
        }

        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            let should_quit = HOST_STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.browsers.remove(&self.profile_id);
                (st.shutting_down && st.browsers.is_empty())
                    || (st.standalone_url.is_some() && st.browsers.is_empty())
            });
            emit_event(HostEvent::BrowserClosed {
                profile_id: self.profile_id.clone(),
            });
            if should_quit {
                quit_message_loop();
            }
        }
    }
}

wrap_display_handler! {
    struct FlowDisplayHandler {
        profile_id: String,
    }

    impl DisplayHandler {
        fn on_address_change(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            let url_str = url.map(CefString::to_string).unwrap_or_default();
            let title = HOST_STATE.with(|s| {
                let mut st = s.borrow_mut();
                if let Some(b) = st.browsers.get_mut(&self.profile_id) {
                    b.last_url = url_str.clone();
                    b.last_title.clone()
                } else {
                    String::new()
                }
            });
            emit_event(HostEvent::Navigated {
                profile_id: self.profile_id.clone(),
                url: url_str,
                title,
            });
        }

        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            let title_str = title.map(CefString::to_string).unwrap_or_default();
            let url = HOST_STATE.with(|s| {
                let mut st = s.borrow_mut();
                if let Some(b) = st.browsers.get_mut(&self.profile_id) {
                    b.last_title = title_str.clone();
                    b.last_url.clone()
                } else {
                    String::new()
                }
            });
            emit_event(HostEvent::Navigated {
                profile_id: self.profile_id.clone(),
                url,
                title: title_str,
            });
        }
    }
}

wrap_client! {
    struct FlowClient {
        render_handler: Option<RenderHandler>,
        life_span_handler: LifeSpanHandler,
        display_handler: DisplayHandler,
    }

    impl Client {
        fn render_handler(&self) -> Option<RenderHandler> {
            self.render_handler.clone()
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(self.life_span_handler.clone())
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(self.display_handler.clone())
        }
    }
}

wrap_browser_process_handler! {
    struct FlowBrowserProcessHandler {
        standalone_url: Option<String>,
        root_cache_path: String,
        ipc_socket: Option<PathBuf>,
    }

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            if let Some(sock) = &self.ipc_socket {
                spawn_ipc_server(sock.clone());
            } else {
                emit_event(HostEvent::Ready {
                    version: env!("CARGO_PKG_VERSION").to_string(),
                });
            }
            if let Some(url) = &self.standalone_url {
                let cache = PathBuf::from(&self.root_cache_path)
                    .join("standalone")
                    .to_string_lossy()
                    .to_string();
                create_browser_on_ui(
                    "standalone".to_string(),
                    url.clone(),
                    1280,
                    840,
                    CefBrowserMode::Window,
                    cache,
                    None,
                    None,
                );
            }
        }
    }
}

wrap_app! {
    struct FlowBrowserApp {
        standalone_url: Option<String>,
        root_cache_path: String,
        ipc_socket: Option<PathBuf>,
    }

    impl App {
        fn on_before_command_line_processing(
            &self,
            _process_type: Option<&CefStringUtf16>,
            command_line: Option<&mut CommandLine>,
        ) {
            if let Some(cmd) = command_line {
                cmd.append_switch(Some(&CefString::from("noerrdialogs")));
                cmd.append_switch(Some(&CefString::from("hide-crash-restore-bubble")));
                cmd.append_switch(Some(&CefString::from("disable-features=CalculateNativeWinOcclusion")));
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(FlowBrowserProcessHandler::new(
                self.standalone_url.clone(),
                self.root_cache_path.clone(),
                self.ipc_socket.clone(),
            ))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn create_browser_on_ui(
    profile_id: String,
    url: String,
    width: u32,
    height: u32,
    mode: CefBrowserMode,
    cache_path: String,
    proxy_server: Option<String>,
    accept_language: Option<String>,
) {
    let exists = HOST_STATE.with(|s| s.borrow().browsers.contains_key(&profile_id));
    if exists {
        emit_event(HostEvent::Error {
            profile_id: Some(profile_id),
            message: "Browser already running for profile".into(),
        });
        return;
    }

    let _ = std::fs::create_dir_all(&cache_path);
    let rc_settings = RequestContextSettings {
        cache_path: CefString::from(cache_path.as_str()),
        persist_session_cookies: 1,
        accept_language_list: accept_language
            .as_deref()
            .map(CefString::from)
            .unwrap_or_default(),
        ..Default::default()
    };
    let mut req_ctx = request_context_create_context(Some(&rc_settings), None);

    if let (Some(ctx), Some(proxy)) = (req_ctx.as_mut(), proxy_server.as_deref()) {
        apply_proxy_preference(ctx, proxy);
    }

    let frame = SharedFrameState::new(width, height);
    let render_handler = if mode == CefBrowserMode::Osr {
        Some(FlowRenderHandler::new(profile_id.clone(), frame.clone()))
    } else {
        None
    };
    let life_span_handler = FlowLifeSpanHandler::new(profile_id.clone(), mode, frame);
    let display_handler = FlowDisplayHandler::new(profile_id.clone());
    let mut client = FlowClient::new(render_handler, life_span_handler, display_handler);

    let window_info = match mode {
        CefBrowserMode::Osr => WindowInfo {
            windowless_rendering_enabled: 1,
            runtime_style: RuntimeStyle::ALLOY,
            bounds: Rect {
                x: 0,
                y: 0,
                width: width as i32,
                height: height as i32,
            },
            ..Default::default()
        },
        CefBrowserMode::Window => WindowInfo {
            window_name: CefString::from(format!("FlowDock — {profile_id}").as_str()),
            runtime_style: RuntimeStyle::DEFAULT,
            bounds: Rect {
                x: 80,
                y: 80,
                width: width as i32,
                height: height as i32,
            },
            ..Default::default()
        },
    };

    let browser_settings = BrowserSettings {
        windowless_frame_rate: 30,
        ..Default::default()
    };
    let cef_url = CefString::from(url.as_str());
    let created = browser_host_create_browser(
        Some(&window_info),
        Some(&mut client),
        Some(&cef_url),
        Some(&browser_settings),
        None,
        req_ctx.as_mut(),
    );
    if created == 0 {
        emit_event(HostEvent::Error {
            profile_id: Some(profile_id),
            message: "CEF browser_host_create_browser returned 0".into(),
        });
    }
}

fn apply_proxy_preference(ctx: &mut RequestContext, proxy_addr: &str) {
    let Some(dict) = dictionary_value_create() else {
        return;
    };
    let _ = dict.set_string(Some(&CefString::from("mode")), Some(&CefString::from("fixed_servers")));
    let server = if proxy_addr.contains("://") {
        proxy_addr.to_string()
    } else {
        format!("http://{proxy_addr}")
    };
    let _ = dict.set_string(Some(&CefString::from("server")), Some(&CefString::from(server.as_str())));
    if let Some(mut val) = value_create() {
        let _ = val.set_dictionary(Some(&mut dict.clone()));
        let mut err = CefString::default();
        let _ = ctx.set_preference(Some(&CefString::from("proxy")), Some(&mut val), Some(&mut err));
    }
}

fn handle_ui_command(cmd: HostCommand) {
    match cmd {
        HostCommand::Ping => emit_event(HostEvent::Pong),
        HostCommand::CreateBrowser {
            profile_id,
            url,
            width,
            height,
            mode,
            cache_path,
            proxy_server,
            accept_language,
        } => {
            create_browser_on_ui(
                profile_id,
                url,
                width,
                height,
                mode,
                cache_path,
                proxy_server,
                accept_language,
            );
        }
        HostCommand::CloseBrowser { profile_id } => {
            HOST_STATE.with(|s| {
                if let Some(entry) = s.borrow().browsers.get(&profile_id)
                    && let Some(host) = entry.browser.host()
                {
                    host.close_browser(1);
                }
            });
        }
        HostCommand::Navigate { profile_id, url } => {
            HOST_STATE.with(|s| {
                if let Some(entry) = s.borrow().browsers.get(&profile_id)
                    && let Some(frame) = entry.browser.main_frame()
                {
                    frame.load_url(Some(&CefString::from(url.as_str())));
                }
            });
        }
        HostCommand::Resize {
            profile_id,
            width,
            height,
        } => {
            HOST_STATE.with(|s| {
                if let Some(entry) = s.borrow().browsers.get(&profile_id) {
                    *entry.frame.width.lock().unwrap() = width.max(320);
                    *entry.frame.height.lock().unwrap() = height.max(240);
                    if let Some(host) = entry.browser.host() {
                        host.was_resized();
                    }
                }
            });
        }
        HostCommand::CaptureFrame {
            profile_id,
            quality,
        } => {
            let captured = HOST_STATE.with(|s| {
                s.borrow()
                    .browsers
                    .get(&profile_id)
                    .and_then(|e| e.frame.encode_jpeg_base64(quality))
            });
            if let Some((width, height, jpeg_base64)) = captured {
                emit_event(HostEvent::Frame {
                    profile_id,
                    width,
                    height,
                    jpeg_base64,
                    at: now_ms(),
                });
            }
        }
        HostCommand::SendInput { profile_id, input } => {
            HOST_STATE.with(|s| {
                let st = s.borrow();
                let Some(entry) = st.browsers.get(&profile_id) else {
                    return;
                };
                let Some(host) = entry.browser.host() else {
                    return;
                };
                let w = *entry.frame.width.lock().unwrap() as f64;
                let h = *entry.frame.height.lock().unwrap() as f64;
                forward_live_input(&host, &input, w, h);
            });
        }
        HostCommand::CdpSend {
            profile_id,
            payload,
        } => {
            HOST_STATE.with(|s| {
                let st = s.borrow();
                if let Some(entry) = st.browsers.get(&profile_id)
                    && let Some(host) = entry.browser.host()
                {
                    let ok = host.send_dev_tools_message(Some(payload.as_bytes()));
                    if ok == 0 {
                        emit_event(HostEvent::Error {
                            profile_id: Some(profile_id),
                            message: "CEF send_dev_tools_message failed".into(),
                        });
                    }
                }
            });
        }
        HostCommand::SetControlMode {
            profile_id,
            mode,
            reason,
        } => {
            HOST_STATE.with(|s| {
                if let Some(entry) = s.borrow_mut().browsers.get_mut(&profile_id) {
                    entry.control_mode = mode;
                    if let Some(host) = entry.browser.host() {
                        host.set_focus((mode != CefControlMode::AgentManaged) as i32);
                    }
                }
            });
            emit_event(HostEvent::ControlModeChanged {
                profile_id,
                mode,
                reason,
            });
        }
        HostCommand::Focus { profile_id } => {
            HOST_STATE.with(|s| {
                if let Some(entry) = s.borrow().browsers.get(&profile_id)
                    && let Some(host) = entry.browser.host()
                {
                    host.set_focus(1);
                }
            });
        }
        HostCommand::Shutdown => {
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(3));
                std::process::exit(0);
            });
            let empty = HOST_STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.shutting_down = true;
                let list: Vec<Browser> = st.browsers.values().map(|e| e.browser.clone()).collect();
                for b in list {
                    if let Some(host) = b.host() {
                        host.close_browser(1);
                    }
                }
                st.browsers.is_empty()
            });
            if empty {
                quit_message_loop();
            }
        }
    }
}

fn forward_live_input(host: &BrowserHost, input: &Value, width: f64, height: f64) {
    let kind = input.get("kind").and_then(Value::as_str).unwrap_or("");
    let to_px = |v: f64, dim: f64| -> i32 {
        if v <= 1.0 && v >= 0.0 {
            (v * dim).round() as i32
        } else {
            v.round() as i32
        }
    };
    match kind {
        "mouse" => {
            let x = to_px(input.get("x").and_then(Value::as_f64).unwrap_or(0.0), width);
            let y = to_px(input.get("y").and_then(Value::as_f64).unwrap_or(0.0), height);
            let modifiers = input.get("modifiers").and_then(Value::as_u64).unwrap_or(0) as u32;
            let ev = MouseEvent { x, y, modifiers };
            let action = input.get("action").and_then(Value::as_str).unwrap_or("move");
            let btn = match input.get("button").and_then(Value::as_str).unwrap_or("left") {
                "right" => MouseButtonType::RIGHT,
                "middle" => MouseButtonType::MIDDLE,
                _ => MouseButtonType::LEFT,
            };
            let clicks = input.get("clicks").and_then(Value::as_i64).unwrap_or(1) as i32;
            host.set_focus(1);
            match action {
                "down" => host.send_mouse_click_event(Some(&ev), btn, 0, clicks),
                "up" => host.send_mouse_click_event(Some(&ev), btn, 1, clicks),
                _ => host.send_mouse_move_event(Some(&ev), 0),
            }
        }
        "wheel" => {
            let x = to_px(input.get("x").and_then(Value::as_f64).unwrap_or(0.0), width);
            let y = to_px(input.get("y").and_then(Value::as_f64).unwrap_or(0.0), height);
            let dx = input.get("dx").and_then(Value::as_f64).unwrap_or(0.0).round() as i32;
            let dy = input.get("dy").and_then(Value::as_f64).unwrap_or(0.0).round() as i32;
            let modifiers = input.get("modifiers").and_then(Value::as_u64).unwrap_or(0) as u32;
            let ev = MouseEvent { x, y, modifiers };
            host.send_mouse_wheel_event(Some(&ev), dx, dy);
        }
        "text" => {
            if let Some(text) = input.get("text").and_then(Value::as_str) {
                host.set_focus(1);
                let s = CefString::from(text);
                host.ime_commit_text(Some(&s), None, 0);
            }
        }
        "key" => {
            let key = input.get("key").and_then(Value::as_str).unwrap_or("");
            let modifiers = input.get("modifiers").and_then(Value::as_u64).unwrap_or(0) as u32;
            let vk = match key {
                "Enter" => 13,
                "Backspace" => 8,
                "Tab" => 9,
                "Escape" => 27,
                "Delete" => 46,
                "ArrowLeft" => 37,
                "ArrowUp" => 38,
                "ArrowRight" => 39,
                "ArrowDown" => 40,
                _ => key.bytes().next().unwrap_or(0) as i32,
            };
            host.set_focus(1);
            let down = KeyEvent {
                type_: KeyEventType::RAWKEYDOWN,
                modifiers,
                windows_key_code: vk,
                ..Default::default()
            };
            host.send_key_event(Some(&down));
            if key == "Enter" {
                let ch = KeyEvent {
                    type_: KeyEventType::CHAR,
                    modifiers,
                    windows_key_code: 13,
                    character: 13,
                    unmodified_character: 13,
                    ..Default::default()
                };
                host.send_key_event(Some(&ch));
            }
            let up = KeyEvent {
                type_: KeyEventType::KEYUP,
                modifiers,
                windows_key_code: vk,
                ..Default::default()
            };
            host.send_key_event(Some(&up));
        }
        _ => {}
    }
}

fn spawn_ipc_server(socket_path: PathBuf) {
    let _ = std::fs::remove_file(&socket_path);
    if let Some(parent) = socket_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let listener = match UnixListener::bind(&socket_path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("flowdock-browser: failed to bind {}: {e}", socket_path.display());
            return;
        }
    };
    let _ = EVENT_SINK.set(Mutex::new(None));
    std::thread::spawn(move || {
        for incoming in listener.incoming() {
            let Ok(stream) = incoming else { continue };
            let Ok(writer) = stream.try_clone() else {
                continue;
            };
            if let Some(lock) = EVENT_SINK.get()
                && let Ok(mut guard) = lock.lock()
            {
                *guard = Some(writer);
            }
            emit_event(HostEvent::Ready {
                version: env!("CARGO_PKG_VERSION").to_string(),
            });
            let reader = BufReader::new(stream);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match serde_json::from_str::<HostCommand>(trimmed) {
                    Ok(cmd) => post_ui_command(cmd),
                    Err(e) => emit_event(HostEvent::Error {
                        profile_id: None,
                        message: format!("Invalid IPC command: {e}"),
                    }),
                }
            }
        }
    });
}

fn main() {
    #[cfg(target_os = "macos")]
    let _loader = {
        let loader = library_loader::LibraryLoader::new(&std::env::current_exe().unwrap(), false);
        assert!(loader.load(), "failed to load CEF framework");
        loader
    };

    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);

    #[cfg(target_os = "macos")]
    mac::setup_application();

    let args = Args::new();
    let Some(cmd_line) = args.as_cmd_line() else {
        eprintln!("Failed to parse CEF command line");
        std::process::exit(1);
    };

    let switch_type = CefString::from("type");
    let is_browser_process = cmd_line.has_switch(Some(&switch_type)) != 1;
    let ret = execute_process(Some(args.as_main_args()), None::<&mut App>, std::ptr::null_mut());
    if !is_browser_process {
        std::process::exit(ret.max(0));
    }
    if ret >= 0 {
        std::process::exit(ret);
    }

    let ipc_socket = CefString::from(&cmd_line.switch_value(Some(&CefString::from("ipc-socket"))))
        .to_string();
    let root_cache =
        CefString::from(&cmd_line.switch_value(Some(&CefString::from("root-cache-path"))))
            .to_string();
    let standalone_url = {
        let u = CefString::from(&cmd_line.switch_value(Some(&CefString::from("url")))).to_string();
        if !u.is_empty() {
            Some(u)
        } else if ipc_socket.is_empty() {
            Some("https://flow.google.com/".to_string())
        } else {
            None
        }
    };

    let ipc_socket_path = if !ipc_socket.is_empty() {
        Some(PathBuf::from(ipc_socket))
    } else {
        None
    };

    HOST_STATE.with(|s| {
        s.borrow_mut().standalone_url = standalone_url.clone();
    });

    let root_cache_path = if root_cache.is_empty() {
        std::env::temp_dir()
            .join("flowdock-cef-root")
            .to_string_lossy()
            .to_string()
    } else {
        root_cache
    };
    let _ = std::fs::create_dir_all(&root_cache_path);

    let mut app = FlowBrowserApp::new(standalone_url, root_cache_path.clone(), ipc_socket_path);

    let mut settings = Settings {
        no_sandbox: !cfg!(feature = "sandbox") as _,
        windowless_rendering_enabled: 1,
        root_cache_path: CefString::from(root_cache_path.as_str()),
        persist_session_cookies: 1,
        ..Default::default()
    };

    // When FlowDockBrowser.app is nested inside FlowDock.app/Contents/Helpers/,
    // Chromium's OuterBundlePath() walks up to the outermost .app (FlowDock.app)
    // unless main_bundle_path and framework_dir_path point to FlowDockBrowser.app explicitly.
    #[cfg(target_os = "macos")]
    if let Ok(exe) = std::env::current_exe()
        && let Some(bundle_root) = exe.parent().and_then(|p| p.parent()).and_then(|p| p.parent())
        && bundle_root.extension().is_some_and(|ext| ext == "app")
    {
        let fw_dir = bundle_root
            .join("Contents")
            .join("Frameworks")
            .join("Chromium Embedded Framework.framework");
        if fw_dir.exists() {
            settings.main_bundle_path = CefString::from(bundle_root.to_string_lossy().as_ref());
            settings.framework_dir_path = CefString::from(fw_dir.to_string_lossy().as_ref());
        }
    }

    assert_eq!(
        initialize(
            Some(args.as_main_args()),
            Some(&settings),
            Some(&mut app),
            std::ptr::null_mut(),
        ),
        1,
        "CEF initialize failed"
    );

    #[cfg(target_os = "macos")]
    let _delegate = mac::setup_app_delegate();

    run_message_loop();
    shutdown();
}
