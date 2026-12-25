# DakPad

Markdown Sticky Notes의 3단계 데스크톱 앱이다. [MIT 라이선스](LICENSE)로 공개한다. 네트워크 기능은 메모 사본 보내기만 지원한다.

## 설치

최신 버전은 [v0.2.0](https://github.com/jerry-leem/DakPad/releases/tag/v0.2.0)이다. 운영체제에 맞는 파일을 눌러 바로 받는다. 지난 버전은 [Releases](https://github.com/jerry-leem/DakPad/releases)에 있다.

| 운영체제                    | 내려받기                                                                                                                 | 설치 방법                                        |
| --------------------------- | ------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------ |
| Windows 10/11 (x64)         | [DakPad_0.2.0_x64-setup.exe](https://github.com/jerry-leem/DakPad/releases/download/v0.2.0/DakPad_0.2.0_x64-setup.exe)   | 파일을 실행한다.                                 |
| macOS (Apple Silicon)       | [DakPad_0.2.0_aarch64.dmg](https://github.com/jerry-leem/DakPad/releases/download/v0.2.0/DakPad_0.2.0_aarch64.dmg)       | 파일을 열고 DakPad를 Applications 폴더로 옮긴다. |
| Ubuntu·Debian 계열 (x86_64) | [DakPad_0.2.0_amd64.deb](https://github.com/jerry-leem/DakPad/releases/download/v0.2.0/DakPad_0.2.0_amd64.deb)           | `sudo apt install ./DakPad_0.2.0_amd64.deb`      |
| 그 밖의 Linux (x86_64)      | [DakPad_0.2.0_amd64.AppImage](https://github.com/jerry-leem/DakPad/releases/download/v0.2.0/DakPad_0.2.0_amd64.AppImage) | `chmod +x`로 실행 권한을 주고 실행한다.          |

설치 파일에는 Apple·Microsoft 코드 서명이 없어 처음 실행할 때 경고가 뜬다. Windows는 SmartScreen에서 "추가 정보 → 실행"을 누른다. macOS는 시스템 설정의 "개인정보 보호 및 보안"에서 "그래도 열기"를 누른다. 처음 실행하면 메모를 저장할 폴더를 고른다.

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
- 커서가 있는 줄에서 Markdown 원문을 편집한다. 다른 줄에서는 제목, 강조, 인용, 링크, 체크박스 등을 서식으로 표시한다. 체크박스를 누르면 원문의 `[ ]`와 `[x]`가 바뀐다.
- 같은 네트워크의 다른 PC에 메모 사본을 보낸다. 받는 쪽은 설정에서 "다른 PC에서 메모 받기"를 켠다(기본 꺼짐). 보내는 쪽은 메모 메뉴의 "다른 PC로 보내기"에서 상대를 고르거나 IP 주소를 입력한다. 처음 연결할 때는 양쪽 화면의 6자리 숫자가 같은지 확인해 승인하고, 받는 쪽이 수락해야 저장한다. 본문과 첨부만 보내며 색과 태그는 보내지 않는다. 기본 포트는 47654이고 OS 방화벽의 허용이 필요할 수 있다.
- 설치한 앱은 시작할 때와 그 뒤 하루마다 GitHub Releases에서 새 버전을 확인한다. 승인해야 설치하고, 서명이 맞지 않는 파일은 거부한다.
- 관리기의 HMD 가져오기로 정음 메모패드의 `.HMD` 파일을 여러 개 골라 새 메모로 만든다. 본문 글자만 가져오며 원본 파일은 바꾸지 않는다. 가져온 메모는 관리기에서 연다.
- 메모 메뉴에서 파일을 첨부하거나 편집기에 이미지를 붙여넣는다. 첨부 파일은 `attachments/<id>/`에 저장한다. 첨부 링크를 누르면 파일 관리자에서 위치를 보여 준다. 웹 링크는 기본 브라우저에서 열고 외부 이미지는 자동으로 불러오지 않는다.
- 메모 메뉴에서 태그를 쉼표로 구분해 입력하고 글꼴, 읽기 전용, 알람과 반복 주기를 설정한 뒤 저장한다. 알람은 각 PC의 현지 시각을 따른다. 앱을 끈 동안 여러 회차가 지나면 가장 최근 회차를 한 번 보여 준다.
- 내용 가리기는 이 PC에서 제목과 본문을 가린다. 원본과 백업, 검색 색인에는 평문이 남고 검색에도 일치한다.

## 메모 관리기와 설정

- 트레이나 메모 메뉴에서 관리기를 연다. 실행 중에 앱을 다시 열어도 관리기가 나온다. 창 상태가 없는 기존 파일은 관리기에서 더블클릭하거나 Enter 키로 연다.
- 제목, 본문, 태그를 검색하고 태그나 알람으로 좁힌다. 결과를 수정 시각이나 제목순으로 정렬하며 한 번에 100개씩 더 볼 수 있다.
- 삭제하려면 메모 메뉴에서 휴지통으로 이동한다. 관리기 휴지통에서 복원하거나 확인 후 영구 삭제한다. 첨부는 영구 삭제할 때 함께 지운다.
- 설정에서 한국어와 영어를 전환하고 단축키의 문자 키를 바꾼다. 새 메모, 모두 보이기·숨기기, 관리기 검색은 macOS에서 Cmd+Option+N/M/F, 다른 OS에서 Ctrl+Alt+N/M/F다. 전역 단축키 등록 실패는 설정에 표시한다.

## 저장과 복구

1. 이전 앱을 사용 중이면 먼저 트레이에서 종료한다. 지정한 폴더가 없으면 메모 전용 폴더를 선택한다. Dropbox 등 동기화 폴더 안에 만들어도 된다. 기존 `prototype.json`은 그대로 두고 메모와 창 상태를 한 번 가져온다.
2. 메모 원본은 선택한 폴더의 `notes/<ULID>.md`에 저장한다. 입력이 멈추면 0.5초 뒤에 저장하고, 창을 숨기거나 앱을 정상 종료할 때는 즉시 저장한다. 저장 전 강제 종료하면 마지막 입력이 빠질 수 있다.
3. 외부에서 바꾼 메모는 자동으로 갱신된다. YAML이 깨졌다면 원문을 읽기 전용으로 표시한다. 외부 편집기로 원본을 수정하면 다시 읽는다.
4. 같은 ID의 파일이 여러 개이거나 저장 전 외부 수정이 발견되면 두 본문을 비교한다. 한쪽 보관을 선택하면 다른 버전은 삭제된다. 둘 다 보관하면 새 ID로 한쪽을 분리하고 첨부 폴더와 링크도 함께 복사한다.

OS 로컬 앱 데이터의 `app.dakpad.prototype` 아래에 저장 폴더 경로(`folder.json`), 창 상태와 검색 색인(`dakpad.sqlite3`), 일별 ZIP(`backups/`)을 둔다. 백업에는 메모, 휴지통의 Markdown과 첨부가 포함된다. 새 ZIP의 모든 항목을 다시 읽어 확인한 뒤 최근 14개만 남긴다. 색인은 시작할 때 다시 만들지만 DB를 지우면 창 배치는 사라진다.

## 자료

- [설계 명세](DakPad-spec.md)
- [측정 결과와 이어서 할 일](PROGRESS.md)
- [수동 시험 절차](docs/manual-test.md)
- [Windows 시험 절차](docs/windows-test.md)
- [HMD 형식 조사](docs/hmd.md)

앱과 트레이 아이콘은 Google의 [Material Icons Round sticky_note_2](https://github.com/google/material-design-icons/blob/master/src/action/sticky_note_2/materialiconsround/24px.svg)에 색상을 적용하고 배경은 투명하게 두었다. [편집한 SVG](assets/dakpad.svg)와 [아이콘의 Apache 2.0 라이선스](assets/LICENSE-Material-Icons.txt)를 포함한다.

## 릴리스 빌드

업데이트 서명 개인키는 저장소 밖의 `~/.tauri/dakpad.key`에 둔다. 이 키를 잃으면 기존 설치본에 업데이트를 배포할 수 없다.

```sh
export TAURI_SIGNING_PRIVATE_KEY="$HOME/.tauri/dakpad.key" TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
npm run tauri build -- --config src-tauri/tauri.release.conf.json
```
