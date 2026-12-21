//! MCP 클라이언트 등록: 각 AI 클라이언트의 설정 파일에 PhotoCAT 서버 항목을 넣고 뺀다.
//!
//! **남의 앱 설정 파일을 고치는 코드다.** 다음을 지킨다.
//! - 쓰기 전 `<파일>.photocatbak` 에 직전 상태를 남긴다
//! - 같은 이름 항목이 있으면 갱신한다 (중복 생성하지 않는다)
//! - 우리 항목 외에는 건드리지 않는다: JSON 은 키 순서를 지키는 [`Json`], TOML 은 `toml_edit` (주석·서식 보존)
//!
//! 새 클라이언트는 [`CLIENTS`] 에 한 줄, [`config_path`] 에 경로 한 줄.

use std::path::{Path, PathBuf};

use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::cat::store::write_atomic;

/// 등록되는 MCP 서버 이름
pub const SERVER_NAME: &str = "photocat";
/// 앱 바이너리를 MCP 서버로 띄우는 인자
pub const SERVER_ARG: &str = "--mcp";

/// 설정 파일 형식
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConfigFormat {
    /// `{"mcpServers": {"<이름>": {command, args}}}`
    Json,
    /// `[mcp_servers.<이름>]`
    Toml,
}

/// 지원 클라이언트
pub struct McpClient {
    pub id: &'static str,
    pub label: &'static str,
    pub format: ConfigFormat,
}

pub const CLIENTS: &[McpClient] = &[
    McpClient { id: "claude-code", label: "Claude Code", format: ConfigFormat::Json },
    McpClient { id: "codex-cli", label: "Codex CLI", format: ConfigFormat::Toml },
    McpClient { id: "antigravity", label: "Antigravity", format: ConfigFormat::Json },
    McpClient { id: "gemini-cli", label: "Gemini CLI", format: ConfigFormat::Json },
    McpClient { id: "claude-desktop", label: "Claude Desktop", format: ConfigFormat::Json },
    McpClient { id: "cursor", label: "Cursor", format: ConfigFormat::Json },
];

/// 클라이언트 설정 파일 경로 (`home` = 사용자 홈)
pub fn config_path(id: &str, home: &Path) -> Option<PathBuf> {
    Some(match id {
        "claude-code" => home.join(".claude.json"),
        "codex-cli" => home.join(".codex").join("config.toml"),
        "antigravity" => home.join(".gemini").join("config").join("mcp_config.json"),
        "gemini-cli" => home.join(".gemini").join("settings.json"),
        "claude-desktop" => {
            let base = if cfg!(target_os = "macos") {
                home.join("Library").join("Application Support")
            } else if cfg!(target_os = "windows") {
                std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData").join("Roaming"))
            } else {
                home.join(".config")
            };
            base.join("Claude").join("claude_desktop_config.json")
        }
        "cursor" => home.join(".cursor").join("mcp.json"),
        _ => return None,
    })
}

/// 등록 상태
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistrationState {
    NotRegistered,
    /// 등록돼 있고 실행 경로도 지금 앱과 같다
    Registered,
    /// 등록돼 있으나 실행 경로가 다르다 (앱을 옮겼거나 개발 빌드로 등록함)
    Outdated,
}

#[derive(Clone, Debug)]
pub struct ClientStatus {
    pub id: &'static str,
    pub label: &'static str,
    pub config_path: PathBuf,
    pub state: RegistrationState,
}

/// 모든 클라이언트의 등록 상태. `command` 는 지금 앱의 실행 파일.
pub fn client_statuses(home: &Path, command: &Path) -> Vec<ClientStatus> {
    CLIENTS
        .iter()
        .filter_map(|client| {
            let config_path = config_path(client.id, home)?;
            let state = match registered_command(client.format, &config_path) {
                None => RegistrationState::NotRegistered,
                Some(c) if Path::new(&c) == command => RegistrationState::Registered,
                Some(_) => RegistrationState::Outdated,
            };
            Some(ClientStatus { id: client.id, label: client.label, config_path, state })
        })
        .collect()
}

/// 설정 파일에 적힌 우리 항목의 실행 경로 (없거나 못 읽으면 None)
fn registered_command(format: ConfigFormat, path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    match format {
        ConfigFormat::Json => {
            let root: Json = serde_json::from_str(&text).ok()?;
            Some(root.get("mcpServers")?.get(SERVER_NAME)?.get("command")?.as_str()?.to_string())
        }
        ConfigFormat::Toml => {
            let doc: toml_edit::DocumentMut = text.parse().ok()?;
            Some(doc.get("mcp_servers")?.get(SERVER_NAME)?.get("command")?.as_str()?.to_string())
        }
    }
}

fn client(id: &str) -> Result<&'static McpClient, String> {
    CLIENTS.iter().find(|c| c.id == id).ok_or_else(|| format!("알 수 없는 MCP 클라이언트: {id}"))
}

/// 클라이언트 설정에 PhotoCAT 서버를 등록한다 (이미 있으면 갱신).
pub fn register(id: &str, home: &Path, command: &Path) -> Result<PathBuf, String> {
    let client = client(id)?;
    let path = config_path(id, home).ok_or("설정 파일 경로를 알 수 없습니다.")?;
    register_at(&path, client.format, command)?;
    Ok(path)
}

/// 등록 해제. 항목이 없으면 그대로 성공.
pub fn unregister(id: &str, home: &Path) -> Result<PathBuf, String> {
    let client = client(id)?;
    let path = config_path(id, home).ok_or("설정 파일 경로를 알 수 없습니다.")?;
    unregister_at(&path, client.format)?;
    Ok(path)
}

pub fn register_at(path: &Path, format: ConfigFormat, command: &Path) -> Result<(), String> {
    let original = read_existing(path)?;
    let updated = match format {
        ConfigFormat::Json => json_with_entry(original.as_deref(), command, path)?,
        ConfigFormat::Toml => toml_with_entry(original.as_deref(), command, path)?,
    };
    write_with_backup(path, original.as_deref(), &updated)
}

pub fn unregister_at(path: &Path, format: ConfigFormat) -> Result<(), String> {
    let Some(original) = read_existing(path)? else { return Ok(()) };
    let updated = match format {
        ConfigFormat::Json => {
            let mut root: Json = serde_json::from_str(&original).map_err(|e| parse_error(path, e))?;
            if let Some(Json::Object(servers)) = root.get_mut("mcpServers") {
                servers.retain(|(k, _)| k != SERVER_NAME);
            }
            to_json_text(&root)?
        }
        ConfigFormat::Toml => {
            let mut doc: toml_edit::DocumentMut = original.parse().map_err(|e| parse_error(path, e))?;
            if let Some(servers) = doc.get_mut("mcp_servers").and_then(|m| m.as_table_like_mut()) {
                servers.remove(SERVER_NAME);
            }
            doc.to_string()
        }
    };
    if updated == original {
        return Ok(());
    }
    write_with_backup(path, Some(&original), &updated)
}

/// 수동 등록용 설정 조각 (파일에 쓸 때와 같은 직렬화기: TOML 의 백슬래시 경로가 깨지지 않는다)
pub fn config_snippet(id: &str, command: &Path) -> Result<String, String> {
    match client(id)?.format {
        ConfigFormat::Json => json_with_entry(None, command, Path::new("snippet")),
        ConfigFormat::Toml => toml_with_entry(None, command, Path::new("snippet")),
    }
}

fn parse_error(path: &Path, e: impl std::fmt::Display) -> String {
    format!("{} 을(를) 해석하지 못했습니다: {e}", path.display())
}

fn read_existing(path: &Path) -> Result<Option<String>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    std::fs::read_to_string(path).map(Some).map_err(|e| format!("{} 을(를) 읽지 못했습니다: {e}", path.display()))
}

/// 직전 상태를 백업하고 쓴다. 설정 파일이 심볼릭 링크면 링크가 가리키는 파일을 바꾼다.
fn write_with_backup(path: &Path, original: Option<&str>, updated: &str) -> Result<(), String> {
    let target = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if let Some(original) = original {
        let mut name = target.file_name().unwrap_or_default().to_os_string();
        name.push(".photocatbak");
        write_atomic(&target.with_file_name(name), original.as_bytes())?;
    }
    write_atomic(&target, updated.as_bytes())
}

fn to_json_text(value: &Json) -> Result<String, String> {
    serde_json::to_string_pretty(value).map(|s| s + "\n").map_err(|e| e.to_string())
}

fn json_with_entry(original: Option<&str>, command: &Path, path: &Path) -> Result<String, String> {
    let mut root: Json = match original {
        Some(text) if !text.trim().is_empty() => serde_json::from_str(text).map_err(|e| parse_error(path, e))?,
        _ => Json::Object(Vec::new()),
    };
    let Json::Object(top) = &mut root else { return Err(format!("{} 의 최상위가 객체가 아닙니다.", path.display())) };
    let entry = Json::Object(vec![
        ("command".into(), Json::String(command.display().to_string())),
        ("args".into(), Json::Array(vec![Json::String(SERVER_ARG.into())])),
    ]);
    let servers = match top.iter().position(|(k, _)| k == "mcpServers") {
        Some(i) => top.get_mut(i).map(|(_, v)| v),
        None => {
            top.push(("mcpServers".into(), Json::Object(Vec::new())));
            top.last_mut().map(|(_, v)| v)
        }
    };
    let Some(Json::Object(servers)) = servers else { return Err(format!("{} 의 mcpServers 가 객체가 아닙니다.", path.display())) };
    match servers.iter_mut().find(|(k, _)| k == SERVER_NAME) {
        Some((_, v)) => *v = entry,
        None => servers.push((SERVER_NAME.into(), entry)),
    }
    to_json_text(&root)
}

fn toml_with_entry(original: Option<&str>, command: &Path, path: &Path) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = original.unwrap_or_default().parse().map_err(|e| parse_error(path, e))?;
    if doc.get("mcp_servers").is_none() {
        let mut servers = toml_edit::Table::new();
        // [mcp_servers] 헤더 없이 [mcp_servers.photocat] 만 쓴다
        servers.set_implicit(true);
        doc.insert("mcp_servers", toml_edit::Item::Table(servers));
    }
    let servers =
        doc.get_mut("mcp_servers").and_then(|m| m.as_table_like_mut()).ok_or_else(|| format!("{} 의 mcp_servers 가 테이블이 아닙니다.", path.display()))?;
    let mut entry = toml_edit::Table::new();
    entry.insert("command", toml_edit::value(command.display().to_string()));
    let mut args = toml_edit::Array::new();
    args.push(SERVER_ARG);
    entry.insert("args", toml_edit::value(args));
    servers.insert(SERVER_NAME, toml_edit::Item::Table(entry));
    Ok(doc.to_string())
}

/// 키 순서를 지키는 JSON 값. `serde_json::Value` 는 (preserve_order 없이) 키를 정렬해서,
/// 남의 설정 파일을 다시 쓰면 순서가 전부 바뀐다.
#[derive(Clone, Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(serde_json::Number),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(o) => o.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn get_mut(&mut self, key: &str) -> Option<&mut Json> {
        match self {
            Json::Object(o) => o.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }
}

impl Serialize for Json {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Json::Null => s.serialize_unit(),
            Json::Bool(b) => s.serialize_bool(*b),
            Json::Number(n) => n.serialize(s),
            Json::String(v) => s.serialize_str(v),
            Json::Array(a) => {
                let mut seq = s.serialize_seq(Some(a.len()))?;
                for v in a {
                    seq.serialize_element(v)?;
                }
                seq.end()
            }
            Json::Object(o) => {
                let mut map = s.serialize_map(Some(o.len()))?;
                for (k, v) in o {
                    map.serialize_entry(k, v)?;
                }
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Json;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("JSON")
            }
            fn visit_unit<E>(self) -> Result<Json, E> {
                Ok(Json::Null)
            }
            fn visit_bool<E>(self, v: bool) -> Result<Json, E> {
                Ok(Json::Bool(v))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Json, E> {
                Ok(Json::Number(v.into()))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Json, E> {
                Ok(Json::Number(v.into()))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Json, E> {
                Ok(serde_json::Number::from_f64(v).map_or(Json::Null, Json::Number))
            }
            fn visit_str<E>(self, v: &str) -> Result<Json, E> {
                Ok(Json::String(v.to_string()))
            }
            fn visit_string<E>(self, v: String) -> Result<Json, E> {
                Ok(Json::String(v))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
                let mut out = Vec::new();
                while let Some(v) = seq.next_element()? {
                    out.push(v);
                }
                Ok(Json::Array(out))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
                let mut out = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    out.push(entry);
                }
                Ok(Json::Object(out))
            }
        }
        d.deserialize_any(V)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bin(dir: &Path) -> PathBuf {
        dir.join("PhotoCAT.app/Contents/MacOS/PhotoCraft")
    }

    #[test]
    fn json_registration_keeps_other_keys_servers_and_key_order() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("claude.json");
        let original = r#"{"zeta":42,"mcpServers":{"blender":{"command":"/usr/bin/blender-mcp"}},"alpha":{"b":1,"a":2.5}}"#;
        std::fs::write(&cfg, original).unwrap();
        let bin = bin(dir.path());

        register_at(&cfg, ConfigFormat::Json, &bin).unwrap();

        let text = std::fs::read_to_string(&cfg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["zeta"], 42);
        assert_eq!(v["alpha"]["a"], 2.5);
        assert_eq!(v["mcpServers"]["blender"]["command"], "/usr/bin/blender-mcp");
        assert_eq!(v["mcpServers"][SERVER_NAME]["command"], bin.display().to_string());
        assert_eq!(v["mcpServers"][SERVER_NAME]["args"], serde_json::json!(["--mcp"]));
        // 키 순서 보존: zeta → mcpServers → alpha, b → a
        let pos = |needle: &str| text.find(needle).unwrap();
        assert!(pos("\"zeta\"") < pos("\"mcpServers\"") && pos("\"mcpServers\"") < pos("\"alpha\""));
        assert!(pos("\"b\"") < pos("\"a\""));
        assert_eq!(std::fs::read_to_string(dir.path().join("claude.json.photocatbak")).unwrap(), original, "백업은 변경 직전 상태");
    }

    #[test]
    fn repeated_registration_updates_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("sub/mcp.json");
        register_at(&cfg, ConfigFormat::Json, Path::new("/old/PhotoCraft")).unwrap();
        register_at(&cfg, ConfigFormat::Json, Path::new("/new/PhotoCraft")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(v["mcpServers"].as_object().unwrap().len(), 1);
        assert_eq!(v["mcpServers"][SERVER_NAME]["command"], "/new/PhotoCraft");
    }

    #[test]
    fn toml_registration_keeps_comments_and_other_sections() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.toml");
        std::fs::write(&cfg, "# 사용자 주석\nmodel = \"gpt-5\"\n\n[mcp_servers.unityMCP]\ncommand = \"uv\"\n").unwrap();

        register_at(&cfg, ConfigFormat::Toml, &bin(dir.path())).unwrap();
        let text = std::fs::read_to_string(&cfg).unwrap();
        assert!(text.contains("# 사용자 주석") && text.contains("model = \"gpt-5\"") && text.contains("[mcp_servers.unityMCP]"));
        assert!(text.contains("[mcp_servers.photocat]") && text.contains("args = [\"--mcp\"]"));
        assert_eq!(registered_command(ConfigFormat::Toml, &cfg), Some(bin(dir.path()).display().to_string()));

        unregister_at(&cfg, ConfigFormat::Toml).unwrap();
        let text = std::fs::read_to_string(&cfg).unwrap();
        assert!(text.contains("[mcp_servers.unityMCP]") && !text.contains("photocat"));
    }

    #[test]
    fn toml_registration_into_an_empty_file_writes_only_our_table() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.toml");
        register_at(&cfg, ConfigFormat::Toml, Path::new("/x/PhotoCraft")).unwrap();
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), "[mcp_servers.photocat]\ncommand = \"/x/PhotoCraft\"\nargs = [\"--mcp\"]\n");
    }

    #[test]
    fn unregister_removes_only_our_json_entry_and_leaves_a_missing_file_alone() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("mcp.json");
        unregister_at(&cfg, ConfigFormat::Json).unwrap();
        assert!(!cfg.exists());
        std::fs::write(&cfg, r#"{"mcpServers":{"other":{"command":"x"}}}"#).unwrap();
        register_at(&cfg, ConfigFormat::Json, Path::new("/x/PhotoCraft")).unwrap();
        unregister_at(&cfg, ConfigFormat::Json).unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(v, serde_json::json!({"mcpServers":{"other":{"command":"x"}}}));
    }

    #[test]
    fn a_broken_config_is_an_error_and_is_left_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("mcp.json");
        std::fs::write(&cfg, "{ not json").unwrap();
        assert!(register_at(&cfg, ConfigFormat::Json, Path::new("/x")).is_err());
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), "{ not json");
    }

    #[test]
    fn status_tells_registered_from_outdated() {
        let home = tempfile::tempdir().unwrap();
        let here = Path::new("/Applications/PhotoCAT.app/Contents/MacOS/PhotoCraft");
        register("claude-code", home.path(), here).unwrap();
        register("codex-cli", home.path(), Path::new("/dev/build/photocraft")).unwrap();
        let state = |id: &str| client_statuses(home.path(), here).into_iter().find(|s| s.id == id).unwrap().state;
        assert_eq!(state("claude-code"), RegistrationState::Registered);
        assert_eq!(state("codex-cli"), RegistrationState::Outdated);
        assert_eq!(state("antigravity"), RegistrationState::NotRegistered);
        assert_eq!(client_statuses(home.path(), here).len(), CLIENTS.len(), "모든 클라이언트에 설정 경로가 있다");
    }

    #[test]
    fn snippet_round_trips_backslash_paths() {
        let bin = Path::new(r"C:\Users\Someone\AppData\Local\Programs\PhotoCAT\PhotoCraft.exe");
        let toml: toml_edit::DocumentMut = config_snippet("codex-cli", bin).unwrap().parse().unwrap();
        assert_eq!(toml["mcp_servers"][SERVER_NAME]["command"].as_str(), Some(bin.to_str().unwrap()));
        let json: serde_json::Value = serde_json::from_str(&config_snippet("claude-code", bin).unwrap()).unwrap();
        assert_eq!(json["mcpServers"][SERVER_NAME]["command"].as_str(), Some(bin.to_str().unwrap()));
    }
}
