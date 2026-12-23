# DakPad

Markdown Sticky Notes의 2단계 데스크톱 앱이다. 개발 저장소는 비공개로 유지한다. 공개 방식은 오픈소스로 결정했고 라이선스는 미정이다. 네트워크 기능은 이후 메모 사본 보내기만 지원할 예정이다.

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

## 저장과 복구

1. 1단계 앱을 사용 중이면 먼저 트레이에서 종료한다. 2단계 앱을 처음 열 때 메모 전용 폴더를 선택한다. Dropbox 등 동기화 폴더 안에 만들어도 된다. 기존 `prototype.json`은 그대로 두고 메모와 창 상태를 한 번 가져온다.
2. 메모 원본은 선택한 폴더의 `notes/<ULID>.md`에 저장한다. 입력이 멈추면 0.5초 뒤에 저장하고, 창을 숨기거나 앱을 정상 종료할 때는 즉시 저장한다. 저장 전 강제 종료하면 마지막 입력이 빠질 수 있다.
3. 외부에서 바꾼 메모는 자동으로 갱신된다. YAML이 깨졌다면 원문을 읽기 전용으로 표시한다. 외부 편집기로 원본을 수정하면 다시 읽는다.
4. 같은 ID의 파일이 여러 개이거나 저장 전 외부 수정이 발견되면 두 본문을 비교한다. 한쪽 보관을 선택하면 다른 버전은 삭제된다. 둘 다 보관하면 새 ID로 한쪽을 분리하고 첨부 폴더와 링크도 함께 복사한다.

OS 로컬 앱 데이터의 `app.dakpad.prototype` 아래에 저장 폴더 경로(`folder.json`), 창 상태와 검색 색인(`dakpad.sqlite3`), 일별 ZIP(`backups/`)을 둔다. 백업에는 메모, 휴지통의 Markdown과 첨부가 포함된다. 새 ZIP의 모든 항목을 다시 읽어 확인한 뒤 최근 14개만 남긴다. 색인은 시작할 때 다시 만들지만 DB를 지우면 창 배치는 사라진다.

## 자료

- [설계 명세](DakPad-spec.md)
- [측정 결과와 이어서 할 일](PROGRESS.md)
- [수동 시험 절차](docs/manual-test.md)
- [HMD 형식 조사](docs/hmd.md)

앱과 트레이 아이콘은 Google의 [Material Icons Round sticky_note_2](https://github.com/google/material-design-icons/blob/master/src/action/sticky_note_2/materialiconsround/24px.svg)에 배경과 색상을 적용했다. [편집한 SVG](assets/dakpad.svg)와 [아이콘의 Apache 2.0 라이선스](assets/LICENSE-Material-Icons.txt)를 포함한다.
