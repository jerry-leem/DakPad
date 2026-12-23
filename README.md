# DakPad

Markdown Sticky Notes의 1단계 데스크톱 시제품이다. 개발 저장소는 비공개로 유지한다. 공개 방식은 오픈소스로 결정했고 라이선스는 미정이다. 네트워크 기능은 이후 메모 사본 보내기만 지원할 예정이다.

## 실행

Node.js, Rust와 [Tauri 2 운영체제별 빌드 도구](https://v2.tauri.app/start/prerequisites/)를 설치한 환경에서 실행한다.

```sh
npm ci
npm run tauri dev
```

macOS 앱 빌드는 `npm run tauri build -- --bundles app`을 사용한다. 결과는 `src-tauri/target/release/bundle/macos/DakPad.app`에 생성된다.

## 사용 방법

- 제목줄의 + 버튼이나 트레이에서 새 메모를 만든다. 첫 줄이 제목이다.
- 제목을 더블클릭하거나 접기 버튼을 누르면 원래 자리에서 글자가 없는 작은 색상 타일로 바뀐다. 타일을 더블클릭하면 이동한 자리에서 접기 전 크기로 열린다. 단축키는 macOS에서 Cmd+E, 그 외에는 Ctrl+E다.
- 제목이나 타일을 끌어 다른 메모 가장자리 가까이 놓으면 서로 맞붙는다. 각 창은 따로 움직일 수 있다.
- 팔레트에서 여섯 색을 고르고 핀으로 항상 위를 전환한다. 닫은 메모는 트레이의 모두 보이기에서 다시 연다.
- 본문과 창 상태는 로컬 앱 데이터 폴더의 `app.dakpad.prototype/prototype.json`에 임시 저장한다. 메모를 접거나 숨길 때와 앱을 정상 종료할 때 반영한다. 강제 종료 시 변경 내용이 유실될 수 있다. Markdown 파일 저장은 2단계 작업이다.

## 자료

- [설계 명세](DakPad-spec.md)
- [측정 결과와 이어서 할 일](PROGRESS.md)
- [수동 시험 절차](docs/manual-test.md)
- [HMD 형식 조사](docs/hmd.md)

앱과 트레이 아이콘은 Google의 [Material Icons Round sticky_note_2](https://github.com/google/material-design-icons/blob/master/src/action/sticky_note_2/materialiconsround/24px.svg)에 배경과 색상을 적용했다. [편집한 SVG](assets/dakpad.svg)와 [아이콘의 Apache 2.0 라이선스](assets/LICENSE-Material-Icons.txt)를 포함한다.
