//! AI AGENT 섹션: 에이전트 연동(MCP) 설정과 AI 클라이언트 등록 (포크 전용, CAT 원본에 없음)

use std::path::PathBuf;

use egui::RichText;

use super::{checkbox, section};
use crate::PhotocraftApp;
use crate::cat::lib::core::{alert, notify, pick_folder};
use crate::cat::mcp::McpSettings;
use crate::cat::mcp::setup::{self, ClientStatus, RegistrationState};

/// 섹션 상태 (설정 파일과 클라이언트 등록 상태는 섹션을 처음 그릴 때와 바꾼 뒤에만 읽는다)
#[derive(Default)]
pub struct AgentState {
    settings: Option<McpSettings>,
    clients: Option<Vec<ClientStatus>>,
    /// 사용자 홈 대신 쓸 폴더 (테스트)
    pub(crate) home: Option<PathBuf>,
}

const RESTART_NOTE: &str = "저장했습니다. 파일 열기·저장 권한은 PhotoCAT을 다시 시작하면 적용됩니다.";

pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    section(app, ui, "AI AGENT", |app, ui| {
        let mut settings = app.cat.agent.settings.clone().unwrap_or_else(|| McpSettings::load(app.cat.data_dir.as_deref()));
        let before = settings.clone();

        ui.horizontal(|ui| {
            checkbox(ui, &mut settings.enabled, "Allow agents", "Let AI agents (MCP) drive this app while it runs. Applies at the next start.");
            ui.weak(format!("port {}", settings.port));
        });
        ui.horizontal(|ui| {
            ui.label("Work folder");
            if ui.small_button("Choose…").on_hover_text("The one folder agents may read and write").clicked() {
                pick_folder(app, |app, folder| update(app, |s| s.work_folder = Some(folder)));
            }
            if settings.work_folder.is_some() && ui.small_button("×").on_hover_text("Remove").clicked() {
                settings.work_folder = None;
            }
        });
        if let Some(folder) = &settings.work_folder {
            path_label(ui, folder);
        }
        ui.horizontal(|ui| {
            ui.label("Read-only folders");
            if ui.small_button("Add…").on_hover_text("Folders agents may only read").clicked() {
                pick_folder(app, |app, folder| {
                    update(app, |s| {
                        if !s.read_folders.contains(&folder) {
                            s.read_folders.push(folder);
                        }
                    });
                });
            }
        });
        let mut removed = None;
        for (i, folder) in settings.read_folders.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui.small_button("×").on_hover_text("Remove").clicked() {
                    removed = Some(i);
                }
                path_label(ui, folder);
            });
        }
        if let Some(i) = removed {
            settings.read_folders.remove(i);
        }
        if settings != before {
            save(app, &settings);
        }
        app.cat.agent.settings = Some(settings);

        ui.separator();
        clients(app, ui);
    });
}

fn path_label(ui: &mut egui::Ui, path: &std::path::Path) {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
    ui.add(egui::Label::new(RichText::new(name).weak()).truncate()).on_hover_text(path.display().to_string());
}

/// 다이얼로그 응답(다음 프레임)에서 설정을 고쳐 저장
fn update(app: &mut PhotocraftApp, change: impl FnOnce(&mut McpSettings)) {
    let mut settings = McpSettings::load(app.cat.data_dir.as_deref());
    change(&mut settings);
    save(app, &settings);
    app.cat.agent.settings = Some(settings);
}

fn save(app: &mut PhotocraftApp, settings: &McpSettings) {
    match settings.save(app.cat.data_dir.as_deref()) {
        Ok(()) => notify(app, RESTART_NOTE),
        Err(e) => alert(app, format!("AI AGENT 설정 저장 실패:\n{e}")),
    }
}

/// 클라이언트별 등록 상태와 등록/해제 버튼
fn clients(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let (Some(home), Ok(exe)) = (app.cat.agent.home.clone().or_else(std::env::home_dir), std::env::current_exe()) else {
        ui.weak("Cannot locate the home folder or this app.");
        return;
    };
    let statuses = app.cat.agent.clients.get_or_insert_with(|| setup::client_statuses(&home, &exe)).clone();
    // (클라이언트 id, 등록이면 true)
    let mut action: Option<(&'static str, bool)> = None;
    for status in &statuses {
        ui.horizontal(|ui| {
            let (text, hint) = match status.state {
                RegistrationState::Registered => (RichText::new(status.label).strong(), "Registered"),
                RegistrationState::Outdated => (RichText::new(status.label).strong(), "Registered with another copy of the app: update it"),
                RegistrationState::NotRegistered => (RichText::new(status.label).weak(), "Not registered"),
            };
            ui.label(text).on_hover_text(format!("{hint}\n{}", status.config_path.display()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match status.state {
                RegistrationState::Registered => {
                    if ui.small_button("Unregister").clicked() {
                        action = Some((status.id, false));
                    }
                }
                RegistrationState::Outdated => {
                    if ui.small_button("Update").clicked() {
                        action = Some((status.id, true));
                    }
                }
                RegistrationState::NotRegistered => {
                    if ui.small_button("Register").clicked() {
                        action = Some((status.id, true));
                    }
                }
            });
        });
    }
    if let Some((id, register)) = action {
        apply(app, id, register, &home, &exe);
    }
}

fn apply(app: &mut PhotocraftApp, id: &str, register: bool, home: &std::path::Path, exe: &std::path::Path) {
    let result: Result<PathBuf, String> = if register { setup::register(id, home, exe) } else { setup::unregister(id, home) };
    app.cat.agent.clients = None;
    match result {
        Ok(path) if register => notify(app, format!("등록했습니다 ({}). AI 클라이언트를 다시 시작하면 PhotoCAT 도구가 보입니다.", path.display())),
        Ok(path) => notify(app, format!("등록을 해제했습니다 ({}).", path.display())),
        Err(e) => {
            let snippet = setup::config_snippet(id, exe).unwrap_or_default();
            alert(app, format!("MCP 등록 실패:\n{e}\n\n직접 추가할 설정:\n{snippet}"));
        }
    }
}
