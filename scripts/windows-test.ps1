# DakPad Windows 시험 도우미. 사용법은 windows-test.md를 본다.
param(
    [Parameter(Mandatory)]
    [ValidateSet('test', 'run', 'memory', 'notes')]
    [string]$Task
)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$app = Join-Path $here 'dakpad.exe'

switch ($Task) {
    # Rust 시험 (강제 종료 100회 포함)
    'test' {
        # 5.1은 Stop 상태에서 2>&1로 받은 stderr 한 줄에도 중단한다.
        $ErrorActionPreference = 'Continue'
        $tests = Join-Path $here 'dakpad-tests.exe'
        if (-not (Test-Path $tests)) { throw "시험 실행 파일이 없다: $tests" }
        & $tests 2>&1 | Tee-Object (Join-Path $here 'test.log')
        "종료 코드: $LASTEXITCODE"
    }
    # 앱을 실행하고 창 표시 시간(frame: ... ms)을 frames.log에 남긴다. 앱을 종료하면 끝난다.
    'run' {
        if (Get-Process dakpad -ErrorAction SilentlyContinue) { throw 'DakPad를 먼저 트레이에서 종료한다.' }
        $log = Join-Path $here 'frames.log'
        Start-Process $app -RedirectStandardError $log -Wait
        Get-Content $log
    }
    # 측정 모드(펼침 10, 접힘 20)의 관련 프로세스 메모리를 3회 잰다. 실행 중인 DakPad는 먼저 종료한다.
    'memory' {
        if (Get-Process dakpad -ErrorAction SilentlyContinue) { throw 'DakPad를 먼저 트레이에서 종료한다.' }
        $root = Start-Process $app -ArgumentList '--benchmark' -PassThru
        Start-Sleep -Seconds 30
        foreach ($i in 1..3) {
            $all = Get-CimInstance Win32_Process
            $ids = @($root.Id)
            $next = @($root.Id)
            while ($next) {
                $next = @($all | Where-Object { $next -contains $_.ParentProcessId -and $ids -notcontains $_.ProcessId } | ForEach-Object { $_.ProcessId })
                $ids += $next
            }
            $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $ids -contains $_.IDProcess }
            $private = ($perf | Measure-Object WorkingSetPrivate -Sum).Sum
            $total = ($perf | Measure-Object WorkingSet -Sum).Sum
            "{0}회: 프로세스 {1}개, 전용 작업 집합 {2:N1} MB, 작업 집합 단순 합 {3:N1} MB" -f $i, $ids.Count, ($private / 1MB), ($total / 1MB)
            Start-Sleep -Seconds 10
        }
        '측정이 끝났다. 트레이에서 DakPad를 종료한다.'
    }
    # 검색 시험용 메모 5,000개를 perf-notes 폴더에 만든다.
    'notes' {
        $dir = Join-Path $here 'perf-notes\notes'
        if (Test-Path $dir) { throw "이미 있다: $dir" }
        New-Item -ItemType Directory $dir | Out-Null
        $utf8 = New-Object Text.UTF8Encoding($false)
        foreach ($i in 1..5000) {
            $id = '01' + $i.ToString('D24')
            $title = "메모 $i"
            if ($i -eq 1) { $title = '회의' }
            if ($i -eq 2) { $title = '한글검색'.Normalize([Text.NormalizationForm]::FormD) }
            if ($i -eq 3) { $title = 'English' }
            $tag = if ($i % 2) { '업무' } else { '개인' }
            $text = "---`nid: $id`ncreated: 2026-12-24T00:00:00+09:00`ntags: [$tag]`ncolor: yellow`n---`n# $title`n`n시험 본문 $i`n"
            [IO.File]::WriteAllText((Join-Path $dir "$id.md"), $text, $utf8)
        }
        "만든 폴더: $(Split-Path $dir)"
    }
}
