# CAT VECTOR 강화 계획 (Illustrator 기능 이식)

대상: CAT 패널 VECTOR 섹션(`crates/ui-egui/src/cat/ui/vector.rs`) + 기능(`cat/features/`) + 라이브러리(`cat/lib/`).
원칙은 `CLAUDE.md`(라이브러리 우선, 엔진 명령 문자열은 `cat/lib` 에만, 기능마다 `with_history` 한 단계, 비테스트 코드 unwrap/expect/panic 금지).
단계마다 테스트 통과 후 커밋한다. 새 기능 파일은 `scripts/upstream-sync-anchors.tsv` 에 한 줄 추가한다.
VECTOR 라벨은 기존처럼 영문 그대로(i18n-cat 행 없음), 툴팁은 한국어.

## UI 구성

VECTOR 섹션을 접이식 하위 그룹으로 나눈다: **Pathfinder** · **Path** · **Shape** · **Effects** · **Trace**.
좁은 도크에서도 보이도록 버튼은 `horizontal_wrapped`, 수치는 DragValue + Apply.

## Phase 1 — Path (엔진 함수 그대로 사용) · `features/path_tools.rs`

| 기능 | 엔진 | 동작 |
|---|---|---|
| Clean Up | `cleanup::{merge_duplicate_anchors, remove_collinear_anchors, retract_tiny_handles, close_nearly_closed}` | 선택 셰이프 레이어 정리, 바뀐 개수 알림 |
| Add Anchor Points | `pathtools::add_points(sp, None, 1)` | 모든 세그먼트 중간에 정점 추가 (모양 불변) |
| Join | `cleanup::rejoin` | 선택 셰이프들의 열린 서브패스를 끝점 거리(gap)로 잇기. 이을 게 없고 열린 끝이 둘이면 직선으로 연결, 열린 서브패스 하나면 닫기. 여러 레이어는 맨 위 레이어로 합치고 나머지 삭제 |
| Average | (직접 계산) | Direct Selection 으로 고른 정점을 평균 위치로 (Horizontal / Vertical / Both). 셰이프 레이어 대상 |
| Close Path | `pathtools::close(CloseMode::Straight)` | 열린 서브패스 닫기 |
| Extend | `extend_open(ExtendMode::Straight)` | 열린 서브패스 양끝을 px 만큼 연장(음수면 줄임) |
| Split Dashes | `divide_dashes` | 대시 스트로크를 대시마다 독립 서브패스(실선 스트로크)로 |

lib 추가: `lib/shape.rs` — 선택 정점 읽기(`selected_anchors`: `app.ui.direct_selection` 의 `target`=셰이프 레이어 + `anchors`), vc SubPath 단위 매핑 헬퍼(서브패스별 `PathOp` 유지).

## Phase 2 — Shape · `features/shape_tools.rs`

| 기능 | 엔진 | 동작 |
|---|---|---|
| Divide Below | pathfinder `Intersect` + `MinusFront` | 맨 위 선택 셰이프를 칼로 아래 선택 셰이프들을 안/밖 조각으로 나누고 칼 삭제 |
| Corners | `vc-geom corners::{path_corners, cut_corners}` | 반경 + 종류(Round/Inverted/Chamfer). 선택 정점이 있으면 그 정점만, 없으면 모든 코너 |
| Blend | (직접 보간, `add_points` 로 정점 수 맞춤) | 두 셰이프 사이 N 단계 셰이프 + 색 보간, "Blend" 그룹 |
| Transform Each | (Affine 로 패스 변환) | 크기%·회전°·이동 px, 기준(각자 중심/전체 중심), Copies N 이면 누적 변환 복제(원형·선형 배열) |
| Align+ | (레이어 경계) | Key Object(활성 레이어) 기준 정렬, 간격 px 지정 분배 |

## Phase 3 — Effects · `features/path_effects.rs`

| 기능 | 동작 |
|---|---|
| Zig Zag | 크기·세그먼트당 굴곡 수·Smooth/Corner |
| Roughen | 크기·디테일·시드 (결정적) |
| Pucker & Bloat | % (음수 Pucker, 양수 Bloat) |
| Twist | 각도 (중심에서 멀수록 더 회전) |
| Recognize Shape | `vc-geom recognize` 로 손그림 패스를 라이브 사각형/타원/다각형/선으로 |
| Width Profile | 스트로크를 폭 프로필(Uniform, Taper Both/Start/End, Bulge)로 채우기 셰이프 변환 (엔진 모델 변경 없음) |

Envelope/Perspective: 엔진 Edit › Transform(Warp·Distort·Perspective)이 셰이프를 벡터로 유지하므로(`vector_cmds/shape.rs` `map_path`) 이식하지 않는다.
Symbol/Pattern Swatch: Photoshop 의 Smart Object·Define Pattern 이 대응하므로 제외.

## Phase 4 — 캔버스 도구 (툴바 새 도구)

| 도구 | 동작 |
|---|---|
| Shape Builder | 선택 셰이프의 면(`regions`/`region_at`)을 드래그로 합치기, ⌥ 드래그로 지우기 |
| Knife | 자유 드래그 선으로 셰이프를 자르기 |

`Tool` 변형, 툴바 아이콘(SVG), 커서, 입력·오버레이, 단축키 없음. 별도 설계 후 진행.

## 테스트

`cat::tests::test_app()` → `new_doc` → 셰이프 생성 → 기능 실행 → 패스/레이어 검증 + `history.past_len()` +1.
`cargo test -p photocraft-ui-egui --lib cat::`, 단계 끝에 `--lib` 전체(기존 실패: `smart_object_curves_preview_keeps_its_size_on_a_reduced_proxy`).
