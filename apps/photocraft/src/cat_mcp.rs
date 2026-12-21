//! CAT 포크: 에이전트 연동(MCP).
//!
//! - `PhotoCraft --mcp`: 이 바이너리가 stdio MCP 서버가 된다 (창을 띄우지 않는다). 앱이 떠 있으면
//!   그 앱의 컨트롤 포트에 브리지로 붙어 열린 문서를 다루고, 아니면 이 프로세스 안에 창 없는 앱을 띄운다
//!   (어느 쪽이든 엔진 명령과 `cat.*` 명령이 동작한다).
//!   AI 클라이언트 설정에는 이 한 줄만 등록한다 (`cat::mcp::setup`).
//! - [`default_control`]: `--control` 없이 시작한 앱이 여는 기본 컨트롤 포트. 토큰 파일
//!   (`<설정 폴더>/cat/mcp-control.token`)을 읽을 수 있는 프로세스만 인증을 통과한다.

use std::ffi::OsString;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use photocraft_automation::workspace::AuthorizedWorkspace;
use photocraft_automation::{AutomationError, PhotocraftMcp, security};
use photocraft_ui_egui::cat::mcp::{McpSettings, setup::SERVER_ARG, token_path};

/// 창 없는 앱이 돌려주는 문서 미리보기의 긴 변 (MCP 서버가 요청한 크기로 다시 줄인다)
const PREVIEW_MAX_SIDE: u32 = 2048;

fn data_dir() -> Option<PathBuf> {
    crate::services::config_dir().map(|dir| dir.join("cat"))
}

fn workspace(settings: &McpSettings) -> Result<AuthorizedWorkspace, AutomationError> {
    let read = settings.read_roots();
    AuthorizedWorkspace::with_read_roots(read.iter().map(PathBuf::as_path), settings.write_root().as_deref())
}

/// 첫 인자가 `--mcp` 면 MCP 서버로 돌고 종료 코드를 돌려준다. 아니면 None (평소대로 앱 시작).
pub fn run_if_requested(mut args: impl Iterator<Item = OsString>) -> Option<i32> {
    if args.next()? != SERVER_ARG {
        return None;
    }
    Some(match serve() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("photocat mcp: {e}");
            1
        }
    })
}

fn serve() -> Result<(), AutomationError> {
    let dir = data_dir();
    let settings = McpSettings::load(dir.as_deref());
    let server = match dir.as_deref().and_then(|dir| running_app(dir, settings.port)) {
        Some((addr, token_file)) => {
            eprintln!("photocat mcp: bridging to the running PhotoCAT on {addr}");
            PhotocraftMcp::bridge(&addr.to_string(), &security::client_token(None, Some(&token_file))?)?
        }
        None => {
            eprintln!("photocat mcp: PhotoCAT is not running; running it without a window (previews show the document)");
            let (addr, token) = windowless_app(workspace(&settings)?, dir)?;
            PhotocraftMcp::bridge(&addr.to_string(), &token)?
        }
    };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| AutomationError::Io(e.to_string()))?;
    runtime.block_on(server.serve_stdio())
}

/// 이 프로세스 안에 창 없는 앱을 띄우고 그 컨트롤 주소와 토큰을 돌려준다. 떠 있는 앱에 붙을 때와
/// 같은 프로토콜이라 MCP 도구와 `cat.*` 명령이 그대로 동작한다. 포트는 OS 가 고르고 토큰은 메모리에만 있다.
fn windowless_app(workspace: AuthorizedWorkspace, data_dir: Option<PathBuf>) -> Result<(SocketAddr, String), AutomationError> {
    let io = |e: std::io::Error| AutomationError::Io(e.to_string());
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(io)?;
    let addr = listener.local_addr().map_err(io)?;
    let token = security::server_token(None, None)?;
    let requests = crate::control_server::start(listener, token.clone(), egui::Context::default());
    // 앱 상태는 스레드를 옮길 수 없어서 요청을 처리할 스레드에서 만든다.
    std::thread::Builder::new()
        .name("photocat-windowless".into())
        .spawn(move || {
            if let Some(dir) = data_dir {
                photocraft_ui_egui::cat::set_data_dir(dir);
            }
            let mut app = photocraft_ui_egui::PhotocraftApp::new(photocraft_engine::Session::new(), crate::services::native(Some(workspace)));
            let render = |doc: &photocraft_doc::Document| {
                photocraft_automation::files::render_png_with_warnings(doc, PREVIEW_MAX_SIDE, None).map(|(png, _)| png).map_err(|e| e.to_string())
            };
            photocraft_ui_egui::cat::mcp::windowless::serve(&mut app, &requests, &render);
        })
        .map_err(io)?;
    Ok((addr, token))
}

/// 떠 있는 앱의 컨트롤 주소와 토큰 파일. 포트의 주인이 다른 프로세스여도 인증이 걸러 낸다.
fn running_app(dir: &Path, port: u16) -> Option<(SocketAddr, PathBuf)> {
    let token_file = token_path(dir);
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    (token_file.is_file() && TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok()).then_some((addr, token_file))
}

/// `--control` 없이 시작한 앱의 기본 컨트롤 서버: 리스너, 토큰, 허용 폴더.
/// 설정에서 껐거나, 포트를 다른 인스턴스가 쓰고 있거나, 준비에 실패하면 None (앱은 그대로 뜬다).
pub fn default_control(launch_roots: &photocraft_automation::args::AutomationArgs) -> Option<(TcpListener, String, AuthorizedWorkspace)> {
    let dir = data_dir()?;
    let settings = McpSettings::load(Some(&dir));
    if !settings.enabled {
        return None;
    }
    let ready = || -> Result<_, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, settings.port)).map_err(|e| format!("port {}: {e}", settings.port))?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let token = security::server_token(None, Some(&token_path(&dir))).map_err(|e| e.to_string())?;
        // 실행 인자로 준 루트가 있으면 그것이 우선한다.
        let explicit = !launch_roots.automation_read_root.is_empty() || launch_roots.automation_write_root.is_some();
        let workspace = if explicit { launch_roots.workspace() } else { workspace(&settings) }.map_err(|e| e.to_string())?;
        Ok((listener, token, workspace))
    };
    ready().inspect_err(|e| log::warn!("CAT MCP: 에이전트 연동 포트를 열지 못했습니다: {e}")).ok()
}
