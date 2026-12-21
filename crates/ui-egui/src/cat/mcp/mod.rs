//! AI 에이전트 연동(MCP): 설정, 클라이언트 등록, `cat.*` 명령.
//!
//! MCP 서버 자체는 원본의 `photocraft-automation` 이다. 포크는 세 가지를 더한다.
//! - 앱 바이너리가 `--mcp` 로 서버가 된다 (`apps/photocraft/src/cat_mcp.rs`): 앱이 떠 있으면
//!   그 앱에 브리지로 붙고, 아니면 같은 프로세스에 창 없는 앱을 띄운다 ([`windowless`]).
//! - 앱은 시작할 때 루프백 컨트롤 포트를 열어 둔다 ([`McpSettings`]). 토큰 파일을 읽을 수 있는
//!   같은 사용자 프로세스만 붙을 수 있다.
//! - CAT 기능을 `cat.*` 명령으로 노출한다 ([`commands`]).

pub mod commands;
#[cfg(not(target_arch = "wasm32"))]
pub mod setup;
#[cfg(not(target_arch = "wasm32"))]
pub mod windowless;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::store;

/// 설정 파일 (`<설정 폴더>/cat/mcp.json`)
const SETTINGS_FILE: &str = "mcp.json";
/// 컨트롤 토큰 파일 (`<설정 폴더>/cat/` 아래). 앱이 만들고 `--mcp` 서버가 읽는다.
const TOKEN_FILE: &str = "mcp-control.token";
/// 앱이 기본으로 여는 루프백 포트
pub const DEFAULT_PORT: u16 = 47826;

/// 에이전트 연동 설정. 앱과 `--mcp` 서버가 같은 파일을 읽는다.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct McpSettings {
    /// 앱 시작 시 컨트롤 포트를 연다 (Preferences › Integrations › Allow Agent Control 이 꺼져 있으면 열지 않는다)
    pub enabled: bool,
    pub port: u16,
    /// 에이전트가 읽고 쓸 수 있는 폴더 (하나)
    pub work_folder: Option<PathBuf>,
    /// 에이전트가 읽기만 할 수 있는 폴더
    pub read_folders: Vec<PathBuf>,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self { enabled: true, port: DEFAULT_PORT, work_folder: None, read_folders: Vec::new() }
    }
}

impl McpSettings {
    pub fn load(data_dir: Option<&Path>) -> Self {
        store::load_json(data_dir, SETTINGS_FILE)
    }

    pub fn save(&self, data_dir: Option<&Path>) -> Result<(), String> {
        store::save_json(data_dir, SETTINGS_FILE, self)
    }

    /// 읽기 허용 폴더 (작업 폴더가 먼저). 지금 없는 폴더는 뺀다: 원본 워크스페이스는 없는 루트를 오류로 본다.
    pub fn read_roots(&self) -> Vec<PathBuf> {
        self.work_folder.iter().chain(&self.read_folders).filter(|p| p.is_dir()).cloned().collect()
    }

    /// 쓰기 허용 폴더 (지금 있을 때만)
    pub fn write_root(&self) -> Option<PathBuf> {
        self.work_folder.clone().filter(|p| p.is_dir())
    }
}

/// 컨트롤 토큰 파일 경로
pub fn token_path(data_dir: &Path) -> PathBuf {
    data_dir.join(TOKEN_FILE)
}

/// `path` 가 `roots` 중 하나의 안에 있으면 심볼릭 링크와 `..` 을 푼 경로를 돌려준다.
/// 아직 없는 파일은 부모 폴더를 풀어 검사한다 (새로 만들 출력 파일).
pub fn resolve_under(path: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let resolved = match path.canonicalize() {
        Ok(p) => p,
        Err(_) => path.parent()?.canonicalize().ok()?.join(path.file_name()?),
    };
    roots.iter().filter_map(|r| r.canonicalize().ok()).any(|r| resolved.starts_with(r)).then_some(resolved)
}
