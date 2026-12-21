//! 창 없는 앱: `--mcp` 서버가 떠 있는 앱을 찾지 못했을 때, 같은 프로세스 안에서 [`PhotocraftApp`] 을
//! 창 없이 돌려 컨트롤 요청을 처리한다. 엔진 명령과 `cat.*` 명령이 앱에서와 똑같이 동작한다.
//! 창 스크린샷 요청에는 활성 문서의 합성 이미지를 돌려주고, 합성 포인터·키 입력만 거절한다.

use std::sync::mpsc::Receiver;

use base64::Engine as _;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Outcome, expired_error, handle};

const NEEDS_WINDOW: &str = "this needs the PhotoCAT window: start the PhotoCAT app, then reconnect the MCP server";

/// 문서를 PNG 로 그리는 함수 (앱 크레이트가 넘긴다: 렌더러가 이 크레이트 밖에 있다)
pub type RenderPng = dyn Fn(&photocraft_doc::Document) -> Result<Vec<u8>, String>;

/// 요청 채널이 닫힐 때까지 처리한다 (앱의 프레임 사이 처리 `drain_control` 의 창 없는 판).
pub fn serve(app: &mut PhotocraftApp, rx: &Receiver<ControlRequest>, render: &RenderPng) {
    // 결과를 바로 돌려준다: 잡을 진행시킬 프레임 루프가 없다.
    app.background_jobs = false;
    let ctx = egui::Context::default();
    while let Ok(req) = rx.recv() {
        let reply = req.reply.clone();
        if req.deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline) || !req.dispatch.start() {
            let _ = reply.send(json!({"ok": false, "error": expired_error()}));
            continue;
        }
        let answer = match handle(app, &ctx, &req) {
            Outcome::Done(v) => v,
            // 창이 없으니 화면 대신 문서를 보여 준다 (에이전트가 결과를 확인하는 수단).
            Outcome::Screenshot { path: None, .. } => document_png(app, render),
            Outcome::Screenshot { .. } | Outcome::AfterInput | Outcome::AfterJob(_) => json!({"ok": false, "error": NEEDS_WINDOW}),
        };
        let _ = reply.send(answer);
        app.sync_mask_targets();
    }
}

fn document_png(app: &PhotocraftApp, render: &RenderPng) -> Value {
    let Some(state) = app.session.active() else { return json!({"ok": false, "error": "no document"}) };
    match render(&state.doc) {
        Ok(png) => json!({"ok": true, "result": {"base64": base64::engine::general_purpose::STANDARD.encode(png), "mime": "image/png"}}),
        Err(error) => json!({"ok": false, "error": error}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cat::lib::guide::get_guides;
    use crate::cat::tests::test_app;

    #[test]
    fn serves_engine_and_cat_commands_without_a_window_and_refuses_what_needs_one() {
        let (mut app, _dir) = test_app();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut replies = Vec::new();
        for (method, params) in [
            ("engine.execute", json!({"command": "file.new", "params": {"width": 40, "height": 30}})),
            ("engine.execute", json!({"command": "cat.guides.addFromEdge", "params": {"edge": "top", "value": 10}})),
            ("ui.screenshot", json!({})),
            ("ui.key", json!({"key": "A"})),
        ] {
            let (req, reply) = ControlRequest::new(method, params);
            tx.send(req).unwrap();
            replies.push(reply);
        }
        drop(tx);
        serve(&mut app, &rx, &|doc| Ok(format!("{}x{}", doc.size.width, doc.size.height).into_bytes()));
        let replies: Vec<serde_json::Value> = replies.iter().map(|r| r.recv().unwrap()).collect();
        assert_eq!(replies[0]["ok"], true, "{}", replies[0]);
        assert_eq!(replies[1]["ok"], true, "{}", replies[1]);
        assert_eq!(get_guides(&app).unwrap().len(), 1);
        let png = base64::engine::general_purpose::STANDARD.decode(replies[2]["result"]["base64"].as_str().unwrap()).unwrap();
        assert_eq!(png, b"40x30", "창 스크린샷 대신 활성 문서를 그린다");
        assert!(replies[3]["error"].as_str().unwrap().contains("needs the PhotoCAT window"), "{}", replies[3]);
    }
}
