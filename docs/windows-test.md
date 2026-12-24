# Windows 시험 절차 (1~3단계)

Mac에서 교차 빌드한 `dakpad.exe`를 Windows 10/11 x64 PC에서 시험한다. 직접 해 보지 않은 항목은 "미검증"으로 남긴다 (명세 0절).

## Mac에서 묶음 만들기

rustup의 `x86_64-pc-windows-msvc` 타깃, LLVM, `cargo-xwin`이 필요하다. Homebrew의 Rust가 먼저 잡히지 않게 `PATH`를 지정한다. `cargo-xwin`이 받는 Microsoft CRT·SDK에는 Microsoft 라이선스가 적용된다.

```sh
export PATH="$HOME/.cargo/bin:$PATH:/opt/homebrew/opt/llvm/bin"
npm run tauri build -- --runner cargo-xwin --target x86_64-pc-windows-msvc --no-bundle
cargo xwin test --release --locked --no-run --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc
```

묶음에는 `dakpad.exe`, 두 번째 명령이 출력한 시험 실행 파일(`dakpad-tests.exe`로 이름 변경), `scripts/windows-test.ps1`, 이 문서를 모두 같은 폴더에 넣는다.

## 준비

- 압축을 로컬 폴더(예: `C:\DakPadTest`)에 푼다.
- 서명이 없어 SmartScreen 경고가 뜨면 "추가 정보 → 실행"을 누른다.
- 창이 뜨지 않으면 [WebView2 런타임](https://developer.microsoft.com/microsoft-edge/webview2/) 설치 여부를 확인한다.
- 그 폴더에서 PowerShell을 연다. 스크립트는 아래 형식으로 실행한다.

```powershell
powershell -ExecutionPolicy Bypass -File .\windows-test.ps1 -Task test
```

`-Task` 값은 `test`, `run`, `memory`, `notes`다.

## 1. 자동 시험

`-Task test`를 실행하고 `test result:` 줄과 종료 코드를 적는다. 실패하면 `test.log`를 보관한다.

## 2. 창, 접기, 한글 입력

`-Task run`으로 앱을 실행하고 처음 뜨는 폴더 선택창에서 빈 폴더를 고른다. [수동 시험](manual-test.md)의 1~3절을 그대로 시험한다. 단축키는 Ctrl+E다. 한글은 Microsoft 입력기 두벌식으로 직접 친다.

- 새 메모 버튼(`+`)으로 새 메모를 5개 만들고 트레이에서 종료한 뒤 `frames.log`의 시간을 적는다. 기준은 300ms 이내다.
- 타일이 정사각형이고 16~24 크기로 보이는지 확인한다. Windows의 최소 창 크기 때문에 더 커지면 화면 배율과 함께 기록한다.

## 3. 메모리

앱을 종료하고 `-Task memory`를 실행한다. 창 30개가 뜨고 약 1분 뒤 결과가 나온다. 기준은 합계 500MB 이하다. 전용 작업 집합을 판정에 쓰고 단순 합(공유 메모리 중복 포함)도 함께 적는다.

## 4. 저장, 관리기, 알람

- 입력 후 `notes\<ID>.md`에 반영되는지, 메모장에서 고치면 창이 갱신되는지 확인한다.
- 트레이 메뉴의 모든 항목, 전역 단축키 Ctrl+Alt+N/M/F, 앱을 다시 실행하면 관리기가 열리는지 확인한다.
- 이미지 붙여넣기, 파일 첨부, 첨부 링크를 눌러 탐색기에서 선택되는지 확인한다.
- 태그, 읽기 전용, 글꼴, 내용 가리기, 휴지통 복원과 영구 삭제, 한국어·영어 전환을 확인한다.
- 몇 분 뒤 알람을 설정해 알림을 확인한다. 앱을 끈 동안 지난 알람은 다음 실행 때 한 번만 떠야 한다.

## 5. 검색 성능

1. `-Task notes`로 메모 5,000개를 만든다.
2. 앱을 종료하고 `%LOCALAPPDATA%\app.dakpad.prototype\folder.json`을 지운 뒤 실행해 `perf-notes` 폴더를 고른다.
3. 관리기에서 `회의`, `한글검색`, `English`를 검색해 각각 한 건인지, 결과가 0.2초 안에 보이는지 확인한다. 눈으로 본 결과는 "체감"으로 적는다.

## 6. Mac과 Windows 동기화 (두 PC 시험)

두 PC에 Dropbox가 있을 때만 한다.

1. 양쪽에서 DakPad를 종료하고 `folder.json`을 지운 뒤, 실행해 같은 Dropbox 폴더를 고른다. Mac의 파일은 `~/Library/Application Support/app.dakpad.prototype/folder.json`이다.
2. 한쪽에서 만든 메모와 첨부가 다른 쪽에서 열리는지 확인한다.
3. 양쪽의 Dropbox 동기화를 일시 중지하고 같은 메모를 서로 다르게 고친 뒤 다시 켠다.
4. 비교 화면이 뜨는지, "둘 다 보관" 후 두 본문과 첨부가 모두 남는지 확인한다. Dropbox가 만든 충돌 사본의 파일 이름도 적는다.

## 결과

| 항목                           | 결과 | 비고                                                   |
| ------------------------------ | ---- | ------------------------------------------------------ |
| Windows 버전, 화면 배율        |      |                                                        |
| 자동 시험                      |      |                                                        |
| 접기·펼치기, 타일 크기         |      |                                                        |
| 항상 위, 위치 복원             |      |                                                        |
| 한글 조합                      |      |                                                        |
| 새 메모 300ms                  |      |                                                        |
| 메모리 500MB                   | 통과 | 2026-12-24, b06a14e. 전용 258.8 MB, 단순 합 1,087.4 MB |
| 저장, 외부 변경                |      |                                                        |
| 트레이, 전역 단축키, 단일 실행 |      |                                                        |
| 첨부, 관리기, 설정, 알람       |      |                                                        |
| 검색 0.2초, 두 글자·NFD        |      |                                                        |
| Mac–Windows Dropbox 동기화     |      |                                                        |
